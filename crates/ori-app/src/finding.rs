//! The search of one pane as the person sees it: a line to type in, the match they are
//! at, and what shows of the others. It never moves the view but for what they do.

use crate::app::App;
use crate::commands::{act, Declared, Outcome};
use crate::find::{Case, Find, Match, Said, Way};
use crate::keys::Chord;
use crate::picker;
use crate::select::Place;
use crate::theme::Found;
use ori_core::{Effect, Kind, Right, Schema, Values};
use ori_render::folds::Folds;
use ori_render::screen::Mark;
use ori_ui::Field;
use ori_vt::Terminal;
use ori_vt::input::{Key, Mods, Named};
use serde_json::{Value, json};
use std::ops::Range;
use std::time::{Duration, Instant};

/// How long the terminal is held at once, and how often in one frame. What is printed
/// meanwhile gets its turn in between.
pub const BITE: Duration = Duration::from_millis(1);
pub const BITES: usize = 4;

/// What is looked for and how. It is remembered until the app ends and never written down:
/// people look for passwords too.
#[derive(Debug, Clone, Default)]
pub struct Wanted {
    pub text: String,
    /// Whether the text is a pattern.
    pub pattern: bool,
    /// Whether capital letters are told from small ones whatever the setting says.
    pub exact: bool,
}

/// The way to a match that was not found yet.
#[derive(Debug, Clone, Copy)]
struct Wish {
    from: Place,
    way: Way,
    /// Typing looks for the nearest one, a step goes on around the end.
    step: bool,
    /// Nothing was found on the first way.
    turned: bool,
    /// Whether the view goes there.
    moves: bool,
}

/// How many were found, whether that is all, and which one the person is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Count {
    found: usize,
    all: bool,
    index: Option<usize>,
}

pub struct Finding {
    pub field: Field,
    /// Whether it has the keyboard, and not the program.
    pub typing: bool,
    pub wanted: Wanted,
    case: Case,
    find: Option<Find>,
    problem: Option<String>,
    here: Option<Match>,
    /// From where typing looks: it always finds what is nearest to where it began.
    from: Place,
    wish: Option<Wish>,
    /// The last step went on at the other end.
    around: bool,
    count: Count,
    /// What the grid was when it was last looked at.
    seen: Option<(bool, usize, u64)>,
    more: bool,
    changed: bool,
    pub marks: Vec<Mark>,
}

const START: Place = Place { line: 0, column: 0 };
const END: Place = Place { line: u64::MAX, column: 0 };

impl Finding {
    /// Looks for the match nearest to a place, upwards first.
    pub fn new(wanted: Wanted, case: Case, from: Place) -> Self {
        let mut field = Field::default();
        field.insert(&wanted.text);
        field.select_all();
        let mut finding = Self { field, typing: true, wanted, case, find: None, problem: None, here: None, from, wish: None, around: false, count: Count::default(), seen: None, more: false, changed: true, marks: Vec::new() };
        finding.begin();
        finding
    }

    /// Looks for something else, or in another way.
    fn begin(&mut self) {
        self.wanted.text = self.field.text().into();
        let case = if self.wanted.exact { Case::Always } else { self.case };
        let made = Find::new(&self.wanted.text, self.wanted.pattern, case);
        (self.find, self.problem) = made.map_or_else(|e| (None, Some(e)), |f| (f, None));
        (self.here, self.count, self.around, self.changed) = (None, Count::default(), false, true);
        self.wish = self.find.is_some().then_some(Wish { from: self.from, way: Way::Older, step: false, turned: false, moves: true });
    }

    pub fn set_case(&mut self, case: Case) {
        if std::mem::replace(&mut self.case, case) != case {
            self.begin();
        }
    }

    /// Does something to the line, and looks anew if its text is another then.
    pub fn edit(&mut self, change: impl FnOnce(&mut Self)) {
        change(self);
        self.changed = true;
        if self.field.text() != self.wanted.text {
            self.begin();
        }
    }

    pub fn step(&mut self, way: Way) {
        let from = match (self.here, way) {
            (Some(here), Way::Older) => here.start,
            (Some(here), Way::Newer) => Place { column: here.start.column + 1, ..here.start },
            (None, _) => self.from,
        };
        self.wish = self.find.is_some().then_some(Wish { from, way, step: true, turned: false, moves: true });
    }

    /// Whether there is more to look through, for which it wants to be called again soon.
    pub fn wants(&self) -> bool {
        self.more
    }

    /// Whether what it says of itself is new since the last call.
    pub fn news(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn work(&mut self, terminal: &Terminal, until: Instant) -> bool {
        self.more = self.find.as_mut().is_some_and(|f| f.work(terminal.grid(), terminal.is_alternate(), until));
        self.more
    }

    /// Takes in what the terminal holds now and marks what shows of it. Gives the line
    /// that the view should begin with, if it is to move or to stay where output would
    /// move it.
    /// What is found in a fold opens it.
    pub fn look(&mut self, terminal: &Terminal, first: u64, folds: &mut Folds, colors: &Found) -> Option<u64> {
        let rows = terminal.grid().size().rows as u64;
        let grid = terminal.grid();
        self.marks.clear();
        self.work(terminal, Instant::now());
        let find = self.find.as_ref()?;
        let before = (self.here, self.around);
        let seen = (terminal.is_alternate(), grid.size().columns, grid.revision());
        let was = self.seen.replace(seen);
        if was.is_some_and(|w| (w.0, w.1) != (seen.0, seen.1)) {
            // Its lines have other numbers now. The nearest in view is most likely the same.
            self.from = Place { line: folds.down(first, rows), column: 0 };
            self.here = None;
            self.wish.get_or_insert(Wish { from: self.from, way: Way::Older, step: false, turned: false, moves: false });
        } else if was != Some(seen)
            && let Some(here) = self.here
            && !find.on(grid, here.start.line..here.end.line + 1).contains(&here)
        {
            // It was written over, or is gone from the end of the history.
            self.from = here.start;
            self.here = None;
        }
        let mut top = None;
        while let Some(wish) = &mut self.wish {
            match find.from(grid, wish.from, wish.way) {
                Said::Unknown => break,
                Said::Found(found) => {
                    let lines = found.start.line..=found.end.line;
                    let shows = |line| folds.of(line).is_none() && (0..rows as i64).contains(&folds.rows(first, line));
                    let seen = lines.clone().all(shows);
                    if wish.moves {
                        folds.retain(|f| f.lines.end <= *lines.start() || f.lines.start > *lines.end());
                        top = Some(if seen { first } else { folds.up(found.start.line, rows / 2) });
                    }
                    self.around = wish.step && wish.turned;
                    self.here = Some(found);
                    if wish.step {
                        self.from = Place { column: found.start.column + 1, ..found.start };
                    }
                    self.wish = None;
                }
                Said::Nothing if wish.turned => {
                    self.here = None;
                    self.wish = None;
                }
                Said::Nothing => {
                    wish.turned = true;
                    match (wish.step, wish.way) {
                        (true, Way::Older) => wish.from = END,
                        (true, Way::Newer) => wish.from = START,
                        (false, _) => wish.way = Way::Newer,
                    }
                }
            }
        }
        let (found, all) = find.found();
        if was != Some(seen) || before != (self.here, self.around) || (found, all) != (self.count.found, self.count.all) {
            let count = Count { found, all, index: self.here.and_then(|h| find.index(grid, &h)) };
            self.changed |= count != self.count || before != (self.here, self.around);
            self.count = count;
        }
        let start = top.unwrap_or(first).clamp(grid.numbers().start, grid.number(0));
        // Of the line after the last a part may show.
        for lines in folds.runs(start, rows + 1) {
            for found in find.on(grid, lines.clone()) {
                let (text, back) = if self.here == Some(found) { (colors.here_text, colors.here) } else { (colors.text, colors.back) };
                let marked = (found.start.line.max(lines.start)..(found.end.line + 1).min(lines.end)).filter(|l| folds.of(*l).is_none());
                self.marks.extend(marked.map(|line| Mark { line, columns: found.columns(line, grid.size().columns), text: Some(text), back: Some(back), under: None }));
            }
        }
        top
    }

    /// Whether something was found that begins on these rows.
    pub fn any(&self, rows: Range<u64>) -> bool {
        self.find.as_ref().is_some_and(|f| f.any(rows))
    }

    /// Goes to the first that begins on these rows.
    pub fn go(&mut self, rows: Range<u64>) {
        let from = Place { line: rows.start, column: 0 };
        self.wish = self.find.is_some().then_some(Wish { from, way: Way::Newer, step: true, turned: false, moves: true });
    }

    /// How much was found so far.
    pub fn found(&self) -> usize {
        self.count.found
    }

    pub fn here(&self) -> Option<&Match> {
        self.here.as_ref()
    }

    /// The text of the match the person is at.
    pub fn text(&self, terminal: &Terminal) -> Option<String> {
        let (here, grid) = (self.here?, terminal.grid());
        Some((here.start.line..=here.end.line).filter_map(|l| Some(grid.line(l)?.text(here.columns(l, grid.size().columns)))).collect())
    }

    /// How it went, in few words, and whether that is bad news.
    pub fn told(&self) -> (String, bool) {
        let Count { found, all, index } = self.count;
        match (&self.problem, index) {
            (Some(problem), _) => (problem.clone(), true),
            _ if self.find.is_none() => (String::new(), false),
            (_, Some(index)) => (format!("{} of {found}{}", index + 1, if self.around { ", wrapped around" } else { "" }), false),
            _ if found == 0 && all => ("No matches".into(), true),
            // More to come.
            _ if !all => (format!("{found}…"), false),
            _ => (format!("{found} found"), false),
        }
    }

    pub fn state(&self) -> Value {
        let Count { found, all, index } = self.count;
        json!({
            "text": self.field.text(), "typing": self.typing, "pattern": self.wanted.pattern, "exact": self.wanted.exact, "problem": self.problem, "says": self.told().0,
            "found": found, "all": all, "index": index, "around": self.around,
            "here": self.here.map(|h| json!({ "line": h.start.line, "column": h.start.column, "end_line": h.end.line, "end_column": h.end.column })),
        })
    }
}

impl App {
    /// The search of the pane that has the keyboard in a window.
    pub fn finding(&mut self, at: usize) -> Option<&mut Finding> {
        self.console(at, &Values::new()).ok()?.pane.finding.as_deref_mut()
    }

    /// Whether what is typed goes to a search and not to a program.
    pub fn is_finding(&mut self, at: usize) -> bool {
        self.windows[at].overlay.is_none() && self.finding(at).is_some_and(|f| f.typing)
    }

    fn change_find(&mut self, at: usize, change: impl FnOnce(&mut Finding)) -> bool {
        let Some(finding) = self.finding(at) else { return false };
        finding.edit(change);
        self.last_find = finding.wanted.clone();
        self.windows[at].refresh();
        true
    }

    /// Text for the search. False if it does not have the keyboard.
    pub fn type_find(&mut self, at: usize, text: &str) -> bool {
        self.is_finding(at) && self.change_find(at, |f| f.field.insert(text))
    }

    /// A key for the search. False if that has no use for it, or not the keyboard.
    pub fn press_find(&mut self, at: usize, chord: Chord) -> bool {
        if !self.is_finding(at) {
            return false;
        }
        let shift = chord.mods() == Mods::SHIFT;
        let plain = chord.mods() == Mods::default();
        match chord.key() {
            // While keys select, they go on from what was found.
            Some(Key::Named(Named::Enter)) if plain && self.console(at, &Values::new()).is_ok_and(|c| c.pane.caret.is_some()) => self.end_typing(at),
            Some(Key::Named(Named::Enter)) if plain => self.step_find(at, Way::Older),
            Some(Key::Named(Named::Enter)) if shift => self.step_find(at, Way::Newer),
            Some(Key::Named(Named::Up)) if plain => self.step_find(at, Way::Older),
            Some(Key::Named(Named::Down)) if plain => self.step_find(at, Way::Newer),
            Some(Key::Named(Named::Escape)) if plain => self.close_find(at),
            Some(Key::Char('c')) if chord.mods() == Mods::ALT => return self.change_find(at, toggle_exact),
            Some(Key::Char('r')) if chord.mods() == Mods::ALT => return self.change_find(at, toggle_pattern),
            _ => {
                let mut took = false;
                self.change_find(at, |f| took = picker::typed(&mut f.field, chord));
                return took;
            }
        }
        true
    }

    /// Copies what is selected in the search, or else the match. False if it has not the
    /// keyboard.
    pub fn copy_find(&mut self, at: usize) -> bool {
        if !self.is_finding(at) {
            return false;
        }
        let Ok(console) = self.console(at, &Values::new()) else { return false };
        let Some(finding) = &console.pane.finding else { return false };
        let text = match finding.field.selected() {
            "" => console.pane.with(|t| finding.text(t)),
            selected => Some(selected.into()),
        };
        text.into_iter().for_each(|t| self.clipboards.write(crate::clipboard::Which::Clipboard, &t));
        true
    }

    fn end_typing(&mut self, at: usize) {
        if let Some(finding) = self.finding(at) {
            finding.typing = false;
        }
        self.windows[at].refresh();
    }

    fn step_find(&mut self, at: usize, way: Way) {
        if let Some(finding) = self.finding(at) {
            finding.step(way);
            self.windows[at].refresh();
        }
    }

    /// The view stays where the search has led.
    pub fn close_find(&mut self, at: usize) {
        if let Ok(console) = self.console(at, &Values::new()) {
            console.pane.stop_finding();
            self.windows[at].refresh();
        }
    }

    /// Goes on with the last search if none is open.
    fn reopen_find(&mut self, at: usize) -> anyhow::Result<()> {
        if self.finding(at).is_some() {
            return Ok(());
        }
        self.open_find(at, None)?;
        if self.console(at, &Values::new())?.pane.caret.is_some() {
            self.end_typing(at);
        }
        Ok(())
    }

    fn open_find(&mut self, at: usize, text: Option<String>) -> anyhow::Result<()> {
        let (mut wanted, case) = (self.last_find.clone(), self.settings.now.case);
        let pane = &mut self.console(at, &Values::new())?.pane;
        // What is selected is most likely what is meant.
        let selected = pane.selected().filter(|s| !s.trim().is_empty() && !s.contains('\n'));
        let given = text.is_some() || selected.is_some();
        if let Some(text) = text.or(selected) {
            // It is no pattern, whatever the last one was.
            wanted.pattern &= pane.selection.take().is_none();
            wanted.text = text;
        }
        match &mut pane.finding {
            Some(finding) => {
                finding.typing = true;
                finding.edit(|f| {
                    if given {
                        f.wanted.pattern = wanted.pattern;
                        f.field.select_all();
                        f.field.insert(&wanted.text);
                    }
                    f.field.select_all();
                });
            }
            None => pane.start_finding(wanted, case),
        }
        self.last_find = pane.finding.as_ref().map(|f| f.wanted.clone()).unwrap_or_default();
        self.windows[at].preedit.clear();
        self.windows[at].refresh();
        Ok(())
    }
}

fn toggle_exact(finding: &mut Finding) {
    finding.wanted.exact ^= true;
    finding.begin();
}

fn toggle_pattern(finding: &mut Finding) {
    finding.wanted.pattern ^= true;
    finding.begin();
}

pub fn commands() -> [Declared; 6] {
    let none = Schema::default;
    let text = none().with_default("text", Kind::Text.optional(), Value::Null, "Text to search for. Uses the current selection when omitted, or the previous search if nothing is selected.");
    [
        act("find.open", "Find", "Edit", Effect::Arranges, text, |app, _, at, given| {
            app.open_find(at, given.get("text").and_then(Value::as_str).map(String::from))?;
            Ok(Outcome::DONE)
        // The view goes to what is found, which tells whether it stands there.
        }).needs_for(|given| given.get("text").is_some_and(Value::is_string).then_some(Right::Screens)),
        act("find.older", "Find previous match (up)", "Edit", Effect::Arranges, none(), |app, _, at, _| {
            app.reopen_find(at)?;
            app.step_find(at, Way::Older);
            Ok(Outcome::DONE)
        }),
        act("find.newer", "Find next match (down)", "Edit", Effect::Arranges, none(), |app, _, at, _| {
            app.reopen_find(at)?;
            app.step_find(at, Way::Newer);
            Ok(Outcome::DONE)
        }),
        act("find.exact", "Toggle case-sensitive search", "Edit", Effect::Arranges, none(), |app, _, at, _| {
            app.reopen_find(at)?;
            app.change_find(at, toggle_exact);
            Ok(Outcome::DONE)
        }),
        act("find.pattern", "Toggle regular expression search", "Edit", Effect::Arranges, none(), |app, _, at, _| {
            app.reopen_find(at)?;
            app.change_find(at, toggle_pattern);
            Ok(Outcome::DONE)
        }),
        act("find.close", "Close search bar", "Edit", Effect::Arranges, none(), |app, _, at, _| {
            app.close_find(at);
            Ok(Outcome::DONE)
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use ori_vt::grid::Size;

    const ROWS: u64 = 10;

    struct View {
        t: Terminal,
        finding: Finding,
        /// The line at the top; none follows the output.
        top: Option<u64>,
    }

    impl View {
        fn new(limit: usize, lines: usize, text: &str) -> Self {
            let mut t = Terminal::new(Size { rows: ROWS as usize, columns: 30 }, limit);
            (0..lines).for_each(|n| t.advance(format!("line {n}{}\r\n", if n % 100 == 50 { " needle" } else { "" }).as_bytes()));
            let from = Place { line: t.grid().number(0) + ROWS, column: 0 };
            Self { t, finding: Finding::new(Wanted { text: text.into(), ..Wanted::default() }, Case::Smart, from), top: None }
        }

        /// Draws until nothing is left to look through. Gives the line of the match.
        fn draw(&mut self) -> Option<u64> {
            loop {
                let grid = self.t.grid();
                let first = self.top.unwrap_or(u64::MAX).clamp(grid.numbers().start, grid.number(0));
                self.top = self.finding.look(&self.t, first, &mut Folds::default(), &Theme::built_in().found).or(self.top);
                if !self.finding.wants() {
                    return self.finding.here().map(|h| h.start.line);
                }
            }
        }

        fn step(&mut self, way: Way) -> Option<u64> {
            self.finding.step(way);
            self.draw()
        }
    }

    #[test]
    fn typing_stays_at_the_nearest_and_steps_go_around() {
        let mut v = View::new(5000, 500, "n");
        assert_eq!(v.draw(), Some(v.t.grid().number(0) + ROWS - 2), "the n of the last line");
        v.finding.edit(|f| f.field.insert("needle"));
        assert_eq!((v.draw(), v.finding.told()), (Some(450), ("5 of 5".into(), false)));
        // In the middle of the view, and marked apart from the others.
        assert_eq!(v.top, Some(445));
        assert_eq!((v.finding.marks.len(), v.finding.marks[0].back), (1, Some(Theme::built_in().found.here)));
        assert_eq!([v.step(Way::Older), v.step(Way::Older), v.step(Way::Newer)], [350, 250, 350].map(Some));
        assert_eq!([v.step(Way::Newer), v.step(Way::Newer)], [450, 50].map(Some));
        assert_eq!(v.finding.told().0, "1 of 5, wrapped around");
        assert_eq!((v.step(Way::Older), v.finding.told().0.as_str()), (Some(450), "5 of 5, wrapped around"));
        v.finding.edit(|f| f.field.insert("s"));
        assert_eq!((v.draw(), v.finding.told()), (None, ("No matches".into(), true)));
        v.finding.edit(|f| f.field.delete(ori_ui::Move::Left));
        assert_eq!(v.draw(), Some(450), "from where the last step led");
    }

    #[test]
    fn output_neither_moves_the_view_nor_changes_the_match() {
        let mut v = View::new(5000, 500, "needle");
        v.draw();
        let top = v.top;
        for n in 0..300 {
            v.t.advance(format!("a needle {n}\r\n").as_bytes());
            assert_eq!((v.draw(), v.top), (Some(450), top));
        }
        assert_eq!(v.finding.told().0, "5 of 305");
        assert_eq!(v.step(Way::Older), Some(350));
        assert_eq!([v.step(Way::Newer), v.step(Way::Newer)], [Some(450), Some(500)]);
    }

    #[test]
    fn a_match_that_is_gone_is_no_longer_said_to_be_there() {
        let mut v = View::new(200, 160, "needle");
        assert_eq!((v.draw(), v.finding.told().0.as_str()), (Some(150), "2 of 2"));
        v.t.advance("more\r\n".repeat(400).as_bytes());
        assert_eq!((v.draw(), v.finding.told()), (None, ("No matches".into(), true)));
        v.t.advance(b"needle");
        v.draw();
        assert_eq!(v.finding.told().0, "1 found");
        assert!(v.step(Way::Older).is_some());
        v.t.advance(b"\x1b[2K\r");
        assert_eq!((v.draw(), v.finding.told().0.as_str()), (None, "No matches"));
    }

    #[test]
    fn another_width_keeps_a_match_and_the_view() {
        let mut v = View::new(5000, 500, "needle");
        v.draw();
        v.top = v.t.resize_around(Size { rows: ROWS as usize, columns: 10 }, (8, 16), v.top.unwrap());
        while v.t.rewrap_more(100) {
            v.draw();
        }
        let top = v.top;
        let here = v.draw().unwrap();
        assert_eq!((v.finding.told().0.as_str(), v.top), ("5 of 5", top));
        assert_eq!(v.finding.text(&v.t).as_deref(), Some("needle"));
        assert!(v.t.grid().goes_on(here), "the word is cut by the width now");
    }

    #[test]
    fn a_bad_pattern_says_what_is_wrong_with_it() {
        let mut v = View::new(100, 60, "line [");
        assert_eq!((v.draw(), v.finding.told()), (None, ("No matches".into(), true)));
        toggle_pattern(&mut v.finding);
        assert_eq!((v.draw(), v.finding.told()), (None, ("unclosed character class".into(), true)));
        v.finding.edit(|f| f.field.insert("0]$"));
        v.finding.edit(|f| f.field.select_all());
        v.finding.edit(|f| f.field.insert("line [0-9]0$"));
        // Line 50 ends with another word.
        assert_eq!((v.draw(), v.finding.told().0.as_str()), (Some(40), "4 of 4"));
    }
}
