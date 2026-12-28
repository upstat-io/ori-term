//! Commands in the output: where each began, what was typed, what it printed and how it
//! ended, as the shell's marks tell (OSC 133). Nothing is kept of them here. They are
//! read from the rows when somebody asks, so a program that prints costs no more.

use crate::app::App;
use crate::clipboard::Which;
use crate::commands::{act, Declared, Outcome};
use crate::select::{Place, Selection, Unit};
use anyhow::{Result, bail};
use ori_core::{Effect, Kind, Right, Schema, Values};
use ori_render::folds::Folds;
use ori_vt::Terminal;
use ori_vt::cell::{Cell, ColorKind, Flags, Mark};
use ori_vt::grid::{Grid, Point};
use ori_vt::input::Named;
use ori_vt::terminal::Clicks;
use serde_json::{Value, json};
use std::ops::Range;
use std::time::Duration;

/// Which of those that take long are told of when they end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Announce {
    pub on: bool,
    pub after: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    /// The first line of its prompt.
    pub prompt: u64,
    /// Where the person's own text begins, if the shell says so.
    pub typed: Option<Place>,
    /// Without the blank lines at its end.
    pub output: Range<u64>,
    /// Whether the shell said that it runs.
    began: bool,
    pub exit: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Output,
    Command,
    Both,
}

const WHATS: [(&str, What); 3] = [("output", What::Output), ("command", What::Command), ("both", What::Both)];

/// The line after the last with anything on it that a program has finished.
fn end(grid: &Grid, cursor: Point) -> u64 {
    grid.number(cursor.row) + (cursor.column > 0) as u64
}

fn before(grid: &Grid, line: u64) -> Option<u64> {
    let start = grid.numbers().start;
    (start..line.max(start)).rev().find(|&n| grid.mark(n) == Some(Mark::Prompt))
}

fn after(grid: &Grid, line: u64) -> Option<u64> {
    (line + 1..grid.numbers().end).find(|&n| grid.mark(n) == Some(Mark::Prompt))
}

fn is_blank(grid: &Grid, line: u64, text: &mut String) -> bool {
    text.clear();
    grid.read(line, text);
    text.trim().is_empty()
}

/// How many cells the prompt takes of a line that goes on with a command.
fn further(grid: &Grid, line: u64) -> usize {
    grid.typed(line).filter(|_| grid.mark(line) == Some(Mark::Further)).unwrap_or(0)
}

impl Ran {
    /// What was run at the prompt of a line.
    fn at(grid: &Grid, cursor: Point, prompt: u64) -> Self {
        let next = after(grid, prompt);
        let mut end = next.unwrap_or_else(|| end(grid, cursor).max(prompt + 1));
        let line = (prompt..end).find(|&n| grid.typed(n).is_some());
        let typed = line.map(|line| {
            let (at, width) = (grid.typed(line).unwrap_or(0), grid.size().columns);
            Place { line: line + (at / width) as u64, column: at % width }
        });
        // Some shells tell where a command is typed, but not where its output begins.
        let whole = |line: u64| (line..end).find(|&n| !grid.goes_on(n)).map_or(end, |n| n + 1);
        // One that has printed nothing yet begins at the end.
        let begins = (prompt..=end).find(|&n| grid.mark(n) == Some(Mark::Output));
        let start = begins.unwrap_or_else(|| {
            let last = (prompt..end).rfind(|&n| grid.mark(n) == Some(Mark::Further));
            whole(last.or(line).unwrap_or(prompt))
        });
        let mut text = String::new();
        while end > start && is_blank(grid, end - 1, &mut text) {
            end -= 1;
        }
        Self { prompt, typed, output: start..end.max(start), began: begins.is_some(), exit: grid.exit(prompt) }
    }

    /// Not the prompt at which something is still typed, nor one where only Enter was pressed.
    fn has_run(&self, grid: &Grid) -> bool {
        let anything = self.typed.is_none() || self.text(grid, What::Command).is_some();
        !self.output.is_empty() || (anything && (self.began || self.exit.is_some()))
    }

    /// Where a part of it begins and before which line it ends, unless there is none.
    fn part(&self, what: What) -> Option<(Place, u64)> {
        let (from, to) = match what {
            What::Output => (Place { line: self.output.start, column: 0 }, self.output.end),
            What::Command => (self.typed?, self.output.start),
            What::Both => (Place { line: self.prompt, column: 0 }, self.output.end),
        };
        (from.line < to).then_some((from, to))
    }

    pub fn text(&self, grid: &Grid, what: What) -> Option<String> {
        let (from, to) = self.part(what)?;
        let mut out = String::new();
        if let Some(row) = grid.line(from.line) {
            out += &row.text(from.column.min(row.len())..row.len());
            if !row.wrapped {
                out.truncate(out.trim_end_matches(' ').len());
            }
        }
        for line in from.line + 1..to {
            if !grid.goes_on(line - 1) {
                out.push('\n');
            }
            // The prompt of a further line was not typed.
            let prompt = if what == What::Command { further(grid, line) } else { 0 };
            if prompt == 0 {
                grid.read(line, &mut out);
            } else if let Some(row) = grid.line(line) {
                out += row.text(prompt.min(row.len())..row.len()).trim_end_matches(' ');
            }
        }
        Some(out).filter(|t| !t.trim().is_empty())
    }
}

/// All commands from the newest that began before a line, back to the first.
pub fn ran(terminal: &Terminal, below: u64) -> impl Iterator<Item = Ran> {
    let (grid, cursor) = (terminal.grid(), terminal.cursor());
    std::iter::successors(before(grid, below), |&line| before(grid, line)).map(move |prompt| Ran::at(grid, cursor, prompt))
}

/// Going right into what a shell suggests would take it on.
fn is_suggested(cell: &Cell) -> bool {
    cell.flags.has(Flags::FAINT) || cell.fg.kind() == ColorKind::Indexed(8)
}

/// How many characters lie between the cursor and a cell of what is being typed, less than
/// none if it is to the left. None if the cell is elsewhere, or only suggested.
pub fn way(terminal: &Terminal, to: Place) -> Option<i64> {
    let (grid, cursor) = (terminal.grid(), terminal.cursor());
    let at = Place { line: grid.number(cursor.row), column: cursor.column };
    if !terminal.is_typed_at() {
        return None;
    }
    let head = (0..at.line).rev().take_while(|&l| grid.goes_on(l)).last().unwrap_or(at.line);
    let (typed, width) = (grid.typed(head)?, grid.size().columns);
    let place = |p: Place| (p.line - head) as usize * width + p.column;
    let end = (at.line..).find(|&l| !grid.goes_on(l))?;
    if !(head..=end).contains(&to.line) || place(to) < typed {
        return None;
    }
    let cell = |place: usize| grid.line(head + (place / width) as u64).and_then(|r| r.cells().get(place % width).copied());
    let (from, to) = (place(at), place(to));
    let there = cell(to).filter(|c| c.ch != '\0' || c.flags.has(Flags::SPACER))?;
    let blank = |place: usize| cell(place).is_none_or(|c| matches!(c.ch, ' ' | '\0') && !c.flags.has(Flags::SPACER));
    if to > from && (is_suggested(&there) || (to..=(end - head) as usize * width + width).all(blank)) {
        return None;
    }
    let letters = |places: Range<usize>| places.filter(|&p| cell(p).is_some_and(|c| !c.flags.has(Flags::SPACER) && !c.flags.has(Flags::WRAP_SPACER))).count() as i64;
    // Every cell of a wide character is the character.
    let to = grid.line(head + (to / width) as u64).map_or(to, |r| to - to % width + r.piece(to % width).start);
    Some(if to < from { -letters(to..from) } else { letters(from..to) })
}

/// What a click in the line that is typed comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Click {
    /// Keys that take the cursor there, each so many times.
    Keys(Vec<(Named, usize)>),
    /// The shell wants to know of it, by the cell of the screen.
    Told { row: usize, column: usize },
}

/// Nothing if the click is not on what is typed.
pub fn clicked(terminal: &Terminal, to: Place) -> Option<Click> {
    let across = |by: i64| (by != 0).then(|| (if by < 0 { Named::Left } else { Named::Right }, by.unsigned_abs() as usize));
    match terminal.clicks() {
        Clicks::Line => way(terminal, to).and_then(across).map(|keys| Click::Keys(vec![keys])),
        Clicks::Told => {
            let typed = Typed::of(terminal)?;
            typed.find(to, terminal.grid())?;
            let row = to.line.checked_sub(terminal.grid().number(0))? as usize;
            Some(Click::Told { row, column: to.column })
        }
        clicks => {
            let typed = Typed::of(terminal)?;
            let ((line, at), (to_line, to_at)) = (typed.cursor, typed.find(to, terminal.grid())?);
            let (from, to) = (line.min(to_line), line.max(to_line));
            let lengths = |lines: Range<usize>| typed.lines[lines].iter().map(|l| l.length);
            let mut keys = Vec::new();
            let by = match clicks {
                Clicks::Rows { keeps } if from != to => {
                    keys.push((if to_line < line { Named::Up } else { Named::Down }, to - from));
                    // Going through a shorter line may cost some of the column.
                    let passed = if to_line < line { from..to } else { from + 1..to + 1 };
                    let passed = if keeps { to_line..to_line + 1 } else { passed };
                    to_at as i64 - lengths(passed).fold(at, usize::min) as i64
                }
                _ => {
                    // The end of a line is a letter to step over.
                    let between = lengths(from..to).map(|l| l as i64 + 1).sum::<i64>();
                    to_at as i64 - at as i64 + if to_line < line { -between } else { between }
                }
            };
            keys.extend(across(by));
            Some(Click::Keys(keys)).filter(|k| *k != Click::Keys(Vec::new()))
        }
    }
}

/// All lines of what is being typed, where there may be several.
struct Typed {
    lines: Vec<Line>,
    /// The line that the cursor is in, and the letters before it there.
    cursor: (usize, usize),
}

#[derive(Default)]
struct Line {
    /// The cells that its letters begin in.
    cells: Vec<Place>,
    /// How many of them count, without the blanks and suggestions at the end.
    length: usize,
}

impl Typed {
    fn of(terminal: &Terminal) -> Option<Self> {
        let (grid, cursor) = (terminal.grid(), terminal.cursor());
        let at = Place { line: grid.number(cursor.row), column: cursor.column };
        if !terminal.is_typed_at() {
            return None;
        }
        let head = (before(grid, at.line + 1)?..=at.line).find(|&l| grid.typed(l).is_some())?;
        let (mut prompt, mut text) = (grid.typed(head)?, String::new());
        let (mut lines, mut found) = (vec![Line::default()], None);
        for line in head..grid.numbers().end {
            if line > head && !grid.goes_on(line - 1) {
                if line > at.line && is_blank(grid, line, &mut text) {
                    break;
                }
                lines.push(Line::default());
                prompt = further(grid, line);
            }
            let row = grid.line(line)?;
            let index = lines.len() - 1;
            let of = &mut lines[index];
            for (column, cell) in row.cells().iter().enumerate() {
                let here = Place { line, column };
                if here == at {
                    found = Some((index, of.cells.len()));
                }
                if prompt > 0 {
                    prompt -= 1;
                } else if !cell.flags.has(Flags::SPACER) && !cell.flags.has(Flags::WRAP_SPACER) {
                    of.cells.push(here);
                    if !matches!(cell.ch, ' ' | '\0') && !is_suggested(cell) {
                        of.length = of.cells.len();
                    }
                }
            }
        }
        let cursor = found?;
        // Blanks before the cursor were typed.
        let own = &mut lines[cursor.0];
        own.length = own.length.max(cursor.1);
        Some(Self { lines, cursor })
    }

    fn find(&self, to: Place, grid: &Grid) -> Option<(usize, usize)> {
        // Every cell of a wide character is the character.
        let to = Place { column: grid.line(to.line)?.piece(to.column).start, ..to };
        let of = |line: &Line| line.cells.iter().take(line.length).position(|c| *c == to);
        self.lines.iter().enumerate().find_map(|(at, line)| Some((at, of(line)?)))
    }
}

/// What was typed for the command that ran last, in the shell's own words if it has any.
pub fn last(terminal: &Terminal) -> Option<String> {
    if let Some(told) = terminal.told_line() {
        return Some(told.into());
    }
    ran(terminal, terminal.grid().numbers().end).filter(|r| r.has_run(terminal.grid())).find_map(|r| r.text(terminal.grid(), What::Command))
}

/// What was typed at the newest prompt, once it runs. An editor has a screen of its own by then,
/// on which nothing of that stands.
pub fn running(terminal: &Terminal) -> Option<String> {
    let (grid, cursor) = terminal.shell_screen();
    Ran::at(grid, cursor, before(grid, grid.numbers().end)?).text(grid, What::Command)
}

/// The outputs that are put away.
pub fn folds(terminal: &Terminal) -> Folds {
    let (grid, cursor) = (terminal.grid(), terminal.cursor());
    let folded = grid.numbers().filter(|&n| grid.is_folded(n));
    Folds::new(folded.filter_map(|start| Some(Ran::at(grid, cursor, before(grid, start)?).output).filter(|o| o.start == start)))
}

/// The prompt or the marked place to go to from the first line on show, or nothing if the end
/// is next.
pub fn next(grid: &Grid, first: u64, by: i64) -> Option<u64> {
    let marked = |n: &u64| matches!(grid.mark(*n), Some(Mark::Prompt | Mark::Place));
    let mut at = first;
    for _ in 0..by.unsigned_abs() {
        let start = grid.numbers().start;
        at = match if by < 0 { (start..at.max(start)).rev().find(marked) } else { (at + 1..grid.numbers().end).find(marked) } {
            Some(line) => line,
            // The oldest is as far as it goes.
            None if by < 0 => return Some(at),
            None => return None,
        };
    }
    Some(at)
}

pub const UNTOLD: &str = "No finished command was found in this pane. Run a command first, or turn on shell integration.";

fn what(given: &Values) -> What {
    WHATS.iter().find(|w| Some(w.0) == given.get("what").and_then(Value::as_str)).map_or(What::Output, |w| w.1)
}

fn go(app: &mut App, at: usize, by: i64) -> Result<Outcome> {
    let pane = &mut app.console(at, &Values::new())?.pane;
    let to = pane.with(|t| next(t.grid(), pane.first_line(t), by));
    pane.show(to);
    app.windows[at].handle.request_redraw();
    Ok(Outcome::DONE)
}

fn select(app: &mut App, at: usize, what: What) -> Result<Outcome> {
    let pane = &mut app.console(at, &Values::new())?.pane;
    let found = pane.with(|t| {
        let grid = t.grid();
        // Pressed again, it goes on to the one before.
        let known = pane.selection.as_ref().map(Selection::start);
        let from = known.filter(|s| ran(t, s.line + 1).next().and_then(|r| r.part(what)).is_some_and(|p| p.0 == *s));
        let below = match from {
            Some(start) => before(grid, start.line + 1)?,
            None => pane.last_line(t) + 1,
        };
        let (start, end) = ran(t, below).filter(|r| r.has_run(grid)).find_map(|r| r.part(what))?;
        let mut selection = Selection::new(Unit::Cell, start, grid);
        selection.extend(Place { line: end - 1, column: grid.size().columns }, grid);
        let seen = pane.first_line(t) <= start.line && start.line <= pane.last_line(t);
        Some((selection, (!seen).then_some(start.line)))
    });
    let Some((selection, top)) = found else { bail!(UNTOLD) };
    pane.selection = Some(selection);
    if top.is_some() {
        pane.show(top);
    }
    app.windows[at].handle.request_redraw();
    Ok(Outcome::DONE)
}

fn copy(app: &mut App, at: usize, what: What) -> Result<Outcome> {
    let pane = &app.console(at, &Values::new())?.pane;
    let Some(text) = pane.with(|t| ran(t, pane.last_line(t) + 1).filter(|r| r.has_run(t.grid())).find_map(|r| r.text(t.grid(), what))) else { bail!(UNTOLD) };
    app.clipboards.write(Which::Clipboard, &text);
    Ok(Outcome::DONE)
}

fn fold(app: &mut App, at: usize, all: bool) -> Result<Outcome> {
    let pane = &mut app.console(at, &Values::new())?.pane;
    let (starts, away) = pane.with(|t| {
        // One line put away would take as much room.
        let shown = ran(t, pane.last_line(t) + 1).filter(|r| r.output.end - r.output.start > 1);
        let starts: Vec<_> = shown.take(if all { usize::MAX } else { 1 }).map(|r| r.output.start).collect();
        let away = !starts.iter().all(|&s| t.grid().is_folded(s));
        (starts, away)
    });
    if starts.is_empty() {
        bail!(UNTOLD);
    }
    pane.fold(&starts, away);
    app.windows[at].handle.request_redraw();
    Ok(Outcome::DONE)
}

/// What is said of a pane whose lines another machine may still have.
const KEPT_THERE: &str = "Pane cleared here. The app on the remote host is older and may keep earlier output until the shell ends.";
/// The same while there is no line to that machine, which then hears nothing of it.
const COMES_BACK: &str = "Pane cleared locally while {host} is disconnected. Earlier output returns once connected. Clear again then.";

/// What is said of a pane whose screen is held by something that would bring it back.
const SCREEN_STAYS: &str = "Only scrollback was cleared. To clear the pane on Windows, type `cls` or `clear` at the prompt.";

/// What a person has to know who had the screen cleared as well.
fn screen_stays(wanted: bool, keeps: bool) -> Option<String> {
    (wanted && keeps).then(|| SCREEN_STAYS.into())
}

/// What a person has to know of lines that were cleared here and not on the machine they came from.
fn left_there(everywhere: bool, host: Option<&str>, connected: bool) -> Option<String> {
    let host = host?;
    if !connected {
        return Some(COMES_BACK.replace("{host}", host));
    }
    (!everywhere).then(|| KEPT_THERE.into())
}

pub fn commands() -> [Declared; 6] {
    let by = Schema::default().with_default("by", Kind::Integer { min: -10_000, max: 10_000 }, -1, "Number of prompts to jump. Negative values move up; positive values move down.").named_for([("Scroll to previous command", json!(-1)), ("Scroll to next command", json!(1))]);
    let part = || Schema::default().with_default("what", Kind::choice(&WHATS.map(|w| w.0)), "output", "What to include: `output` for what the command printed, `command` for the typed line, or `both` for everything including the prompt.");
    let all = Schema::default().with_default("all", Kind::Bool, false, "Apply to every command in the pane instead of only the last visible one.");
    let count = Schema::default().with_default("count", Kind::Integer { min: 1, max: 10_000 }, 10, "Maximum number of commands to return, starting with the most recent.").with_default("pane", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the pane to act on. Defaults to the current pane.");
    let clear = crate::workspace::naming_pane(Schema::default()).with_default("what", Kind::choice(&["all", "history"]), "all", "Use `all` for everything above the prompt, or `history` for scrollback only. In programs that fill the pane, both clear only scrollback. This cannot be undone.");
    [
        act("scrollback.clear", "Clear pane and scrollback", "Edit", Effect::Risks, clear.called(&["Clear pane and scrollback", "Clear scrollback"]), |app, _, at, given| {
            let content = app.pane_meant(at, given)?.content;
            let screen_too = given["what"] != "history";
            let pane = &mut app.console(at, given)?.pane;
            let stays = screen_stays(screen_too, pane.keeps_screen());
            let everywhere = pane.clear(screen_too);
            // One that only follows clears nothing but what is seen here, and says so all the time.
            let watches = app.console(at, given)?.pane.watches();
            // While that machine is joined again there is a line, but not for this pane yet.
            let connected = !app.hosts.is_cut(content) && !app.hosts.is_over(content);
            if let Some(what) = left_there(everywhere || watches, app.hosts.of(content), connected).or(stays) {
                app.fail(what);
            }
            // What was written down for the next start has the lines still.
            app.changed();
            // The pane may be in another window.
            app.windows.iter().for_each(|w| w.handle.request_redraw());
            Ok(Outcome::DONE)
        }),
        act("prompt.go", "Scroll to previous or next command", "View", Effect::Arranges, by, |app, _, at, given| go(app, at, given["by"].as_i64().unwrap_or(-1))),
        act("prompt.select", "Select from last command", "Edit", Effect::Arranges, part().called(&["Select last command output", "Select last command", "Select last command and output"]), |app, _, at, given| select(app, at, what(given))),
        act("prompt.copy", "Copy from last command", "Edit", Effect::Arranges, part().called(&["Copy last command output", "Copy last typed command", "Copy last command and output"]), |app, _, at, given| copy(app, at, what(given))).needs(&[Right::Clipboard]),
        act("prompt.fold", "Collapse or open last command output", "View", Effect::Arranges, all, |app, _, at, given| fold(app, at, given["all"] == true)),
        act("prompt.list", "Returns the latest commands in a pane with their exit codes", "Scripting", Effect::Reads, count, |app, _, at, given| {
            let count = given["count"].as_u64().unwrap_or(10) as usize;
            let list: Vec<Value> = app.console(at, given)?.pane.with(|t| {
                let told = |r: Ran| json!({ "line": r.prompt, "command": r.text(t.grid(), What::Command), "output": { "from": r.output.start, "to": r.output.end }, "exit": r.exit, "folded": t.grid().is_folded(r.output.start) });
                ran(t, t.grid().numbers().end).take(count).map(told).collect()
            });
            Ok(json!(list).into())
        }).needs(&[Right::Screens]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::grid::Size;

    const A: &str = "\x1b]133;A\x07";
    const B: &str = "\x1b]133;B\x07";
    const C: &str = "\x1b]133;C\x07";

    fn terminal(text: &str) -> Terminal {
        let mut t = Terminal::new(Size { rows: 4, columns: 20 }, 100);
        t.advance(text.as_bytes());
        t
    }

    /// Three that ended, of which one printed nothing, and one being typed.
    fn session() -> Terminal {
        terminal(&format!(
            "{A}~ $ {B}seq 3\r\n{C}1\r\n2\r\n3\r\n\r\n\x1b]133;D;0\x07{A}~ $ {B}true\r\n{C}\x1b]133;D;0\x07{A}top\r\n$ {B}echo a line that is cut\r\n{C}a line that is cut by the width\r\nend\r\n\x1b]133;D;1\x07{A}~ $ {B}ls"
        ))
    }

    #[test]
    fn a_screen_that_stays_is_spoken_of_only_if_it_was_to_go() {
        assert_eq!(screen_stays(true, true).as_deref(), Some(SCREEN_STAYS));
        assert_eq!([screen_stays(false, true), screen_stays(true, false)], [None, None]);
    }

    #[test]
    fn clearing_says_what_another_machine_still_has() {
        assert_eq!(left_there(true, Some("box"), true), None);
        assert_eq!(left_there(false, Some("box"), true).as_deref(), Some(KEPT_THERE));
        // Without a line it does not matter what the last answer was.
        for everywhere in [true, false] {
            assert!(left_there(everywhere, Some("box"), false).unwrap().contains("while box is disconnected"));
            assert_eq!(left_there(everywhere, None, true), None);
        }
    }

    #[test]
    fn a_command_is_what_was_typed_and_what_came_of_it() {
        let t = session();
        let all: Vec<_> = ran(&t, t.grid().numbers().end).collect();
        let texts = |what| all.iter().map(|r| r.text(t.grid(), what)).collect::<Vec<_>>();
        let some = |s: &str| Some(s.to_string());
        assert_eq!(texts(What::Command), [some("ls"), some("echo a line that is cut"), some("true"), some("seq 3")]);
        assert_eq!(texts(What::Output), [None, some("a line that is cut by the width\nend"), None, some("1\n2\n3")]);
        assert_eq!(texts(What::Both)[1], some("top\n$ echo a line that is cut\na line that is cut by the width\nend"));
        assert_eq!(all.iter().map(|r| r.exit).collect::<Vec<_>>(), [None, Some(1), Some(0), Some(0)]);
        assert_eq!(last(&t), some("echo a line that is cut"));
    }

    #[test]
    fn a_prompt_where_nothing_ran_is_not_the_last_command() {
        let newest = |t: &Terminal, what| ran(t, 99).filter(|r| r.has_run(t.grid())).find_map(|r| r.text(t.grid(), what));
        let done = format!("{A}$ {B}ls\r\n{C}out\r\n\x1b]133;D;0\x07");
        for now in ["", "typed", "\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07"] {
            let t = terminal(&format!("{done}{A}$ {B}{now}"));
            assert_eq!((newest(&t, What::Both), newest(&t, What::Command)), (Some("$ ls\nout".into()), Some("ls".into())), "{now:?}");
        }
        // One that runs and has printed nothing yet is.
        let t = terminal(&format!("{done}{A}$ {B}sleep 9\r\n{C}"));
        assert_eq!((newest(&t, What::Both), last(&t)), (Some("$ sleep 9".into()), Some("sleep 9".into())));
    }

    #[test]
    fn a_click_goes_to_the_letter_under_it_and_nowhere_else() {
        let t = terminal(&format!("{A}top line\r\n~ $ {B}echo 漢字 a line cut here\x1b[90m by it\x1b[4D"));
        let on = |line, column| way(&t, Place { line, column });
        // Three rows: the prompt's own, and two of what is typed.
        let cursor = Place { line: t.grid().number(t.cursor().row), column: t.cursor().column };
        assert_eq!(way(&t, cursor), Some(0));
        assert_eq!((on(1, 4), on(1, 9), on(1, 10), on(1, 11)), (Some(-25), Some(-20), Some(-20), Some(-19)));
        assert_eq!((on(0, 2), on(1, 1), on(1, 3)), (None, None, None), "the prompt");
        assert_eq!((on(2, cursor.column + 1), on(3, 0)), (None, None), "a suggestion, and nothing");
        let t = terminal(&format!("{A}$ {B}abc def \x1b[6D"));
        let on = |column| way(&t, Place { line: 0, column });
        assert_eq!((on(2), on(6), on(8), on(9), on(10), on(12)), (Some(-2), Some(2), Some(4), None, None, None));
        assert_eq!(way(&terminal(&format!("{A}$ {B}cat\r\n{C}abc")), Place { line: 1, column: 1 }), None, "a program reads");
    }

    fn keys(t: &Terminal, line: u64, column: usize) -> Vec<(Named, usize)> {
        match clicked(t, Place { line, column }) {
            Some(Click::Keys(keys)) => keys,
            other => panic!("{other:?}"),
        }
    }

    /// Four lines after a prompt, the second short, with the cursor in the last at `|`.
    fn editor(fields: &str) -> Terminal {
        terminal(&format!("\x1b]133;A;{fields}\x07$ {B}first line\r\nab\r\nthird one\r\nlast one\x1b[90m more\x1b[8D"))
    }

    #[test]
    fn a_click_goes_into_other_lines_if_the_shell_can() {
        use Named::{Left, Right, Up};
        let t = editor("cl=m");
        assert_eq!(keys(&t, 3, 0), [(Left, 5)]);
        assert_eq!(keys(&t, 3, 7), [(Right, 2)]);
        // Over the end of each line it is one step.
        assert_eq!(keys(&t, 2, 0), [(Left, 5 + 1 + 9)]);
        assert_eq!(keys(&t, 0, 2), [(Left, 5 + 1 + 9 + 1 + 2 + 1 + 10)]);
        // Neither the prompt, nor what is only suggested, nor where nothing is.
        for (line, column) in [(0, 0), (3, 10), (1, 5), (3, 5)] {
            assert_eq!(clicked(&t, Place { line, column }), None, "{line} {column}");
        }
        // The second line takes the column down to two if the editor does not keep it.
        assert_eq!(keys(&editor("cl=v"), 0, 2), [(Up, 3), (Left, 2)]);
        assert_eq!(keys(&editor("cl=w"), 0, 2), [(Up, 3), (Left, 5)]);
        assert_eq!(keys(&editor("cl=v"), 2, 5), [(Up, 1)]);
        // Who does not say so gets no more than the line where typing began.
        for fields in ["cl=line", ""] {
            assert_eq!(clicked(&editor(fields), Place { line: 2, column: 0 }), None);
        }
    }

    #[test]
    fn the_prompts_of_further_lines_are_not_typed() {
        let more = |kind: &str| format!("\x1b]133;{kind}\x07> {B}");
        let text = format!("\x1b]133;A;cl=m\x07$ {B}for a in 1\r\n{}do x\r\n{}done", more("A;k=s"), more("P;k=c"));
        let mut t = terminal(&text);
        assert_eq!(keys(&t, 1, 2), [(Named::Left, 4 + 1 + 4)]);
        assert_eq!(clicked(&t, Place { line: 1, column: 0 }), None);
        for columns in [20, 7, 30] {
            t.resize(Size { rows: 4, columns }, (8, 16));
            while t.rewrap_more(100) {}
            assert_eq!(running(&t).as_deref(), Some("for a in 1\ndo x\ndone"), "{columns}");
        }
        // One at the right leaves the first as it is.
        let t = terminal(&format!("{A}$ \x1b]133;P;k=r\x07{B}ls"));
        assert_eq!(running(&t), Some("ls".into()));
        let mut again = Terminal::new(Size { rows: 4, columns: 20 }, 100);
        again.print_again(&terminal(&format!("{text}\r\n{C}1\r\n\x1b]133;D;0\x07")).written(50));
        assert_eq!(last(&again).as_deref(), Some("for a in 1\ndo x\ndone"));
    }

    #[test]
    fn a_shell_that_asks_for_clicks_is_told_of_those_on_what_is_typed() {
        let t = editor("click_events=1");
        assert_eq!(clicked(&t, Place { line: 1, column: 1 }), Some(Click::Told { row: 1, column: 1 }));
        assert_eq!((clicked(&t, Place { line: 0, column: 1 }), clicked(&t, Place { line: 1, column: 9 })), (None, None));
        // A program that runs is not the shell.
        let t = terminal(&format!("\x1b]133;A;click_events=1\x07$ {B}cat\r\n{C}abc"));
        assert_eq!(clicked(&t, Place { line: 0, column: 2 }), None);
    }

    #[test]
    fn a_marked_place_is_a_step_like_a_prompt() {
        let t = terminal(&format!("{A}$ {B}x\r\n{C}1\r\n\x1b]633;SetMark\x072\r\n3\r\n{A}$ "));
        assert_eq!([next(t.grid(), 4, -1), next(t.grid(), 2, -1), next(t.grid(), 0, 1)], [Some(2), Some(0), Some(2)]);
        // The output of the command goes on after it.
        assert_eq!(ran(&t, 4).next().unwrap().text(t.grid(), What::Output), Some("1\n2\n3".into()));
    }

    #[test]
    fn a_command_is_called_what_the_shell_calls_it_and_kept_as_it_stands_there() {
        let t = terminal(&format!("{A}$ {B}ls\r\n\x1b]133;C;cmdline_url=rm%20-r\x07out\r\n\x1b]133;D;0\x07"));
        assert_eq!(last(&t), Some("rm -r".into()));
        // What is typed again after a start is only what the person could read.
        assert_eq!(running(&t), Some("ls".into()));
    }

    #[test]
    fn what_an_editor_was_started_with_is_known_while_it_fills_the_window() {
        let started = format!("{A}$ {B}ls\r\n{C}out\r\n\x1b]133;D;0\x07{A}$ {B}vim a line too long.txt\r\n{C}");
        for begins in ["\x1b[?1049h", "\x1b[?1047h"] {
            let mut t = terminal(&format!("{started}{begins}\x1b[2J\x1b[Hits own text\r\nand more"));
            assert_eq!(running(&t).as_deref(), Some("vim a line too long.txt"), "{begins:?}");
            for columns in [7, 30] {
                t.resize(Size { rows: 4, columns }, (8, 16));
                while t.rewrap_more(100) {}
                assert_eq!(running(&t).as_deref(), Some("vim a line too long.txt"), "{begins:?} {columns}");
            }
        }
    }

    #[test]
    fn shells_that_tell_less_are_understood_too() {
        // Where output begins is not told, as by the prompt that Windows Terminal suggests.
        let t = terminal(&format!("{A}PS> {B}dir a folder with a name\r\nx\r\ny\r\n{A}PS> {B}"));
        let all: Vec<_> = ran(&t, t.grid().numbers().end).map(|r| (r.text(t.grid(), What::Command), r.text(t.grid(), What::Output))).collect();
        assert_eq!(all, [(None, None), (Some("dir a folder with a name".into()), Some("x\ny".into()))]);
        // Only prompts are.
        let t = terminal(&format!("{A}$ ls\r\nx\r\n{A}$ "));
        assert_eq!(ran(&t, 99).nth(1).unwrap().text(t.grid(), What::Output), Some("x".into()));
        // Nothing is.
        let t = terminal("$ ls\r\nx\r\n$ ");
        assert!(ran(&t, 99).next().is_none() && last(&t).is_none() && folds(&t).is_empty());
        assert_eq!((next(t.grid(), 1, -1), next(t.grid(), 1, 1)), (Some(1), None));
    }

    #[test]
    fn a_prompt_of_several_lines_is_one_step_both_ways() {
        let t = session();
        let prompts: Vec<_> = ran(&t, t.grid().numbers().end).map(|r| r.prompt).collect();
        let steps = |from, by| std::iter::successors(next(t.grid(), from, by), |&l| next(t.grid(), l, by).filter(|n| *n != l)).collect::<Vec<_>>();
        assert_eq!(steps(t.grid().numbers().end, -1), prompts);
        assert_eq!(steps(prompts[3], 1), prompts[..3].iter().rev().copied().collect::<Vec<_>>());
        assert_eq!((next(t.grid(), prompts[3], 3), next(t.grid(), prompts[3], 4)), (Some(prompts[0]), None));
    }

    #[test]
    fn folds_find_their_lines_again_at_another_width() {
        let mut t = session();
        let of = |t: &Terminal, nth| ran(t, t.grid().numbers().end).nth(nth).unwrap().output;
        for nth in [1, 3] {
            let start = of(&t, nth).start;
            t.fold(start, true);
        }
        for columns in [20, 7, 33] {
            t.resize(Size { rows: 4, columns }, (8, 16));
            while t.rewrap_more(100) {}
            assert_eq!(folds(&t), Folds::new([of(&t, 3), of(&t, 1)]), "{columns}");
        }
        // What is cleared is folded no more.
        t.advance(b"\x1b[H\x1b[2J\x1b[3J");
        assert!(folds(&t).is_empty());
    }
}
