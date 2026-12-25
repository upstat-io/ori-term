//! A pane as the person handles it: a program at a place in a window, with the
//! pointer, the wheel and the text selection. Points are pixels of the window.

use crate::doing;
use crate::flags::{self, Flags};
use crate::gliding::Gliding;
use crate::handing::Handing;
use crate::system;
use crate::clipboard::asking::Request;
use crate::clipboard::reading::Asked;
use crate::clipboard::{Clipboards, Which};
use crate::marks::{self, Click};
use crate::offering::Offer;
use crate::percent;
use crate::printed::Turn;
use crate::pane::{Begin, Pane, Rules, Wake};
use crate::select::{Place, Selection, Unit};
use crate::selecting::Caret;
use crate::commands::Handler;
use crate::settings::{Motion, Store};
use crate::theme::Theme;
use crate::tmux::Tie;
use anyhow::Result;
use ori_core::Registry;
use ori_mux::{ContentId, Rect};
use ori_render::folds::Fold;
use ori_render::quad;
use ori_render::text::Cells;
use ori_vt::input::{self, Button, Key, KeyEvent, Mods, Mouse, Spot};
use ori_vt::mode::Mode;
use ori_vt::palette::Rgb;
use ori_vt::Terminal;
use ori_vt::terminal::{Context, Progress, Window as Around};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event::{MouseScrollDelta, TouchPhase};

/// Two clicks within this time and on one spot are a double click.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);

pub type Consoles = HashMap<ContentId, Console>;

/// Where a pane is in its window and how large its cells are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Site {
    pub area: Rect,
    /// Room between the edge of the area and the cells.
    pub padding: i32,
    /// The same at the right, where the scrollbar is.
    pub beside: i32,
    pub cells: Cells,
    /// The columns and rows that somebody else gave it, whatever room there is.
    pub given: Option<(u16, u16)>,
}

impl Site {
    /// The grid that fits or was given, at least one cell each way.
    fn grid(&self) -> ori_pty::Size {
        let room = |length: u32, cell: i32| (length as i32 / cell).clamp(1, 4096) as u16;
        let (width, height) = (self.area.width.saturating_sub((self.padding + self.beside) as u32), self.area.height.saturating_sub(2 * self.padding as u32));
        let (columns, rows) = self.given.map_or_else(|| (room(width, self.cells.width), room(height, self.cells.height)), |(columns, rows)| (columns.max(1), rows.max(1)));
        ori_pty::Size { rows, columns, width: columns.saturating_mul(self.cells.width as u16), height: rows.saturating_mul(self.cells.height as u16) }
    }

    pub fn origin(&self) -> (i32, i32) {
        (self.area.x + self.padding, self.area.y + self.padding)
    }
}

pub struct Console {
    pub pane: Pane,
    /// The settings it goes by, unless those outside all profiles.
    pub profile: Option<String>,
    /// The colours it was given last, and how many lines it keeps.
    dress: (Arc<Theme>, Rules),
    /// Lines that one notch of the wheel moves.
    notch: f64,
    /// Whether what is selected goes to the clipboard.
    copies: bool,
    /// Where the last click was, for one with Shift held.
    clicked: Option<Place>,
    /// The name of the program it was opened for.
    pub program: String,
    /// What it was asked to run instead of the shell.
    pub command: Vec<String>,
    /// Put at its first prompt for the person to run, or not.
    pub offer: Option<Offer>,
    /// Whether its shell was started so that it tells of its prompts.
    pub tells: bool,
    /// What its programs want of the clipboard.
    pub asked: Asked<Request>,
    /// What programs and plugins say about it. Shells and editors use them to tell
    /// what they are at.
    pub variables: BTreeMap<String, String>,
    /// Words on its tab that plugins and scripts put there.
    pub flags: Flags,
    /// As its programs were told last.
    pub visible: bool,
    title: String,
    /// What the program calls its tab, if that is something else than the window.
    tab_title: Option<String>,
    /// What programs hear of the window it is in.
    around: Around,
    /// Where the shell says it is, which it need not do.
    pub directory: Option<PathBuf>,
    /// Something was printed while the pane was out of sight.
    pub news: bool,
    /// Since when a command runs at its prompt, if the shell tells.
    pub started: Option<Instant>,
    /// A long one ended while nobody looked, and whether it went well.
    pub done: Option<bool>,
    /// How far the program says it is.
    pub progress: Option<Progress>,
    /// What the program wants its tab to be marked with.
    pub tab: Option<Rgb>,
    /// The program takes what is dragged over it.
    pub handing: Option<Handing>,
    pub site: Site,
    /// How much larger its text is than that of the window, in logical pixels.
    pub steps: f32,
    pub tmux: Option<Tie>,
    /// By which printed lines are told apart from those that were there.
    pub turn: Turn,
    size: ori_pty::Size,
    pointer: (f64, f64),
    /// The pointer is over it.
    over: bool,
    held: Option<Button>,
    clicks: (Option<Instant>, (usize, usize), usize),
    /// Whether the text follows the fingers, or goes by whole lines.
    smooth: bool,
    /// Parts of a line that fingers have moved so far without anything to show for it.
    scrolled: f64,
    /// The same to the side.
    shifted: f64,
    /// How the text goes on by itself, whether it may, and where that left it.
    gliding: Gliding,
    motion: Motion,
    left_at: (Option<u64>, f64),
}

/// How far a wheel or fingers went, in lines or, for programs that take the wheel, in
/// notches. For each of those they move some lines, as we do.
fn passed(delta: MouseScrollDelta, line: f64, notches: bool, lines: f64) -> f64 {
    match (delta, notches) {
        (MouseScrollDelta::LineDelta(_, y), true) => y as f64,
        (MouseScrollDelta::LineDelta(_, y), false) => y as f64 * lines,
        (MouseScrollDelta::PixelDelta(by), true) => by.y / line / lines,
        (MouseScrollDelta::PixelDelta(by), false) => by.y / line,
    }
}

/// The way to the side as one up or down, if it goes there more than up or down: no
/// finger moves quite straight.
fn sideways(delta: MouseScrollDelta) -> Option<MouseScrollDelta> {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => (x.abs() > y.abs()).then_some(MouseScrollDelta::LineDelta(0.0, x)),
        MouseScrollDelta::PixelDelta(by) => (by.x.abs() > by.y.abs()).then(|| MouseScrollDelta::PixelDelta((0.0, by.x).into())),
    }
}

/// Where a selection goes that is done.
fn boards(text: &str, copies: bool) -> &'static [Which] {
    // Blanks alone are nobody's wish, and would cost what was copied before.
    if copies && !text.trim().is_empty() { &[Which::Primary, Which::Clipboard] } else { &[Which::Primary] }
}

/// Whether a device tells more than notches: fingers, or a wheel that turns freely. Some
/// systems tell of both as parts of a notch.
pub fn fine(delta: MouseScrollDelta) -> bool {
    match delta {
        MouseScrollDelta::LineDelta(_, y) => y.fract() != 0.0,
        MouseScrollDelta::PixelDelta(_) => true,
    }
}

/// More than any program needs, and too few to fill memory with.
const MOST_VARIABLES: usize = 64;

/// Lines more a step, however far the pointer is away.
const FASTEST: f64 = 10.0;

pub enum Clicked {
    Nothing,
    Changed,
    Pastes(String),
    /// What was selected last goes to a program that wants to choose what of it.
    Tells,
}

impl Console {
    pub fn spawn(host: &dyn ori_pty::Host, begin: &Begin, site: Site, rules: Rules, theme: &Arc<Theme>, wake: impl Wake) -> Result<Self> {
        let spec = begin.spec;
        let program = spec.command.first().map_or_else(ori_pty::shell, Into::into);
        let program = Path::new(&program).file_stem().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let size = site.grid();
        Ok(Self {
            pane: Pane::spawn(host, begin, size, rules, theme, wake)?,
            profile: None,
            dress: (theme.clone(), rules),
            notch: 3.0,
            copies: false,
            clicked: None,
            smooth: true,
            program,
            command: spec.command.clone(),
            offer: None,
            tells: false,
            asked: Asked::default(),
            variables: BTreeMap::new(),
            flags: Flags::new(),
            visible: true,
            title: String::new(),
            tab_title: None,
            around: Around::default(),
            directory: None,
            news: false,
            started: None,
            done: None,
            progress: None,
            tab: None,
            handing: None,
            site,
            steps: 0.0,
            tmux: None,
            size,
            pointer: (0.0, 0.0),
            over: false,
            held: None,
            clicks: Default::default(),
            turn: Turn::default(),
            scrolled: 0.0,
            shifted: 0.0,
            gliding: Gliding::default(),
            motion: Motion::Nothing,
            left_at: (None, 0.0),
        })
    }

    /// Goes on with a program that ran before, of which the last title is known.
    pub fn taken_up(&mut self, title: String) {
        let (said, tab, named) = self.pane.with(|t| (t.title().to_string(), t.palette().tab(), t.tab_title().map(String::from)));
        (self.tab, self.tab_title) = (tab, named);
        self.set_title(if said.is_empty() { title } else { said });
    }

    pub fn title(&self) -> &str {
        if self.title.is_empty() { &self.program } else { &self.title }
    }

    /// The short name, for where there is little room.
    pub fn tab_title(&self) -> &str {
        self.tab_title.as_deref().unwrap_or(self.title())
    }

    /// Takes on a name for the tab, or with an empty one none any more. False if it is the same.
    pub fn name_tab(&mut self, name: &str) -> bool {
        let name = Some(name).filter(|n| !n.is_empty());
        let other = self.tab_title.as_deref() != name;
        self.tab_title = name.map(String::from);
        other
    }

    /// Gives it a variable, or takes it away. False if nothing changed, or there are
    /// too many.
    pub fn set_variable(&mut self, name: &str, value: Option<&str>) -> bool {
        match value {
            Some(value) if self.variables.get(name).is_some_and(|v| v == value) => false,
            Some(_) if self.variables.len() >= MOST_VARIABLES && !self.variables.contains_key(name) => false,
            Some(value) => {
                self.variables.insert(name.into(), value.into());
                true
            }
            None => self.variables.remove(name).is_some(),
        }
    }

    /// Says whether it is another than before.
    pub fn set_title(&mut self, title: String) -> bool {
        // Windows gives a program its whole path for a title, and the end of it,
        // which tells programs apart, would be cut off.
        let program = title.rsplit_once('\\').filter(|_| title.get(1..3) == Some(":\\")).and_then(|(_, name)| {
            let (stem, end) = name.split_at_checked(name.len().checked_sub(4)?)?;
            end.eq_ignore_ascii_case(".exe").then_some(stem)
        });
        let title = program.map(String::from).unwrap_or(title);
        let other = self.title != title;
        self.title = title;
        other
    }

    /// Takes on a new place, and tells the program if its grid changed.
    pub fn settle(&mut self, site: Site) -> Result<()> {
        let (size, cells) = (site.grid(), self.site.cells);
        self.site = site;
        if size != self.size || site.cells != cells {
            let wider = size.columns != self.size().0;
            self.size = size;
            self.pane.resize(size, (site.cells.width, site.cells.height))?;
            if wider {
                let mut turn = self.turn;
                self.pane.with(|t| turn.next(t));
                self.turn = turn;
            }
        }
        Ok(())
    }

    /// Tells it of the window it is in. That is the same nearly every time, and then the
    /// program's output does not wait for it.
    pub fn stand_in(&mut self, around: Around) {
        if self.around != around {
            self.pane.set_window(around);
            self.around = around;
        }
    }

    pub fn size(&self) -> (u16, u16) {
        (self.size.columns, self.size.rows)
    }

    /// Where the program in the foreground is, for opening another beside it.
    pub fn place_of_work(&self) -> Option<PathBuf> {
        self.directory.clone().filter(|d| d.is_dir()).or_else(|| self.pane.directory())
    }

    /// The same for showing it, without a look at the disk: that may be a network
    /// that hangs, and what programs print must not decide when it is asked.
    pub fn whereabouts(&self) -> Option<PathBuf> {
        self.directory.clone().or_else(|| self.pane.directory())
    }

    /// The rows on show, as text.
    pub fn lines(&self) -> Vec<String> {
        self.pane.with(|t| {
            let (grid, folds) = (t.grid(), self.pane.folds(t));
            let text = |n| folds.at(n).map_or_else(|| grid.line(n).map_or(String::new(), |r| r.text(0..r.len())), Fold::text);
            folds.runs(self.pane.first_line(t), grid.size().rows as u64).into_iter().flatten().map(text).collect()
        })
    }

    pub fn state(&self) -> Value {
        let (area, (x, y)) = (self.site.area, self.site.origin());
        // A name of a folder need not be text, and JSON has no form for one that is not.
        let directory = self.whereabouts().map(|d| d.to_string_lossy().into_owned());
        self.pane.with(|t| {
            json!({
                "title": self.title(), "tab_title": self.tab_title(), "program": self.program, "contexts": contexts(t), "running": self.pane.running(), "variables": self.variables, "flags": flags::state(&self.flags), "doing": doing::state(t), "tmux": self.tmux.as_ref().map(Tie::state), "directory": directory, "news": self.news, "done": self.done,
                "area": { "x": area.x, "y": area.y, "width": area.width, "height": area.height }, "origin": { "x": x, "y": y },
                "rows": t.grid().size().rows, "columns": t.grid().size().columns, "first_line": self.pane.first_line(t), "text_steps": self.steps, "shift": self.shift(), "lines": t.grid().numbers().end,
                "cursor": { "row": t.cursor().row, "column": t.cursor().column, "visible": t.mode(Mode::CursorVisible) },
                "alternate": t.is_alternate(), "mouse": input::wants_clicks(t), "drops": self.handing.as_ref().map(Handing::state), "drags": self.pane.outgoing.state(), "ended": self.pane.ended, "selection": self.pane.selection.as_ref().map(|s| s.text(t.grid())), "find": self.pane.finding.as_ref().map(|f| f.state()), "caret": self.pane.caret.map(|c| c.state()), "picking": self.pane.picking.as_ref().map(|p| p.state()), "link": self.pane.over.as_ref().map(|o| o.state()),
            })
        })
    }

    /// The cursor's cell, as wide as the letters of its line are.
    pub fn caret(&self) -> quad::Rect {
        let ((x, y), cells) = (self.site.origin(), &self.site.cells);
        self.pane.with(|t| {
            let row = self.pane.folds(t).rows(self.pane.latest(t), t.grid().number(t.cursor().row));
            let width = cells.large(t.grid().row(t.cursor().row).size()).width;
            quad::Rect { x: x + t.cursor().column as i32 * width, y: y + row as i32 * cells.height, width, height: cells.height }
        })
    }

    fn spot(&self) -> Spot {
        self.spot_at(self.pointer)
    }

    /// The cell at a point, or the nearest one, as programs count them: those of a line of
    /// large letters are as wide as all others.
    pub fn spot_at(&self, point: (f64, f64)) -> Spot {
        let ((left, top), cells) = (self.site.origin(), &self.site.cells);
        let within = |at: f64, cell: i32, count: u16| (at.max(0.0) as usize).min(cell as usize * count as usize - 1);
        let (x, y) = (within(point.0 - left as f64, cells.width, self.size.columns), within(point.1 - top as f64, cells.height, self.size.rows));
        let row = y / cells.height as usize;
        Spot { column: self.pane.stored(row, x / cells.width as usize), row, x, y }
    }

    /// The room at the right that no text is in.
    pub fn strip(&self) -> Rect {
        let area = self.site.area;
        let text = self.site.origin().0 + self.size.columns as i32 * self.site.cells.width;
        let from = text.min(area.right() - self.site.beside).max(area.x);
        Rect { x: from, width: (area.right() - from) as u32, ..area }
    }

    /// How many pixels of the first line are out of view.
    pub fn shift(&self) -> i32 {
        ori_render::screen::shift(self.pane.part(), self.site.cells.height)
    }

    /// The letter under the pointer, by the row of the view and its column in the line, and
    /// whether the pointer is in the right half of it.
    fn letter(&self) -> (usize, usize, bool) {
        let (spot, cells) = (self.spot(), &self.site.cells);
        // The program's lines stand still, those in view may have moved.
        let row = (spot.y + self.shift() as usize) / cells.height as usize;
        let (column, right) = self.pane.under(row, spot.x, cells.width as usize);
        (row, column, right)
    }

    /// The cell under the pointer.
    pub fn cell(&self) -> Place {
        let (row, column, _) = self.letter();
        Place { line: self.line(row), column }
    }

    /// Has the cursor of what is being typed go under the pointer, by the arrow keys or as the
    /// shell asked for. False if nothing is typed there.
    pub fn go_to_pointer(&mut self) -> bool {
        let to = self.cell();
        let keys = self.pane.with(|t| {
            Some(match marks::clicked(t, to)? {
                Click::Keys(keys) => keys.iter().flat_map(|&(key, times)| input::key(t, &KeyEvent::new(Key::Named(key), Mods::default())).repeat(times)).collect(),
                Click::Told { row, column } => format!("\x1b[<0;{};{}M", column + 1, row + 1).into_bytes(),
            })
        });
        keys.is_some_and(|keys| {
            self.pane.input(keys);
            true
        })
    }

    /// The line that a row of the view shows.
    fn line(&self, row: usize) -> u64 {
        self.pane.with(|t| self.pane.folds(t).down(self.pane.first_line(t), row as u64))
    }

    /// Whether the pointer is on a row that stands for output put away.
    pub fn is_on_fold(&self) -> bool {
        let line = self.cell().line;
        self.pane.with(|t| self.pane.folds(t).at(line).is_some())
    }

    /// The nearest boundary between cells.
    fn place(&self) -> Place {
        let (row, column, right) = self.letter();
        // A letter that runs from the right begins on its right.
        let past = right != self.pane.runs_leftwards(row, column);
        Place { line: self.line(row), column: column + past as usize }
    }

    /// Whether the pointer belongs to the program. Shift keeps it for the
    /// terminal.
    pub fn gives_pointer(&self, mods: Mods) -> bool {
        !mods.has(Mods::SHIFT) && self.pane.with(input::wants_clicks)
    }

    /// Sends a mouse event to the program if it wants it. Says whether what the mouse does is
    /// the program's.
    fn report(&self, event: Mouse, mods: Mods) -> bool {
        let gives = self.gives_pointer(mods);
        self.send(event, mods, gives);
        gives
    }

    /// The terminal hears of the pointer even when the program does not, as that may ask later.
    fn send(&self, event: Mouse, mods: Mods, reported: bool) {
        let bytes = self.pane.tell(|t| {
            let mut spot = self.spot();
            let folds = self.pane.folds(t);
            if !folds.is_empty() {
                // The program knows its rows as they are without folds.
                let row = folds.down(self.pane.first_line(t), spot.row as u64).saturating_sub(t.grid().number(0)) as usize;
                (spot.y, spot.row) = (spot.y + row * self.site.cells.height as usize - spot.row * self.site.cells.height as usize, row);
            }
            let mut bytes = if reported { input::mouse(t, event, mods, spot) } else { Vec::new() };
            bytes.extend(t.locate(event, spot, !mods.has(Mods::SHIFT)));
            bytes
        });
        if bytes.is_empty() {
            return;
        }
        if may_be_missed(event) {
            let _ = self.pane.offer(bytes);
        } else {
            self.pane.write(bytes);
        }
    }

    /// The pointer went to something else.
    pub fn left(&mut self, mods: Mods) {
        if std::mem::take(&mut self.over) {
            self.report(Mouse::Leave, mods);
        }
    }

    /// This and what follows say whether the pane looks different now.
    pub fn moved(&mut self, to: (f64, f64), mods: Mods) -> bool {
        let before = self.spot();
        self.pointer = to;
        let spot = self.spot();
        if self.held == Some(Button::Left) && self.pane.selection.is_some() {
            self.extend();
            return true;
        }
        let entered = !std::mem::replace(&mut self.over, true);
        if entered || spot != before {
            let reported = self.gives_pointer(mods) && (entered || self.pane.with(|t| input::is_move(t, before, spot)));
            self.send(Mouse::Move(self.held), mods, reported);
        }
        false
    }

    /// Somebody else has the button that was held here.
    pub fn lets_go(&mut self) {
        self.held = None;
    }

    /// Takes the selection to where the pointer is.
    fn extend(&mut self) {
        if let Some(mut selection) = self.pane.selection.take() {
            let place = self.place();
            self.pane.with(|t| selection.extend(place, t.grid()));
            self.pane.selection = Some(selection);
        }
    }

    /// How many lines to go on by while a selection is held beyond the text, more the
    /// further away the pointer is. Those above count down from nothing.
    pub fn beyond(&self) -> i64 {
        if self.held != Some(Button::Left) || self.pane.selection.is_none() {
            return 0;
        }
        let (top, height) = (self.site.origin().1 as f64, self.site.cells.height as f64);
        let bottom = top + height * self.size.rows as f64;
        let lines = |away: f64| 1 + (away / height).min(FASTEST) as i64;
        match self.pointer.1 {
            y if y < top => -lines(top - y),
            y if y >= bottom => lines(y - bottom),
            _ => 0,
        }
    }

    /// Goes on by one step. False if it is at the end, or the pointer is back.
    pub fn pull(&mut self) -> bool {
        let lines = self.beyond();
        let on = lines != 0 && self.pane.scroll(lines);
        if on {
            self.extend();
        }
        on
    }

    /// Goes by what the person set.
    /// Takes on what the settings say about panes, but for its colours and rules.
    pub fn follow(&mut self, settings: &Store) {
        let now = &settings.now;
        (self.notch, self.smooth, self.copies, self.motion) = (now.notch, now.smooth, now.select_copies, now.motion);
        self.pane.signs = Some(now.word_signs.clone());
        self.pane.set_cursor(now.cursor, now.cursor_hollow);
        self.pane.finding.iter_mut().for_each(|f| f.set_case(now.case));
        self.pane.highlights.set(settings.highlights.clone());
    }

    /// Takes on its colours and rules, if they are others. For the terminal that is
    /// as much work as all else about a pane together.
    pub fn restyle(&mut self, settings: &Store, registry: &Registry<Handler>) {
        let profile = self.profile.as_deref();
        let dress = (settings.theme(profile).clone(), settings.rules(registry, profile));
        if self.dress != dress {
            self.pane.restyle(&dress.0, dress.1);
            self.dress = dress;
        }
    }

    /// Takes the selection up to the pointer, or what lies between it and the last click.
    /// False if there was neither.
    fn reach(&mut self) -> bool {
        if self.pane.selection.is_none() {
            let there = |place: &Place| self.pane.with(|t| t.grid().numbers().contains(&place.line));
            let Some(from) = self.clicked.filter(there) else { return false };
            self.pane.selection = Some(self.pane.with(|t| Selection::new(Unit::Cell, from, t.grid())));
        }
        self.extend();
        true
    }

    /// Has the text go on by itself for the picture that is drawn now. Says when the next one
    /// is wanted for it.
    pub fn glide(&mut self, now: Instant) -> Option<Instant> {
        if !self.gliding.moves() {
            return None;
        }
        // A key, a search or the scrollbar has moved it since, and there it stays.
        if self.left_at != self.pane.place() {
            self.gliding.stop();
            return None;
        }
        let lines = self.gliding.step(now);
        if lines != 0.0 && !self.pane.glide(lines) {
            // It is at one of its ends.
            self.gliding.stop();
        }
        self.left_at = self.pane.place();
        self.gliding.due(1.0 / self.site.cells.height as f64)
    }

    /// What a button did in it.
    pub fn clicked(&mut self, button: Button, down: bool, mods: Mods, clipboards: &mut Clipboards) -> Clicked {
        self.held = down.then_some(button);
        self.gliding.stop();
        self.pane.minds_press(button, down, self.pointer, mods);
        if self.report(if down { Mouse::Press(button) } else { Mouse::Release(button) }, mods) {
            return Clicked::Nothing;
        }
        match (button, down) {
            (Button::Left, true) if self.pane.unfold(self.cell().line) => self.held = None,
            // Where a program has the pointer, Shift is what takes it from there, and begins
            // something new.
            (Button::Left, true) if mods == Mods::SHIFT && !self.gives_pointer(Mods::default()) && self.reach() => {}
            (Button::Left, true) => {
                let (now, (row, column, _)) = (Instant::now(), self.letter());
                let (last, at, count) = self.clicks;
                let again = last.is_some_and(|l| now.duration_since(l) < DOUBLE_CLICK) && at == (row, column);
                let count = if again { count % 3 + 1 } else { 1 };
                self.clicks = (Some(now), (row, column), count);
                let unit = match count {
                    _ if mods.has(Mods::ALT) => Unit::Block,
                    1 => Unit::Cell,
                    2 => Unit::Word,
                    _ => Unit::Line,
                };
                // A word is the one under the pointer, not the nearest boundary.
                let place = if unit == Unit::Word { self.cell() } else { self.place() };
                let signs = self.pane.signs.clone();
                self.pane.selection = Some(self.pane.with(|t| Selection::with_signs(unit, place, t.grid(), signs)));
                self.clicked = Some(place);
                // From where the pointer was, keys go on.
                let at = self.cell();
                self.pane.caret = self.pane.caret.map(|_| Caret::new(at));
            }
            (Button::Left, false) => match self.pane.selected() {
                Some(text) if text.is_empty() => self.pane.selection = None,
                Some(text) => boards(&text, self.copies).iter().for_each(|which| clipboards.write(*which, &text)),
                None => {}
            },
            (Button::Middle, true) if self.pane.with(|t| t.mode(Mode::PasteKinds)) => return Clicked::Tells,
            (Button::Middle, true) => return clipboards.read(Which::Primary).map_or(Clicked::Nothing, Clicked::Pastes),
            _ => {}
        }
        Clicked::Changed
    }

    pub fn wheel(&mut self, delta: MouseScrollDelta, phase: TouchPhase, mods: Mods) -> bool {
        self.wheel_at(delta, phase, mods, Instant::now())
    }

    fn wheel_at(&mut self, delta: MouseScrollDelta, phase: TouchPhase, mods: Mods, now: Instant) -> bool {
        // The locator tells nothing of the wheel, so that a program with only that leaves it to us.
        let reports = !mods.has(Mods::SHIFT) && self.pane.with(input::wants_mouse);
        let key = self.pane.with(|t| input::wheel_key(t, true).zip(input::wheel_key(t, false)));
        if let Some(across) = sideways(delta) {
            // Our own text has nothing to the side.
            if reports {
                self.shifted += passed(across, self.site.cells.height as f64, true, self.notch);
                let whole = self.shifted.trunc();
                self.shifted -= whole;
                let button = if whole > 0.0 { Button::WheelLeft } else { Button::WheelRight };
                for _ in 0..whole.abs() as usize {
                    self.report(Mouse::Press(button), mods);
                }
            }
            return false;
        }
        let lines = passed(delta, self.site.cells.height as f64, reports, self.notch);
        if self.smooth && !reports && key.is_none() && fine(delta) {
            self.scrolled = 0.0;
            if self.motion == Motion::Everything && system::FINGERS_STOP {
                match phase {
                    TouchPhase::Started => self.gliding.stop(),
                    TouchPhase::Ended => self.gliding.released(now),
                    _ => {}
                }
                if lines != 0.0 {
                    self.gliding.followed(-lines, now);
                }
            }
            let moved = self.pane.glide(-lines);
            self.left_at = self.pane.place();
            return moved || self.gliding.moves();
        }
        self.scrolled += lines;
        let whole = self.scrolled.trunc();
        self.scrolled -= whole;
        let (count, up) = (whole.abs() as usize, whole > 0.0);
        if count == 0 {
            return false;
        }
        if reports {
            let button = if up { Button::WheelUp } else { Button::WheelDown };
            for _ in 0..count {
                self.report(Mouse::Press(button), mods);
            }
            false
        } else if let Some((above, below)) = key {
            self.pane.write(if up { above } else { below }.repeat(count));
            false
        } else {
            // Where fingers left the text between two lines it stays so.
            if self.motion == Motion::Nothing {
                return self.pane.glide(-whole);
            }
            let place = self.pane.place();
            if self.left_at != place {
                self.gliding.stop();
            }
            self.left_at = place;
            self.gliding.notch(-whole, now);
            true
        }
    }

    pub fn focus(&self, focused: bool) {
        self.pane.write(self.pane.with(|t| input::focus(t, focused)));
    }
}

/// Whether a program that reads nothing goes without it: a move, as the next one says as much.
/// One that missed a release would hold the button for ever.
fn may_be_missed(event: Mouse) -> bool {
    matches!(event, Mouse::Move(_))
}

/// What a program says it runs in, the outermost first.
fn contexts(terminal: &Terminal) -> Vec<Value> {
    let told = |c: &Context| {
        let fields = c.fields.iter().map(|(name, value)| (name.to_string(), json!(value)));
        let kind = c.kind.map(|kind| ("type".to_string(), json!(kind)));
        Value::Object(kind.into_iter().chain(fields).collect())
    };
    terminal.contexts().iter().map(told).collect()
}

/// The directory in what a shell reports: a path, or a `file://` URL. One on
/// another machine is none of ours.
pub fn directory(reported: &str) -> Option<PathBuf> {
    parsed(reported).filter(|p| system::is_local(p))
}

fn parsed(reported: &str) -> Option<PathBuf> {
    let Some(rest) = reported.strip_prefix("file://") else {
        return Some(PathBuf::from(reported)).filter(|p| p.is_absolute());
    };
    let (host, path) = rest.split_at(rest.find('/')?);
    if !(host.is_empty() || host == "localhost" || ori_pty::host().is_none_or(|own| is_same_host(host, &own))) {
        return None;
    }
    let path = String::from_utf8(percent::decoded(path)).ok()?;
    // On Windows the drive follows the slash.
    Some(PathBuf::from(if cfg!(windows) { path.trim_start_matches('/') } else { &path }))
}

/// Some shells give the whole name, and some only its first part.
fn is_same_host(a: &str, b: &str) -> bool {
    let first = |n: &str| n.split('.').next().unwrap_or_default().to_ascii_lowercase();
    a.eq_ignore_ascii_case(b) || first(a) == first(b) && !(a.contains('.') && b.contains('.'))
}

#[cfg(all(test, windows))]
mod windows {
    use super::*;

    #[test]
    fn only_a_directory_on_a_drive_is_believed() {
        assert_eq!(directory(r"C:\a b"), Some(PathBuf::from(r"C:\a b")));
        assert_eq!(directory("file:///C:/a%20b"), Some(PathBuf::from("C:/a b")));
        assert_eq!(directory(r"\\?\C:\a"), Some(PathBuf::from(r"\\?\C:\a")));
        for network in [r"\\host\share", "//host/share", r"\\?\UNC\host\share", r"\\.\pipe\x", "file:///%5C%5Chost%5Cshare", "file:////host/share", r"\??\UNC\host\share"] {
            assert_eq!(directory(network), None, "{network}");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_reads_nothing_misses_moves_and_no_button() {
        let left = Button::Left;
        let missed = [Mouse::Move(None), Mouse::Move(Some(left)), Mouse::Press(left), Mouse::Release(left), Mouse::Press(Button::WheelUp), Mouse::Leave].map(may_be_missed);
        assert_eq!(missed, [true, true, false, false, false, false]);
    }

    #[test]
    fn a_reported_directory_is_read_from_a_path_or_a_url_of_this_machine() {
        let path = |p: &str| Some(PathBuf::from(p));
        assert_eq!(directory("/home/a b"), path("/home/a b"));
        assert_eq!(directory("file:///srv/%C3%BC%20x%2"), path("/srv/ü x%2"));
        assert_eq!(directory("file://localhost/srv"), path("/srv"));
        for foreign in ["file://elsewhere.example/srv", "file://host", "srv", ""] {
            assert_eq!(directory(foreign), None, "{foreign}");
        }
        assert_eq!(directory(&format!("file://{}/srv", ori_pty::host().unwrap())), path("/srv"));
        assert!(is_same_host("Mac.local", "mac") && is_same_host("mac", "mac.home") && !is_same_host("mac.work", "mac.home"));
    }
}

#[cfg(test)]
mod wheel {
    use super::*;

    #[test]
    fn fingers_pass_as_many_lines_as_a_wheel() {
        let (notch, three_lines) = (MouseScrollDelta::LineDelta(0.0, 1.0), MouseScrollDelta::PixelDelta((0.0, 60.0).into()));
        for notches in [false, true] {
            assert_eq!(passed(notch, 20.0, notches, 3.0), passed(three_lines, 20.0, notches, 3.0));
        }
        assert_eq!((passed(notch, 20.0, false, 5.0), passed(notch, 20.0, true, 5.0)), (5.0, 1.0));
    }

    #[test]
    fn only_what_goes_mostly_to_the_side_goes_there() {
        let to = |x, y| sideways(MouseScrollDelta::PixelDelta((x, y).into()));
        assert_eq!([to(3.0, 40.0), to(5.0, 5.0)], [None, None]);
        assert_eq!(to(-9.0, 2.0), Some(MouseScrollDelta::PixelDelta((0.0, -9.0).into())));
        assert_eq!(sideways(MouseScrollDelta::LineDelta(1.0, 0.0)), Some(MouseScrollDelta::LineDelta(0.0, 1.0)));
    }
}

#[cfg(test)]
mod within {
    use super::*;
    use ori_vt::grid::Size;

    #[test]
    fn a_pane_tells_what_its_program_runs_in() {
        let mut t = Terminal::new(Size { rows: 2, columns: 10 }, 0);
        t.advance(b"\x1b]3008;start=a;type=container;container=web\x07\x1b]3008;start=b;user=me\x07");
        assert_eq!(json!(contexts(&t)), json!([{ "type": "container", "container": "web" }, { "user": "me" }]));
    }
}

#[cfg(test)]
pub mod mouse {
    use super::*;
    use ori_pty::{Hear, Host, Size, Source, Spec, Writer};
    use std::io::{Result as Written, Write};
    use std::sync::mpsc::{Receiver, Sender, channel};

    /// A program that is not there, and what it would read.
    struct Nobody(Sender<Vec<u8>>);

    struct Reads(Sender<Vec<u8>>);

    struct Line(Writer);

    impl Write for Reads {
        fn write(&mut self, bytes: &[u8]) -> Written<usize> {
            let _ = self.0.send(bytes.to_vec());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> Written<()> {
            Ok(())
        }
    }

    impl Source for Line {
        fn writer(&self) -> Writer {
            self.0.clone()
        }
        fn resize(&self, _: Size) -> Result<()> {
            Ok(())
        }
        fn running(&self) -> Option<String> {
            None
        }
        fn directory(&self) -> Option<PathBuf> {
            None
        }
    }

    impl Host for Nobody {
        fn start(&self, _: &Spec, _: Size, _: Hear) -> Result<Box<dyn Source>> {
            Ok(Box::new(Line(Writer::to(Reads(self.0.clone()))?)))
        }
    }

    /// Ten by five cells of 10 by 20 pixels, at the corner of the window.
    pub fn console(setup: &str) -> (Console, Receiver<Vec<u8>>) {
        let (sender, read) = channel();
        let cells = Cells { size: 16.0, width: 10, height: 20, baseline: 15, light: 1, underline: 17, strike: 10 };
        let site = Site { area: Rect { x: 0, y: 0, width: 100, height: 100 }, padding: 0, beside: 0, cells, given: None };
        let console = Console::spawn(&Nobody(sender), &Begin::from(&Spec::default()), site, Rules { scrollback: 100, ..Rules::default() }, &Arc::new(Theme::built_in()), |_| ()).unwrap();
        console.pane.tell(|t| t.advance(setup.as_bytes()));
        (console, read)
    }

    /// What the program was sent, up to now.
    pub fn sent(console: &Console, read: &Receiver<Vec<u8>>) -> String {
        console.pane.write("END");
        let mut all = String::new();
        while !all.ends_with("END") {
            all += &String::from_utf8(read.recv().unwrap()).unwrap();
        }
        all.replace("END", "").replace('\x1b', "^")
    }

    #[test]
    #[cfg(unix)]
    fn a_folder_whose_name_is_no_text_is_told_all_the_same() {
        let (mut console, _read) = console("");
        // As the system says where a shell is that went there.
        console.directory = Some(std::os::unix::ffi::OsStringExt::from_vec(b"/srv/\xff".to_vec())).map(|n: std::ffi::OsString| n.into());
        assert_eq!(console.state()["directory"], "/srv/\u{fffd}");
    }

    #[test]
    fn a_selection_is_copied_if_that_is_wanted_and_never_blanks_alone() {
        assert_eq!([boards("a", true).len(), boards("a", false).len(), boards(" \n ", true).len()], [2, 1, 1]);
    }

    #[test]
    fn shift_and_a_click_take_the_selection_up_to_there() {
        let click = |console: &mut Console, column: usize, row: usize, mods| {
            console.moved((column as f64 * 10.0 + 1.0, row as f64 * 20.0 + 1.0), Mods::default());
            // Letting go would write to the clipboard of whoever runs this.
            console.clicked(Button::Left, true, mods, &mut Clipboards::default());
            console.held = None;
            console.pane.selected()
        };
        let (mut console, _read) = console("one two\r\nthree");
        let shift = Mods::SHIFT;
        // Without a click before, it is a click like any other.
        assert_eq!(click(&mut console, 1, 0, shift).as_deref(), Some(""));
        assert_eq!(click(&mut console, 5, 0, shift).as_deref(), Some("ne t"));
        assert_eq!(click(&mut console, 0, 0, shift).as_deref(), Some("o"));
        // Words stay whole, on both sides of where it began.
        click(&mut console, 5, 0, Mods::default());
        assert_eq!(click(&mut console, 5, 0, Mods::default()).as_deref(), Some("two"));
        assert_eq!(click(&mut console, 2, 1, shift).as_deref(), Some("two\nthree"));
        assert_eq!(click(&mut console, 1, 0, shift).as_deref(), Some("one two"));
        // From a program that has the pointer, Shift begins something new.
        console.pane.tell(|t| t.advance(b"\x1b[?1000h"));
        assert_eq!(click(&mut console, 6, 0, shift).as_deref(), Some(""));
    }

    /// The view as it is drawn, which is what the pointer goes by.
    fn draw(console: &mut Console) {
        console.pane.copy(crate::pane::Look { focused: true, preedit: "", blink: true, contrast: 1.0 }, Instant::now());
    }

    #[test]
    fn a_click_finds_the_large_letter_that_is_there() {
        for size in ["#3", "#4", "#6"] {
            let (mut console, read) = console(&format!("ab cdefghi\x1b{size}\r\nab cdefghi\x1b[?1000;1006h"));
            draw(&mut console);
            let mut at = |x: f64, y: f64| {
                console.pointer = (x, y);
                (console.cell().column, console.place().column)
            };
            // Each is twenty pixels wide, and the nearest boundary goes by its middle.
            assert_eq!([at(1.0, 1.0), at(19.0, 1.0), at(20.0, 1.0), at(61.0, 1.0), at(99.0, 1.0)], [(0, 0), (0, 1), (1, 1), (3, 3), (4, 5)], "{size}");
            assert_eq!([at(1.0, 21.0), at(19.0, 21.0), at(61.0, 21.0)], [(0, 0), (1, 2), (6, 6)], "an ordinary line is as ever");
            for (count, text) in [(1, ""), (2, "cd"), (3, "ab cd")] {
                console.pointer = (65.0, 5.0);
                console.clicked(Button::Left, true, Mods::SHIFT, &mut Clipboards::default());
                console.held = None;
                assert_eq!(console.pane.selected().as_deref(), Some(text), "{size}, {count} clicks");
            }
            // The program counts in ordinary cells.
            console.clicked(Button::Left, true, Mods::default(), &mut Clipboards::default());
            assert_eq!(sent(&console, &read), "^[<0;7;1M");
        }
    }

    #[test]
    fn the_cursor_stands_on_its_large_letter() {
        let of = |setup: &str| console(setup).0.caret();
        assert_eq!(of("abc"), quad::Rect { x: 30, y: 0, width: 10, height: 20 });
        for size in ["#3", "#4", "#6"] {
            assert_eq!(of(&format!("\r\nabc\x1b{size}")), quad::Rect { x: 60, y: 20, width: 20, height: 20 }, "{size}");
        }
    }

    #[test]
    fn a_selection_that_is_pulled_over_large_letters_takes_those_it_crossed() {
        let (mut console, _read) = console("abcde\x1b#6\r\nabcdefghij");
        draw(&mut console);
        let mut pull = |from: (f64, f64), to: (f64, f64), mods| {
            console.clicks = Default::default();
            console.moved(from, mods);
            console.clicked(Button::Left, true, mods, &mut Clipboards::default());
            console.moved(to, mods);
            console.held = None;
            console.pane.selected().unwrap()
        };
        let (plain, block) = (Mods::default(), Mods::ALT);
        assert_eq!(pull((21.0, 5.0), (79.0, 5.0), plain), "bcd");
        assert_eq!(pull((41.0, 5.0), (31.0, 25.0), plain), "cde\nabc");
        // A rectangle is one on the screen, whatever the letters in it are.
        assert_eq!(pull((21.0, 5.0), (61.0, 25.0), block), "bc\ncdef");
        assert_eq!(pull((61.0, 25.0), (21.0, 5.0), block), "bc\ncdef");
    }

    #[test]
    fn a_program_hears_of_each_new_cell_and_of_no_more() {
        let (mut console, read) = console("\x1b[?1003;1006h");
        for to in [(3.0, 3.0), (7.0, 9.0), (12.0, 9.0), (12.0, 21.0), (13.0, 22.0)] {
            console.moved(to, Mods::default());
        }
        assert_eq!(sent(&console, &read), "^[<35;1;1M^[<35;2;1M^[<35;2;2M");
    }

    #[test]
    fn a_pointer_that_leaves_is_told_once_and_told_when_it_is_back() {
        let (mut console, read) = console("\x1b[?1003;1016h");
        console.moved((12.0, 21.0), Mods::default());
        console.left(Mods::default());
        console.left(Mods::default());
        console.moved((12.0, 21.0), Mods::default());
        assert_eq!(sent(&console, &read), "^[<35;13;22M^[<288;13;22M^[<35;13;22M");
    }

    #[test]
    fn the_locator_knows_the_pointer_and_leaves_the_wheel_and_shift_to_the_person() {
        let (mut console, read) = console("");
        console.moved((12.0, 21.0), Mods::default());
        console.pane.tell(|t| t.advance(b"\x1b[1'z\x1b[1;3'{\x1b['|"));
        let told = console.pane.tell(|t| t.take_replies());
        assert_eq!(told, b"\x1b[1;0;2;2;1&w");
        let mut clipboards = Clipboards::default();
        console.clicked(Button::Right, true, Mods::default(), &mut clipboards);
        console.clicked(Button::Right, false, Mods::default(), &mut clipboards);
        console.clicked(Button::Right, true, Mods::SHIFT, &mut clipboards);
        console.wheel(MouseScrollDelta::LineDelta(0.0, 1.0), TouchPhase::Moved, Mods::default());
        assert_eq!(sent(&console, &read), "^[6;1;2;2;1&w^[7;0;2;2;1&w");
    }

    /// Has it glide to its end, and says at which line that is.
    fn rests(console: &mut Console) -> (Option<u64>, f64) {
        let mut now = Instant::now();
        while let Some(due) = console.glide(now) {
            assert!(due > now, "it would be drawn without end");
            now = due;
        }
        console.pane.place()
    }

    #[test]
    fn a_notch_glides_to_whole_lines_if_that_is_set_and_ends_where_something_else_moves_it() {
        let notch = |console: &mut Console, way| console.wheel(MouseScrollDelta::LineDelta(0.0, way), TouchPhase::Moved, Mods::default());
        let (mut console, _read) = console(&"line\r\n".repeat(50));
        assert!(notch(&mut console, 1.0));
        let at_once = console.pane.place();
        assert_eq!((console.glide(Instant::now()), at_once.1), (None, 0.0));
        console.pane.scroll(1000);
        console.motion = Motion::Wheel;
        assert!(notch(&mut console, 1.0));
        assert_eq!(console.pane.place(), (None, 0.0), "nothing moves before a picture is drawn");
        assert_eq!(rests(&mut console), at_once);
        notch(&mut console, -1.0);
        assert_eq!(rests(&mut console), (None, 0.0));
        // Further down there is nothing, and no picture is wanted for it.
        notch(&mut console, -1.0);
        assert_eq!(console.glide(Instant::now() + Duration::from_millis(10)), None);
        notch(&mut console, 1.0);
        console.glide(Instant::now() + Duration::from_millis(10));
        console.pane.scroll(-20);
        let there = console.pane.place();
        assert_eq!((rests(&mut console), console.gliding.moves()), (there, false));
    }

    #[test]
    fn fingers_throw_the_text_only_if_that_is_set() {
        for (motion, goes_on) in [(Motion::Nothing, false), (Motion::Wheel, false), (Motion::Everything, system::FINGERS_STOP)] {
            let (mut console, _read) = console(&"line\r\n".repeat(90));
            console.motion = motion;
            let start = Instant::now();
            let mut fingers = |by: f64, phase, after| console.wheel_at(MouseScrollDelta::PixelDelta((0.0, by).into()), phase, Mods::default(), start + Duration::from_millis(after));
            fingers(0.0, TouchPhase::Started, 0);
            for n in 1..=5 {
                fingers(10.0, TouchPhase::Moved, 8 * n);
            }
            fingers(0.0, TouchPhase::Ended, 41);
            assert_eq!(console.gliding.moves(), goes_on, "{motion:?}");
            console.clicked(Button::Left, true, Mods::default(), &mut Clipboards::default());
            assert!(!console.gliding.moves(), "a click ends it");
        }
    }

    #[test]
    fn the_wheel_presses_cursor_keys_where_nothing_scrolls() {
        let (mut console, read) = console("\x1b[?1049;1h");
        console.wheel(MouseScrollDelta::LineDelta(0.0, 1.0), TouchPhase::Moved, Mods::default());
        console.wheel(MouseScrollDelta::LineDelta(0.0, -1.0), TouchPhase::Moved, Mods::default());
        assert_eq!(sent(&console, &read), format!("{}{}", "^OA".repeat(3), "^OB".repeat(3)));
    }
}
