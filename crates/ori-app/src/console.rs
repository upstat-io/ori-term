//! A pane as the person handles it: a program at a place in a window, with the
//! pointer, the wheel and the text selection. Points are pixels of the window.

use crate::doing;
use crate::find::Match;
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
use crate::titles::{self, There, Way};
use crate::tmux::Tie;
use anyhow::Result;
use ori_core::Registry;
use ori_mux::{ContentId, Rect};
use ori_pty::Question;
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
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use winit::event::{MouseScrollDelta, TouchPhase};

/// Two clicks within this time and on one spot are a double click.
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);

pub type Consoles = HashMap<ContentId, Console>;

impl titles::Panes for Consoles {
    fn known(&self, content: ContentId) -> Option<titles::Pane<'_>> {
        self.get(&content).map(Console::known)
    }

    fn said(&self, content: ContentId, is_whole: bool) -> Option<&str> {
        self.get(&content).map(|c| if is_whole { c.title() } else { c.tab_title() })
    }
}

/// Where a pane is in its window and how large its cells are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Site {
    pub area: Rect,
    /// Room between the edge of the area and the cells.
    pub padding: i32,
    /// The same at the right, where the scrollbar is.
    pub beside: i32,
    /// Whether what no whole cell has room in is shared out to both sides.
    pub centered: bool,
    pub cells: Cells,
    /// The columns and rows that somebody else gave it, whatever room there is.
    pub given: Option<(u16, u16)>,
    /// The columns and rows out of view at the left and above, where not all have room.
    pub past: (u16, u16),
}

/// What the part in view went along with last.
#[derive(Debug, Default, Clone, Copy)]
struct Followed {
    /// The line and column of the cursor.
    at: Option<(u64, usize)>,
    found: Option<Match>,
    /// The first line of the view then.
    first: u64,
}

/// The first cell in view of so many, moved no further than it takes to have those in it.
fn nearest(first: u16, from: usize, to: usize, count: u16) -> u16 {
    let least = (to + 1).saturating_sub(count as usize);
    (first as usize).max(least).min(from) as u16
}

impl Site {
    /// The columns and rows that there is room for, at least one each way.
    fn room(&self) -> (u16, u16) {
        let room = |length: u32, cell: i32| (length as i32 / cell).clamp(1, 4096) as u16;
        let (width, height) = (self.area.width.saturating_sub((self.padding + self.beside) as u32), self.area.height.saturating_sub(2 * self.padding as u32));
        (room(width, self.cells.width), room(height, self.cells.height))
    }

    /// The grid that fits or was given, at least one cell each way.
    fn grid(&self) -> ori_pty::Size {
        let (columns, rows) = self.given.map_or_else(|| self.room(), |(columns, rows)| (columns.max(1), rows.max(1)));
        ori_pty::Size { rows, columns, width: columns.saturating_mul(self.cells.width as u16), height: rows.saturating_mul(self.cells.height as u16) }
    }

    /// Where the first cell is, which may be out of view.
    pub fn origin(&self) -> (i32, i32) {
        let (x, y) = self.corner();
        (x - self.past.0 as i32 * self.cells.width, y - self.past.1 as i32 * self.cells.height)
    }

    /// Where the first cell in view is.
    pub fn corner(&self) -> (i32, i32) {
        if !self.centered {
            return (self.area.x + self.padding, self.area.y + self.padding);
        }
        // By what there is room for, so that a grid of any other size begins at the same place.
        let (columns, rows) = self.room();
        let from = |length: u32, count: u16, cell: i32, after: i32| {
            let free = length as i32 - count as i32 * cell;
            (free / 2).min(free - after).max(self.padding)
        };
        (self.area.x + from(self.area.width, columns, self.cells.width, self.beside), self.area.y + from(self.area.height, rows, self.cells.height, self.padding))
    }
}

/// What somebody who asks for the state of the app is told.
pub struct Tells {
    /// The values of all settings, on an open settings screen.
    pub all: bool,
    /// What is on the screens. Without it a selection is told to be there and no more, as all of the
    /// scrollback can be selected and would be copied for nobody.
    pub texts: bool,
    /// What runs in all panes, for which the app stands still.
    pub runs: Question,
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
    /// The machine that the app itself runs it on, unless this one.
    host: Option<String>,
    /// What is in front of it and where that leads, looked for only while a title needs it.
    pub way: Way,
    /// Where the program in front was at the last look, for a shell that does not say it.
    pub found: Option<PathBuf>,
    /// The title of its tab is made of what looks find, so it is looked at when it prints.
    pub titled: bool,
    /// What it was asked to run instead of the shell.
    pub command: Vec<String>,
    /// The variables it began with, unless those of the app. Only for its program to run once more
    /// here: they may hold secrets, so they are told to nobody and written nowhere.
    pub inherited: Option<Arc<ori_pty::Inherited>>,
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
    /// The size that it would have by itself, which is another while others lead it.
    room: ori_pty::Size,
    followed: Followed,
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

static MADE: AtomicU64 = AtomicU64::new(0);

impl Console {
    /// How many there ever were.
    pub fn made() -> u64 {
        MADE.load(Ordering::Relaxed)
    }

    pub fn spawn(host: &dyn ori_pty::Host, begin: &Begin, site: Site, rules: Rules, theme: &Arc<Theme>, wake: impl Wake) -> Result<Self> {
        Ok(Self::with(Pane::spawn(host, begin, site.grid(), rules, theme, wake)?, begin.spec, site, rules, theme))
    }

    /// The same for the program of a pane that is here already, which goes on there too.
    pub fn join(host: &dyn ori_pty::Host, begin: &Begin, site: Site, rules: Rules, theme: &Arc<Theme>, wake: impl Wake) -> Result<Self> {
        Ok(Self::with(Pane::join(host, begin, site.grid(), rules, theme, wake)?, begin.spec, site, rules, theme))
    }

    fn with(pane: Pane, spec: &ori_pty::Spec, site: Site, rules: Rules, theme: &Arc<Theme>) -> Self {
        let program = spec.command.first().map_or_else(ori_pty::shell, Into::into);
        let program = Path::new(&program).file_stem().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let room = site.grid();
        let site = Site { given: site.given.or(pane.common()), ..site };
        MADE.fetch_add(1, Ordering::Relaxed);
        Self {
            pane,
            profile: None,
            dress: (theme.clone(), rules),
            notch: 3.0,
            copies: false,
            clicked: None,
            smooth: true,
            program,
            host: spec.host.clone(),
            way: Way::default(),
            found: None,
            titled: false,
            command: spec.command.clone(),
            inherited: spec.inherited.clone(),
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
            size: site.grid(),
            room,
            followed: Followed::default(),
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
        }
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

    /// What there is to say of it in a title that a format makes.
    pub fn known(&self) -> titles::Pane<'_> {
        // Nobody here knows which shell another machine starts.
        let shell = if self.is_hosted() && self.command.is_empty() { "" } else { &self.program };
        let directory = self.directory.as_deref().or(self.found.as_deref()).map(Path::to_string_lossy);
        titles::Pane { host: self.host.as_deref(), shell, front: self.way.front(), there: self.way.there(), directory, title: &self.title, profile: self.profile.as_deref(), is_told: false }
    }

    /// Whether the app itself runs it on another machine.
    pub fn is_hosted(&self) -> bool {
        self.host.is_some()
    }

    /// Takes in where the shell says it is. Says whether that is another folder, and whether it is
    /// another one on another machine.
    pub fn move_to(&mut self, reported: &str, to: Option<PathBuf>) -> (bool, bool) {
        let before = self.way.there().cloned();
        self.way.reported(There::read(reported, is_here), Instant::now());
        let moves = self.directory != to;
        self.directory = to;
        (moves, self.way.there() != before.as_ref())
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
        let (room, cells) = (site.grid(), self.site.cells);
        self.site = Site { given: site.given.or(self.pane.common()), past: self.site.past, ..site };
        let size = self.site.grid();
        // What was told is no wish, or two windows would answer each other for ever.
        if room != self.room || size != self.size || site.cells != cells {
            let wider = size.columns != self.size().0;
            (self.size, self.room, self.followed) = (size, room, Followed { first: self.followed.first, ..Followed::default() });
            let most = self.most_past();
            self.site.past = (self.site.past.0.min(most.0), self.site.past.1.min(most.1));
            self.pane.resize(room, (site.cells.width, site.cells.height))?;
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

    /// Whether others gave it a size, or gave it back, since it was put in its place.
    pub fn is_misplaced(&self) -> bool {
        self.tmux.is_none() && self.site.given != self.pane.common()
    }

    /// How many columns and rows there is room for.
    pub fn room(&self) -> (u16, u16) {
        (self.room.columns, self.room.rows)
    }

    /// How many columns and rows of it are in view.
    fn in_view(&self) -> (u16, u16) {
        let most = self.most_past();
        (self.size.columns - most.0, self.size.rows - most.1)
    }

    /// How many columns and rows can be out of view, which is so only where others lead its size.
    fn most_past(&self) -> (u16, u16) {
        let of = |size: u16, room: u16| if self.pane.common().is_some() { size.saturating_sub(room) } else { 0 };
        (of(self.size.columns, self.room.columns), of(self.size.rows, self.room.rows))
    }

    /// The part of its area that text is drawn in: nothing that is cut off stands in the padding.
    pub fn part_of(&self, area: quad::Rect) -> quad::Rect {
        let (most, (x, y), cells) = (self.most_past(), self.site.corner(), &self.site.cells);
        let (columns, rows) = self.in_view();
        let (x, width) = if most.0 > 0 { (x, columns as i32 * cells.width) } else { (area.x, area.width) };
        let (y, height) = if most.1 > 0 { (y, rows as i32 * cells.height) } else { (area.y, area.height) };
        quad::Rect { x, y, width, height }.within(area)
    }

    /// Has the part in view go along with the cursor, or with what a search finds, if not all of
    /// it has room. Says whether that is another part now.
    pub fn go_along(&mut self) -> bool {
        let most = self.most_past();
        // What is being selected stays under the pointer.
        if most == (0, 0) || self.held.is_some() {
            return false;
        }
        let ((columns, rows), cells, before, was) = (self.in_view(), self.site.cells, self.site.past, self.followed);
        let finding = self.pane.finding.as_ref();
        let found = finding.and_then(|f| f.here().copied());
        let (past, followed) = self.pane.with(|t| {
            let (grid, folds, first) = (t.grid(), self.pane.folds(t), self.pane.first_line(t));
            let back = first < self.pane.latest(t);
            let cursor = (!back && t.mode(Mode::CursorVisible)).then(|| (grid.number(t.cursor().row), t.cursor().column));
            let at = self.pane.caret.map(|c| (c.at.line, c.at.column)).or(cursor);
            // Output must not carry off what was found while a person searches.
            let stays = found.is_some() && finding.is_some_and(|f| f.typing);
            // Each counts once: a cursor that rests lets a person look at another part.
            let new = found.filter(|f| was.found != Some(*f)).map(|f| (f.start.line, f.columns(f.start.line, self.size.columns as usize)));
            let new = new.or(at.filter(|_| at != was.at && !stays).map(|(line, column)| (line, column..column + 1)));
            let ((mut across, mut down), mut least) = (before, 0);
            if let Some((line, on)) = &new {
                let width = grid.line(*line).map_or(cells.width, |row| cells.large(row.size()).width) as usize;
                let (from, to) = (on.start * width / cells.width as usize, (on.end.max(on.start + 1) * width - 1) / cells.width as usize);
                // Lines begin at the left, and there the prompt is.
                across = if to < columns as usize { 0 } else { nearest(across, from, to, columns) };
                let row = folds.rows(first, *line).clamp(0, self.size.rows as i64 - 1) as usize;
                (down, least) = (nearest(down, row, row, rows), nearest(0, row, row, rows));
            }
            if back && (new.is_some() || first != was.first) {
                // Whoever scrolls up has to see the first lines of all too.
                let above = folds.rows(grid.numbers().start, first).clamp(0, u16::MAX as i64) as u16;
                down = down.min(above.max(least));
            }
            // Back at the end the cursor counts again. One that is hidden says nothing.
            let at = if back && self.pane.caret.is_none() { None } else if stays && new.is_none() { was.at } else { at.or(was.at) };
            ((across.min(most.0), down.min(most.1)), Followed { at, found, first })
        });
        (self.site.past, self.followed) = (past, followed);
        past != before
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

    /// What runs is said to be unknown if the system has not told it in time.
    pub fn state(&self, tells: &Tells) -> Value {
        let (area, (x, y)) = (self.site.area, self.site.origin());
        // A name of a folder need not be text, and JSON has no form for one that is not.
        let directory = self.whereabouts().map(|d| d.to_string_lossy().into_owned());
        // Asked before the terminal is held, or what the program prints would wait for the answer.
        let running = self.pane.running_within(&tells.runs);
        let mut state = self.pane.with(|t| {
            let selection = self.pane.selection.as_ref().map(|s| if tells.texts { s.text(t.grid()) } else { String::new() });
            json!({
                "title": self.title(), "tab_title": self.tab_title(), "program": self.program, "contexts": contexts(t), "running": running, "variables": self.variables, "flags": flags::state(&self.flags), "doing": doing::state(t), "tmux": self.tmux.as_ref().map(Tie::state), "directory": directory, "watches": self.pane.watches(), "news": self.news, "done": self.done,
                "area": { "x": area.x, "y": area.y, "width": area.width, "height": area.height }, "origin": { "x": x, "y": y },
                "rows": t.grid().size().rows, "columns": t.grid().size().columns, "first_line": self.pane.first_line(t), "text_steps": self.steps, "shift": self.shift(), "lines": t.grid().numbers().end,
                "cursor": { "row": t.cursor().row, "column": t.cursor().column, "visible": t.mode(Mode::CursorVisible) },
                "alternate": t.is_alternate(), "mouse": input::wants_clicks(t), "drops": self.handing.as_ref().map(Handing::state), "drags": self.pane.outgoing.state(), "ended": self.pane.ended, "selected": self.pane.selection.is_some(), "selection": selection, "find": self.pane.finding.as_ref().map(|f| f.state()), "caret": self.pane.caret.map(|c| c.state()), "picking": self.pane.picking.as_ref().map(|p| p.state()), "link": self.pane.over.as_ref().map(|o| o.state()),
            })
        });
        // Nothing there and no answer look the same otherwise.
        if running.is_none() {
            state["unknown"] = json!(["running"]);
        }
        state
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
        let (past, (columns, rows)) = (self.site.past, self.in_view());
        // The nearest is one of those in view.
        let within = |at: f64, cell: i32, past: u16, count: u16| {
            let cell = cell as usize;
            (at.max(0.0) as usize).clamp(cell * past as usize, cell * (past as usize + count as usize) - 1)
        };
        let (x, y) = (within(point.0 - left as f64, cells.width, past.0, columns), within(point.1 - top as f64, cells.height, past.1, rows));
        let row = y / cells.height as usize;
        Spot { column: self.pane.stored(row, x / cells.width as usize), row, x, y }
    }

    /// The room at the right that no text is in.
    pub fn strip(&self) -> Rect {
        let area = self.site.area;
        let text = self.site.corner().0 + self.in_view().0 as i32 * self.site.cells.width;
        let from = text.min(area.right() - self.site.beside).max(area.x);
        Rect { x: from, width: (area.right() - from) as u32, ..area }
    }

    /// The lines at the right of the text and below it, where others have given it a size
    /// that leaves room there.
    pub fn edges(&self, area: Rect) -> Option<[Rect; 2]> {
        self.pane.common()?;
        let (x, y) = self.site.origin();
        let right = x + self.size.columns as i32 * self.site.cells.width;
        let below = y + self.size.rows as i32 * self.site.cells.height;
        let (wide, high) = (self.size.columns < self.room.columns && right < area.right(), self.size.rows < self.room.rows && below < area.bottom());
        let (end, bottom) = (if wide { right + 1 } else { area.right() }, if high { below + 1 } else { area.bottom() });
        let beside = Rect { x: right, y: area.y, width: u32::from(wide), height: (bottom - area.y) as u32 };
        let under = Rect { x: area.x, y: below, width: (end - area.x) as u32, height: u32::from(high) };
        Some([beside, under])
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

    /// Whether the pointer belongs to the program.
    pub fn gives_pointer(&self, mods: Mods) -> bool {
        !self.is_kept(mods) && self.pane.with(input::wants_clicks)
    }

    /// Whether a held Shift keeps the mouse for the terminal, as it does unless the program
    /// asked for Shift too.
    pub fn is_kept(&self, mods: Mods) -> bool {
        mods.has(Mods::SHIFT) && !self.pane.with(|t| t.wants_shift())
    }

    /// Whether typing hides the pointer. What the program said of it counts before what is usual.
    pub fn hides_pointer(&self, usual: bool) -> bool {
        self.pane.with(|t| t.hides_pointer().map_or(usual, |when| when > 1 || when == 1 && !input::wants_mouse(t)))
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
        let kept = self.is_kept(mods);
        let bytes = self.pane.tell(|t| {
            let mut spot = self.spot();
            let folds = self.pane.folds(t);
            if !folds.is_empty() {
                // The program knows its rows as they are without folds.
                let row = folds.down(self.pane.first_line(t), spot.row as u64).saturating_sub(t.grid().number(0)) as usize;
                (spot.y, spot.row) = (spot.y + row * self.site.cells.height as usize - spot.row * self.site.cells.height as usize, row);
            }
            let mut bytes = if reported { input::mouse(t, event, mods, spot) } else { Vec::new() };
            bytes.extend(t.locate(event, spot, !kept));
            bytes
        });
        if bytes.is_empty() {
            return;
        }
        if may_be_missed(event) && self.pane.common().is_some() {
            self.pane.mention(bytes);
        } else if may_be_missed(event) {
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

    /// How many cells a selection that is held beyond the text goes on by, more the further away
    /// the pointer is.
    pub fn beyond(&self) -> i64 {
        let (across, down) = self.steps();
        across.abs() + down.abs()
    }

    /// The same as columns and lines. Those at the left and above count down from nothing.
    fn steps(&self) -> (i64, i64) {
        if self.held != Some(Button::Left) || self.pane.selection.is_none() {
            return (0, 0);
        }
        let ((left, top), cells, (columns, rows)) = (self.site.corner(), &self.site.cells, self.in_view());
        let steps = |at: f64, from: i32, cell: i32, count: u16| {
            let (from, cell) = (from as f64, cell as f64);
            let to = from + cell * count as f64;
            let steps = |away: f64| 1 + (away / cell).min(FASTEST) as i64;
            match at {
                at if at < from => -steps(from - at),
                at if at >= to => steps(at - to),
                _ => 0,
            }
        };
        let (past, most) = (self.site.past.0 as i64, self.most_past().0 as i64);
        // Columns only come into view, and lines come from the scrollback too.
        let across = steps(self.pointer.0, left, cells.width, columns).clamp(-past, most - past);
        (across, steps(self.pointer.1, top, cells.height, rows))
    }

    /// Goes on by one step. False if it is at the end, or the pointer is back.
    pub fn pull(&mut self) -> bool {
        let ((across, lines), most, past) = (self.steps(), self.most_past(), self.site.past);
        let down = (past.1 as i64 + lines).clamp(0, most.1 as i64);
        self.site.past = ((past.0 as i64 + across) as u16, down as u16);
        let rest = lines - (down - past.1 as i64);
        let on = (rest != 0 && self.pane.scroll(rest)) | (self.site.past != past);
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
        let reports = !self.is_kept(mods) && self.pane.with(input::wants_mouse);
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
        self.pane.mention(self.pane.with(|t| input::focus(t, focused)).to_vec());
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
    if !(host.is_empty() || host == "localhost" || is_here(host)) {
        return None;
    }
    let path = String::from_utf8(percent::decoded(path)).ok()?;
    // On Windows the drive follows the slash.
    Some(PathBuf::from(if cfg!(windows) { path.trim_start_matches('/') } else { &path }))
}

/// Whether a name is that of this machine, or could be.
fn is_here(host: &str) -> bool {
    ori_pty::host().is_none_or(|own| is_same_host(host, &own))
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

    /// With the folder that it was started in.
    struct Line(Writer, Option<PathBuf>);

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
            self.1.clone()
        }
    }

    impl Host for Nobody {
        fn start(&self, spec: &Spec, _: Size, _: Hear) -> Result<Box<dyn Source>> {
            Ok(Box::new(Line(Writer::to(Reads(self.0.clone()))?, spec.directory.clone())))
        }
        /// Of a program that others show as large as it says, in columns and rows.
        fn join(&self, both: u64, _: Size, _: bool, hear: ori_pty::HearOn) -> Result<Box<dyn Source>> {
            let writer = Writer::to(Reads(self.0.clone()))?;
            let size = Size { columns: (both / 100) as u16, rows: (both % 100) as u16, width: 0, height: 0 };
            hear(ori_pty::State { bytes: b"\x1b[?1000h\x1b[?1006h", size, blank: false, redraws: false }, writer.clone());
            Ok(Box::new(Line(writer, None)))
        }
    }

    /// Ten by five cells of 10 by 20 pixels, at the corner of the window.
    pub fn console(setup: &str) -> (Console, Receiver<Vec<u8>>) {
        console_of(&Spec::default(), setup)
    }

    pub fn console_of(spec: &Spec, setup: &str) -> (Console, Receiver<Vec<u8>>) {
        let (sender, read) = channel();
        let cells = Cells { size: 16.0, width: 10, height: 20, baseline: 15, light: 1, underline: 17, under: 1, strike: 10 };
        let site = Site { area: Rect { x: 0, y: 0, width: 100, height: 100 }, padding: 0, beside: 0, centered: false, cells, given: None, past: (0, 0) };
        let console = Console::spawn(&Nobody(sender), &Begin::from(spec), site, Rules { scrollback: 100, ..Rules::default() }, &Arc::new(Theme::built_in()), |_| ()).unwrap();
        console.pane.tell(|t| t.advance(setup.as_bytes()));
        (console, read)
    }

    #[test]
    fn a_pane_keeps_the_variables_of_another_start_to_itself() {
        // Two ways to the same name are one too many, so this stops being compiled once they can
        // be written down, as what is kept for the next start is.
        trait Unwritten<Way> {
            fn holds() {}
        }
        impl<T> Unwritten<()> for T {}
        impl<T: serde::Serialize> Unwritten<u8> for T {}
        <ori_pty::Inherited as Unwritten<_>>::holds();

        let inherited = ori_pty::Inherited([("THEIRS".into(), "hush".into())].into());
        let spec = Spec { inherited: Some(Arc::new(inherited)), ..Spec::default() };
        let (console, _) = console_of(&spec, "");
        assert!(console.inherited == spec.inherited, "for its program to run once more");
        let told = format!("{} {:?} {spec:?} {}", console.state(&telling(true)), console.inherited, serde_json::to_string(&spec).unwrap());
        assert!(!told.contains("hush") && !told.contains("THEIRS"), "{told}");
    }

    #[test]
    fn a_pane_of_another_size_shows_the_upper_left_and_a_click_finds_its_cell() {
        // Ten by five cells have room.
        let edge = |x, y, width, height| Rect { x, y, width, height };
        for (both, edges, last) in [(604, [edge(60, 0, 1, 81), edge(0, 80, 61, 1)], (6, 4)), (2009, [edge(200, 0, 0, 100), edge(0, 180, 100, 0)], (10, 5)), (1003, [edge(100, 0, 0, 61), edge(0, 60, 100, 1)], (10, 3))] {
            let (sender, read) = channel();
            let (one, _) = console("");
            let spec = Spec::default();
            let begin = Begin { left: Some(both), ..Begin::from(&spec) };
            let mut console = Console::join(&Nobody(sender), &begin, one.site, Rules::default(), &Arc::new(Theme::built_in()), |_| ()).unwrap();
            console.settle(one.site).unwrap();
            assert_eq!((console.size(), console.room()), (((both / 100) as u16, (both % 100) as u16), (10, 5)));
            assert_eq!(console.edges(one.site.area).unwrap(), edges, "{both}");
            for (at, (column, row)) in [((35.0, 45.0), (4, 3)), ((99.0, 99.0), last)] {
                console.moved(at, Mods::default());
                console.clicked(Button::Left, true, Mods::default(), &mut Clipboards::default());
                assert_eq!(sent(&console, &read), format!("^[<0;{column};{row}M"), "{both}");
            }
        }
    }

    /// One of 20 by 9 cells, with room for ten by five.
    fn larger(setup: &str) -> (Console, Receiver<Vec<u8>>) {
        let ((sender, read), (one, _)) = (channel(), console(""));
        let spec = Spec::default();
        let begin = Begin { left: Some(2009), ..Begin::from(&spec) };
        let mut console = Console::join(&Nobody(sender), &begin, one.site, Rules { scrollback: 100, ..Rules::default() }, &Arc::new(Theme::built_in()), |_| ()).unwrap();
        console.settle(one.site).unwrap();
        console.pane.tell(|t| t.advance(setup.as_bytes()));
        (console, read)
    }

    #[test]
    fn the_part_in_view_goes_along_with_the_cursor() {
        let (mut console, read) = larger("");
        // Where the cursor goes, what is out of view then, and the cell of a click at the fourth
        // column and the third row in view.
        for (to, past, cell) in [
            ("\x1b[5;10H", (0, 0), "4;3"),
            ("\x1b[9;20H", (10, 4), "14;7"),
            // No further than it must.
            ("\x1b[6;15H", (10, 4), "14;7"),
            ("\x1b[4;12H", (10, 3), "14;6"),
            // As far as it can at the left, where lines begin.
            ("\x1b[4;10H", (0, 3), "4;6"),
            // While a program draws it hides the cursor, which is anywhere then.
            ("\x1b[?25l\x1b[H", (0, 3), "4;6"),
            ("\x1b[?25h", (0, 0), "4;3"),
            // Large letters take two columns each.
            ("\x1b[2;1H\x1b#6\x1b[2;8H", (6, 0), "10;3"),
        ] {
            console.pane.tell(|t| t.advance(to.as_bytes()));
            let before = console.site.past;
            assert_eq!((console.go_along(), console.site.past), (before != past, past), "{to:?}");
            console.moved((35.0, 45.0), Mods::default());
            console.clicked(Button::Left, true, Mods::default(), &mut Clipboards::default());
            assert_eq!(sent(&console, &read).split("^[<0;").nth(1).unwrap(), format!("{cell}M"), "{to:?}");
            console.clicked(Button::Left, false, Mods::default(), &mut Clipboards::default());
            sent(&console, &read);
            assert!(!console.go_along());
        }
    }

    #[test]
    fn a_part_ends_where_its_window_leads_the_size() {
        let (mut console, _) = larger("\x1b[9;20H");
        assert!(console.go_along());
        let area = quad::Rect { x: 0, y: 0, width: 100, height: 100 };
        let site = Site { area: Rect { x: 0, y: 0, width: 130, height: 110 }, padding: 3, ..console.site };
        console.settle(Site { given: None, past: (0, 0), ..site }).unwrap();
        // More has room now, and nothing of it lies in the padding.
        assert_eq!((console.site.past, console.site.origin()), ((8, 4), (3 - 80, 3 - 80)));
        assert_eq!(console.part_of(quad::Rect { width: 130, height: 110, ..area }), quad::Rect { x: 3, y: 3, width: 120, height: 100 });
        console.settle(Site { area: Rect { x: 0, y: 0, width: 300, height: 300 }, given: None, past: (0, 0), ..site }).unwrap();
        assert_eq!(console.site.past, (0, 0));
        assert_eq!(console.part_of(area), area);
    }

    #[test]
    fn all_that_was_printed_comes_into_view() {
        let lines: String = (0..30).map(|n| format!("{n}\r\n")).collect();
        let (mut console, _) = larger(&lines);
        assert!(console.go_along());
        assert_eq!(console.site.past, (0, 4));
        // Two lines of 22 are above, and then none.
        for (by, past) in [(-20, 2), (-2, 0), (2, 0), (100, 4)] {
            console.pane.scroll(by);
            console.go_along();
            assert_eq!(console.site.past, (0, past), "{by}");
        }
    }

    #[test]
    fn what_is_found_comes_into_view() {
        let printed: String = (0..30).map(|n| format!("{n}\r\n")).collect();
        let (mut console, _) = larger(&format!("1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n{:>16}\r\n{printed}{:>18}\r\n", "far", "far"));
        let look = |console: &mut Console| {
            console.pane.copy(crate::pane::Look { focused: true, preedit: "", blink: true, contrast: 1.0 }, Instant::now());
            console.go_along();
            let (here, row) = console.pane.finding.as_ref().and_then(|f| f.here().copied()).map(|h| (h, console.pane.with(|t| h.start.line - console.pane.first_line(t)))).unwrap();
            let past = console.site.past;
            assert!((past.0 as usize..=past.0 as usize + 7).contains(&here.start.column) && (past.1 as u64..past.1 as u64 + 5).contains(&row), "{here:?} in row {row}, {past:?}");
            past
        };
        console.pane.start_finding(crate::finding::Wanted { text: "far".into(), ..Default::default() }, crate::find::Case::Smart);
        assert_eq!(look(&mut console), (8, 3));
        // What is printed meanwhile does not carry it off.
        console.pane.tell(|t| t.advance(b"\x1b[H"));
        assert_eq!(look(&mut console), (8, 3));
        // The next is near the first line of all.
        console.pane.finding.as_mut().unwrap().step(crate::find::Way::Older);
        assert_eq!(look(&mut console), (8, 2));
        assert_eq!(look(&mut console), (8, 2));
        // And whoever scrolls on from there sees the first.
        console.pane.scroll(-20);
        console.go_along();
        assert_eq!(console.site.past.1, 0);
        // Its last lines are there again once the search is over.
        console.pane.stop_finding();
        console.pane.scroll(100);
        console.pane.tell(|t| t.advance(b"\x1b[9;1H"));
        console.go_along();
        assert_eq!(console.site.past, (0, 4));
    }

    #[test]
    fn what_is_left_over_beside_the_text_goes_to_both_sides_and_takes_no_cell() {
        let (console, _) = console("");
        for beside in [8, 14] {
            // Down to less than there is room for at all.
            for (width, height) in (400..421).zip(300..321).chain([(20, 30), (5, 5)]) {
                let area = Rect { x: 50, y: 70, width, height };
                let site = Site { area, padding: 8, beside, ..console.site };
                let on = Site { centered: true, ..site };
                assert_eq!(site.corner(), (58, 78));
                assert_eq!((on.grid().columns, on.grid().rows), (site.grid().columns, site.grid().rows));
                assert_eq!(Site { given: Some((3, 2)), ..on }.corner(), on.corner(), "another grid begins elsewhere");
                let ((left, top), grid) = ((on.corner().0 - area.x, on.corner().1 - area.y), on.grid());
                let (right, below) = (width as i32 - left - i32::from(grid.width), height as i32 - top - i32::from(grid.height));
                if width < 100 {
                    assert_eq!((left, top), (8, 8));
                    continue;
                }
                assert!((0..=1).contains(&(right - left)) || left >= 8 && right == beside, "{width}: {left} and {right}");
                assert!((0..=1).contains(&(below - top)) && top >= 8, "{height}: {top} and {below}");
            }
        }
    }

    #[test]
    fn a_selection_pulled_past_the_edge_brings_the_rest_into_view() {
        let (mut console, _) = larger("\x1b[?1000l\x1b[1;1Habcdefghijklmnopqrst\x1b[9;1Habcdefghijklmnopqrst\x1b[1;1H");
        console.go_along();
        let to = |console: &mut Console, at| {
            console.moved(at, Mods::default());
            while console.pull() {}
            assert!(!console.go_along());
            console.site.past
        };
        console.moved((1.0, 1.0), Mods::default());
        console.clicked(Button::Left, true, Mods::default(), &mut Clipboards::default());
        assert_eq!(to(&mut console, (109.0, 50.0)), (10, 0));
        assert_eq!(to(&mut console, (99.0, 109.0)), (10, 4));
        assert_eq!(console.pane.selection.as_ref().map(|s| console.pane.with(|t| s.text(t.grid()))).unwrap().lines().last(), Some("abcdefghijklmnopqrst"));
        assert_eq!(to(&mut console, (-1.0, -1.0)), (0, 0));
        // It stays where the person looks until the cursor goes on.
        assert_eq!(to(&mut console, (109.0, 50.0)), (10, 0));
        console.clicked(Button::Left, false, Mods::default(), &mut Clipboards::default());
        assert!(!console.go_along());
        console.pane.tell(|t| t.advance(b"\x1b[1;2H"));
        assert!(console.go_along() && console.site.past == (0, 0));
        // Where all is in view there is nothing at the side to go to.
        let (mut whole, _) = self::console("");
        whole.clicked(Button::Left, true, Mods::default(), &mut Clipboards::default());
        whole.moved((200.0, 50.0), Mods::default());
        assert_eq!(whole.beyond(), 0);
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
        assert_eq!(console.state(&telling(true))["directory"], "/srv/\u{fffd}");
    }

    fn telling(texts: bool) -> Tells {
        Tells { all: false, texts, runs: Question::within(Duration::ZERO) }
    }

    #[test]
    fn a_pane_whose_program_the_system_does_not_name_in_time_says_so() {
        struct Stuck(Line);
        impl Source for Stuck {
            fn writer(&self) -> Writer {
                self.0.writer()
            }
            fn resize(&self, size: Size) -> Result<()> {
                self.0.resize(size)
            }
            fn running(&self) -> Option<String> {
                panic!("nobody may wait for this")
            }
            fn running_within(&self, _: &Question) -> std::result::Result<Option<String>, ori_pty::Late> {
                Err(ori_pty::Late)
            }
            fn directory(&self) -> Option<PathBuf> {
                None
            }
        }
        struct Slow(Sender<Vec<u8>>);
        impl Host for Slow {
            fn start(&self, _: &Spec, _: Size, _: Hear) -> Result<Box<dyn Source>> {
                Ok(Box::new(Stuck(Line(Writer::to(Reads(self.0.clone()))?, None))))
            }
        }
        let (usual, _read) = console("");
        let spec = Spec::default();
        let slow = Console::spawn(&Slow(channel().0), &Begin::from(&spec), usual.site, Rules::default(), &Arc::new(Theme::built_in()), |_| ()).unwrap();
        let state = slow.state(&telling(true));
        assert_eq!((&state["running"], &state["unknown"], &state["columns"]), (&Value::Null, &json!(["running"]), &json!(10)));
        assert!(usual.state(&telling(true)).get("unknown").is_none());
    }

    #[test]
    fn who_may_not_read_screens_is_told_nothing_that_stands_there() {
        // The shell says of its own accord what runs, and that is no title.
        let (mut console, _read) = console("\x1b]3008;start=1;type=command;cmdline=hush now;user=me\x1b\\hush\r\nhush");
        console.pane.select_all();
        console.pane.start_finding(crate::finding::Wanted { text: "hush".into(), ..Default::default() }, crate::find::Case::Smart);
        let list = json!({ "id": "mine.list", "text": "hush", "rows": [{ "title": "hush" }], "count": 1 });
        let asleep = json!({ "asleep": true, "title": "a title", "command": "hush", "with": ["hush"], "text": "hush" });
        let mut state = json!({ "id": 1, "title": "a title", "problem": "hush", "signs": ["hush"], "overlay": list, "tabs": [{ "id": 2, "panes": [console.state(&telling(true)), asleep], "later": "hush" }], "later": { "deep": "hush" } });
        let pane = &state["tabs"][0]["panes"][0];
        for field in ["selection", "find", "contexts"] {
            assert!(pane[field].to_string().contains("hush"), "{field} has it for those who may: {pane}");
        }
        assert_eq!(pane["selected"], true);
        // For those who may not, it is not even copied, and that something is missing is still said.
        let mut bare = json!({ "tabs": [{ "panes": [console.state(&telling(false))] }] });
        assert_eq!(bare["tabs"][0]["panes"][0]["selection"], "");
        crate::control::without_texts(&mut bare);
        crate::control::without_texts(&mut state);
        assert_eq!(bare["tabs"][0]["panes"][0], state["tabs"][0]["panes"][0]);
        assert!(!state.to_string().contains("hush"), "{state}");
        // What plugins without rights go by stays, and what is missing is said.
        let (tab, pane) = (&state["tabs"][0], &state["tabs"][0]["panes"][0]);
        assert_eq!((&pane["selected"], &pane["contexts"][0]["user"]), (&json!(true), &json!("me")));
        assert!(pane["title"].is_string() && pane["variables"].is_object() && pane["columns"] == 10 && pane["running"].is_null());
        assert_eq!(state["overlay"], json!({ "id": "mine.list", "left_out": true }));
        assert!([&state, tab, pane, &pane["contexts"][0], &tab["panes"][1]].iter().all(|of| of["left_out"] == true), "{state}");
        // Where nothing is missing, nothing is said.
        let (plain, _read) = self::console("");
        let mut state = json!({ "id": 1, "overlay": null, "tabs": [{ "id": 2, "panes": [plain.state(&telling(false))] }] });
        let whole = state.clone();
        crate::control::without_texts(&mut state);
        assert_eq!(state, whole);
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

    #[test]
    fn a_program_that_asks_for_shift_has_it_only_while_it_has_the_pointer() {
        let shift = Mods::SHIFT;
        let click = |console: &mut Console| {
            console.clicks = Default::default();
            for down in [true, false] {
                console.clicked(Button::Left, down, shift, &mut Clipboards::default());
            }
            console.wheel(MouseScrollDelta::LineDelta(0.0, 1.0), TouchPhase::Moved, shift);
        };
        let (mut console, read) = console("some text\x1b[?1000;1006h");
        console.pointer = (12.0, 5.0);
        click(&mut console);
        assert!(console.is_kept(shift) && !console.is_kept(Mods::default()));
        console.pane.tell(|t| t.advance(b"\x1b[>1s"));
        click(&mut console);
        // It ended without giving Shift back: the shell after it loses nothing.
        console.pane.tell(|t| t.advance(b"\x1b[?1000l"));
        click(&mut console);
        console.pane.tell(|t| t.advance(b"\x1b[?1000h\x1b[>0s"));
        click(&mut console);
        assert_eq!(sent(&console, &read), "^[<4;2;1M^[<4;2;1m^[<68;2;1M");
    }

    #[test]
    fn a_program_hears_how_large_window_and_screen_are_and_not_where() {
        let (mut console, _read) = console("");
        let mut asks = |around: Around| {
            console.stand_in(around);
            let told = console.pane.tell(|t| {
                t.advance(b"\x1b[11t\x1b[13t\x1b[13;2t\x1b[14;2t\x1b[15t\x1b[19t");
                t.take_replies()
            });
            String::from_utf8(told).unwrap()
        };
        let around = Around { iconified: false, places: None, outside: Some((810, 520)), screen: Some((1920, 1080)) };
        assert_eq!(asks(around), "\x1b[1t\x1b[4;520;810t\x1b[5;1080;1920t\x1b[9;54;192t");
        assert_eq!(asks(Around { outside: Some((900, 600)), screen: None, ..around }), "\x1b[1t\x1b[4;600;900t");
    }

    #[test]
    fn a_tab_has_its_short_name_until_that_is_taken_back() {
        let (mut console, _read) = console("");
        console.set_title("me@here: ~/a/b".into());
        assert_eq!(console.tab_title(), "me@here: ~/a/b");
        assert!(console.name_tab("b") && !console.name_tab("b"));
        assert_eq!((console.title(), console.tab_title()), ("me@here: ~/a/b", "b"));
        assert!(console.name_tab(""));
        assert_eq!(console.tab_title(), "me@here: ~/a/b");
    }

    #[test]
    fn typing_hides_the_pointer_as_the_program_says_and_else_as_usual() {
        let hides = |said: &str| [false, true].map(|usual| console(said).0.hides_pointer(usual));
        assert_eq!(hides(""), [false, true]);
        assert_eq!(hides("\x1b[>0p"), [false; 2]);
        assert_eq!(hides("\x1b[>1p"), [true; 2]);
        assert_eq!(hides("\x1b[>1p\x1b[?1000h"), [false; 2]);
        for always in ["\x1b[>2p\x1b[?1000h", "\x1b[>3p\x1b[?1000h"] {
            assert_eq!(hides(always), [true; 2]);
        }
        assert_eq!(hides("\x1b[>2p\x1b[>p"), [false, true]);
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
