//! The terminal: what a byte stream means for the screen.
//!
//! Anything that concerns the world outside the grid comes out as an [`Event`]
//! or as reply bytes; the owner decides what to do with it.

mod again;
mod base64;
pub mod clip;
mod csi;
mod cursors;
mod direction;
pub mod drags;
mod drops;
mod edit;
mod event;
mod inline;
mod kitty;
mod locator;
mod modes;
mod music;
mod multiplexers;
mod notice;
mod osc;
mod pages;
mod pictures;
mod rectangles;
mod ruled;
mod report;
mod shapes;
mod sixel;
mod sized;
mod stacks;
mod state;
mod status;
mod titles;
pub mod transfer;
mod words;
mod window;
mod work;
mod written;
#[cfg(test)]
mod tests;

pub use cursors::{ExtraShape, ExtraTint, Extras};
pub use drops::{Drag, Want};
pub use kitty::{Medium, Named, Reads};
pub use event::{Event, Progress, ProgressState, Sequence};
pub use notice::{Notice, Occasion, Urgency};
pub use osc::{Clicks, Context, FEATURES, clipboard_reply};
pub use status::{State, Status};
pub use window::{Window, Wish};
use work::Calls;
pub use work::{Done, Work};

use crate::bidi::Path;
use crate::cell::{LineSize, Mark, Pen};
use crate::charsets::{Charset, Letters};
use crate::graphics::{Graphics, MOST_HELD};
use crate::grid::{Grid, Point, Size};
use crate::input::event::OtherKeys;
use crate::keytext::KeyTexts;
use crate::loaded::{Store, protocol};
use crate::macros::Macros;
use crate::mode::{Mode, Modes};
use crate::music::Note;
use crate::palette::Palette;
use crate::parser::{Handler, Params, Parser};
use event::Events;
use pictures::Arriving;
use std::collections::BTreeSet;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

impl CursorShape {
    /// By their numbers in DECSCUSR while they blink. The next one up is the same, but steady.
    const NUMBERED: [(u16, Self); 3] = [(1, Self::Block), (3, Self::Underline), (5, Self::Bar)];

    fn numbered(number: u16) -> Option<Self> {
        Self::NUMBERED.iter().find(|(own, _)| (*own..=own + 1).contains(&number)).map(|(_, shape)| *shape)
    }

    fn number(self, steady: bool) -> u16 {
        Self::NUMBERED.iter().find(|(_, own)| *own == self).map_or(0, |(number, _)| number + steady as u16)
    }
}

/// The cursor as the person wants it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UsualCursor {
    pub shape: CursorShape,
    /// Until a program chooses a steady one, or never whatever they choose. Without either it
    /// is up to them.
    pub blinks: Option<bool>,
}

/// What DECSC saves and DECRC restores.
#[derive(Debug, Clone, Default)]
struct Cursor {
    point: Point,
    /// Where it was sent, whatever stood before that place, until something is written.
    sent: Option<Point>,
    pen: Pen,
    /// The last column was written; the next character wraps first.
    pending_wrap: bool,
    letters: Letters,
}

impl Cursor {
    /// After a change of width a full row may have room again. The next
    /// character then follows the last one instead of wrapping.
    fn settle(&mut self, columns: usize) {
        if self.pending_wrap && self.point.column + 1 < columns {
            self.point.column += 1;
            self.pending_wrap = false;
        }
    }
}

struct Screen {
    grid: Grid,
    graphics: Graphics,
    ruled: ruled::Ruled,
    cursor: Cursor,
    saved: Option<(Cursor, bool)>,
    /// Kitty keyboard flags; the last entry is in force.
    keyboard: Vec<u8>,
    shapes: shapes::Shapes,
    /// A prompt was marked whose command has not reported its end.
    prompt_open: bool,
    redraws: Redraws,
}

/// What a shell draws again of its prompt when the width changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Redraws {
    #[default]
    Nothing,
    /// The line that is typed in.
    Last,
    All,
}

impl Screen {
    fn new(size: Size, scrollback: usize) -> Self {
        Self { grid: Grid::new(size, scrollback), graphics: Graphics::default(), ruled: Default::default(), cursor: Cursor::default(), saved: None, keyboard: Vec::new(), shapes: shapes::Shapes::default(), prompt_open: false, redraws: Redraws::Nothing }
    }

    /// Says which line stands where the given one did before, if it is held.
    fn resize(&mut self, size: Size, cell: (u16, u16), line: Option<u64>, reflow: bool, drawn: Option<usize>) -> Option<u64> {
        let mut saved = self.saved.as_mut().map(|(cursor, _)| cursor);
        let mut tops = self.graphics.tops();
        let pictures = tops.len();
        tops.extend(self.ruled.rows());
        tops.extend(line.map(|l| l as i64));
        self.cursor.point = self.grid.resize(size, self.cursor.point, saved.as_mut().map(|c| &mut c.point), &mut tops, reflow, drawn);
        let line = line.and_then(|_| u64::try_from(tops.pop()?).ok());
        let (pictures, ruled) = tops.split_at(pictures);
        if !pictures.is_empty() {
            self.graphics.resettle(cell, pictures, self.grid.numbers());
        }
        if !ruled.is_empty() {
            self.ruled.resettle(ruled, self.grid.numbers());
        }
        let columns = self.grid.size().columns;
        self.cursor.settle(columns);
        if let Some(cursor) = saved {
            cursor.settle(columns);
        }
        line
    }
}

/// A terminal without a window. It does nothing by itself: whoever feeds it also takes its
/// replies and events, and does the work it hands out.
pub struct Terminal {
    parser: Parser,
    state: Machine,
}

impl Terminal {
    pub fn new(size: Size, scrollback: usize) -> Self {
        Self { parser: Parser::default(), state: Machine::new(size, scrollback) }
    }

    pub fn advance(&mut self, bytes: &[u8]) {
        self.begin_read();
        let mut rest = bytes;
        while !rest.is_empty() {
            rest = &rest[self.advance_some(rest)..];
            while let Some(work) = self.take_work() {
                self.finish(work.run());
            }
        }
    }

    /// What follows comes from another read. The macros that are called in one print no more than
    /// a certain amount together, and the calls beyond that are left out.
    pub fn begin_read(&mut self) {
        self.state.calls.begin();
    }

    /// The same, but stops early when little was given that takes long. Returns how many
    /// bytes were taken, so that others can look at the terminal before the rest. Work
    /// that it leaves has to be done before.
    pub fn advance_some(&mut self, bytes: &[u8]) -> usize {
        self.parser.advance_some(&mut self.state, bytes)
    }

    /// Something to be done without the terminal, whose result `finish` takes. That can
    /// leave more of it.
    pub fn take_work(&mut self) -> Option<Work> {
        self.state.take_work()
    }

    pub fn finish(&mut self, done: Done) {
        self.state.manner = None;
        self.state.finish(done);
    }

    /// Bytes to send back to the program.
    pub fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.state.replies)
    }

    pub fn has_events(&self) -> bool {
        !self.state.events.is_empty()
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.state.events).into()
    }

    pub fn grid(&self) -> &Grid {
        &self.state.view().grid
    }

    /// The screen that the shell writes on, with its cursor. While a program such as an editor
    /// fills the window with another, this is the one behind it, where the program was started.
    pub fn shell_screen(&self) -> (&Grid, Point) {
        let screen = self.state.primary();
        (&screen.grid, screen.cursor.point)
    }

    pub fn graphics(&self) -> &Graphics {
        &self.state.view().graphics
    }

    /// The most bytes that all screens and pages together keep for pictures, films included,
    /// which are 160 MiB if nobody says. With less than there is, the oldest go at once, first
    /// those of screens that do not show. A picture that takes more alone is refused before
    /// room is made for it, and with none at all every one is. One that is still arriving comes
    /// on top.
    pub fn set_picture_memory(&mut self, most: usize) {
        self.state.limit_pictures(most);
    }

    pub fn cursor(&self) -> Point {
        self.state.view().cursor.point
    }

    /// The cursors that the program shows beside its own.
    pub fn extra_cursors(&self) -> &Extras {
        &self.state.extras
    }

    /// Whether characters that Unicode calls ambiguous in width, like ☆, ① and frames, take two
    /// columns and not one, as somebody may want it among Chinese, Japanese or Korean text. What
    /// was printed before keeps the columns it has.
    pub fn set_ambiguous_wide(&mut self, wide: bool) {
        self.state.manner = None;
        self.state.ambiguous_wide = wide;
    }

    pub fn ambiguous_wide(&self) -> bool {
        self.state.ambiguous_wide
    }

    /// Whether programs may put texts on function keys, which are then typed for the person. What
    /// was loaded goes when they no longer may. Who takes over says so before `go_on`.
    pub fn set_key_texts(&mut self, on: bool) {
        self.state.takes_key_texts = on;
        if !on {
            self.state.manner = None;
            self.state.key_texts = None;
        }
    }

    /// Whether programs may have a status line. One that is there goes when they no longer may,
    /// as if its program had taken it away. See [`Self::status_line`].
    pub fn set_status_lines(&mut self, on: bool) {
        self.state.takes_status_lines = on;
        self.state.manner = None;
        self.state.mind_status_line();
    }

    pub(crate) fn key_texts(&self) -> Option<&KeyTexts> {
        self.state.key_texts.as_deref()
    }

    /// The shape of the pointer that the program wants, by its name in CSS.
    pub fn pointer_shape(&self) -> Option<&'static str> {
        self.state.screen().shapes.current()
    }

    /// Whether the program wants to hear of the mouse with Shift held too, which else is for
    /// selecting past it (XTSHIFTESCAPE).
    pub fn wants_shift(&self) -> bool {
        self.state.wants_shift
    }

    /// When the pointer hides as somebody types, if a program said so (XTSMPOINTER): 0 never,
    /// 1 unless the mouse is reported, 2 always, 3 also as it leaves the window and comes back.
    pub fn hides_pointer(&self) -> Option<u8> {
        self.state.hides_pointer
    }

    pub fn cursor_shape(&self) -> CursorShape {
        self.state.cursor_shape.unwrap_or(self.state.usual.shape)
    }

    /// Whether the cursor blinks, by what the program and the person want.
    pub fn cursor_blinks(&self) -> bool {
        self.state.cursor_blinks()
    }

    /// Whether whoever feeds it knows the screen and no scrollback, and draws the screen again
    /// from its top when it grew, as the console of Windows does. Rows that came back from the
    /// scrollback would stand there and be lost, so they stay in it.
    pub fn set_redrawn(&mut self, on: bool) {
        self.state.primary_mut().grid.redrawn = on;
    }

    /// Whether the cursor stays on its row when the size changes, with lines of the scrollback
    /// above it. The newer console of Windows takes its place from here, and PowerShell goes on
    /// typing on the row where its prompt was.
    pub fn set_steady(&mut self, on: bool) {
        self.state.primary_mut().grid.steady = on;
    }

    /// How the cursor looks while no program says so.
    pub fn set_usual_cursor(&mut self, usual: UsualCursor) {
        self.state.usual = usual;
    }

    /// Whether programs get sums of what is on the screen, by which they can read all of it.
    pub fn give_sums(&mut self, on: bool) {
        self.state.sums = on;
    }

    /// Where the window is and how large, for programs that ask.
    pub fn set_window(&mut self, window: Window) {
        self.state.window = window;
    }

    pub fn mode(&self, mode: Mode) -> bool {
        self.state.mode_shown(mode)
    }

    /// Whether the screen that shows has no scrollback: the alternate one, or a page behind
    /// the first.
    pub fn is_alternate(&self) -> bool {
        self.state.shows_another()
    }

    /// Whether a shell that marks its prompts is at one, and not at a command.
    pub fn is_typed_at(&self) -> bool {
        !self.is_alternate() && self.state.is_at_prompt()
    }

    pub fn keyboard_flags(&self) -> u8 {
        self.state.screen().keyboard.last().copied().unwrap_or(0)
    }

    pub fn modify_other_keys(&self) -> OtherKeys {
        self.state.modify_other_keys
    }

    pub fn title(&self) -> &str {
        self.state.titles.window()
    }

    /// The shorter name for the tab, where a program gave one.
    pub fn tab_title(&self) -> Option<&str> {
        self.state.titles.tab()
    }

    pub fn palette(&self) -> &Palette {
        &self.state.palette
    }

    pub fn palette_mut(&mut self) -> &mut Palette {
        self.state.manner = None;
        &mut self.state.palette
    }

    /// Resizes the grid. `cell` is the size of a cell in pixels.
    ///
    /// The size is that of all rows there are. While a program has a status line, that is one
    /// of them: [`Self::grid`] then has a row less than was given here, as soon as the bytes
    /// that ask for the line are read, so all who read the same bytes agree. Whoever owns the
    /// program tells it the size of the grid, here and after [`Event::StatusLine`], and draws
    /// [`Self::status_line`] below it. The screen keeps one row at least, and then there is
    /// no line to draw.
    pub fn resize(&mut self, size: Size, cell: (u16, u16)) {
        self.state.resize(size, cell, None);
    }

    /// The same, and tells which line stands where one did before, if it is held.
    pub fn resize_around(&mut self, size: Size, cell: (u16, u16), line: u64) -> Option<u64> {
        self.state.resize(size, cell, Some(line))
    }

    /// After a change of width, wraps more of the scrollback anew: about as many rows
    /// as given. Says whether there are more. The rest works as well before that.
    pub fn rewrap_more(&mut self, rows: usize) -> bool {
        self.state.first_mut().grid.rewrap_more(rows)
    }

    pub fn set_scrollback(&mut self, limit: usize) {
        self.state.first_mut().grid.set_limit(limit);
    }

    /// Puts the output that begins in a line away, or shows it. See [`Grid::is_folded`].
    pub fn fold(&mut self, line: u64, folded: bool) {
        self.state.view_mut().grid.fold(line, folded);
    }

    /// Tells a subscribed program that the light or dark preference changed.
    pub fn color_scheme_changed(&mut self) {
        if self.mode(Mode::ColorSchemeReports) {
            self.state.report_color_scheme();
        }
    }
}

struct Machine {
    /// The one that shows.
    screen: Screen,
    /// The primary one while the alternate one shows, and else that, from its first use on:
    /// most shells never ask for it.
    hidden: Option<Box<Screen>>,
    on_alternate: bool,
    /// Pages and the status line, from their first use on.
    aside: Option<Box<pages::Aside>>,
    modes: Modes,
    /// Which way the lines run that begin from now on.
    path: Path,
    /// The set that `<` stands for in a designation.
    preferred: Charset,
    /// The characters that the program loaded, once there are any.
    loaded: Option<Box<Store>>,
    macros: Option<Box<Macros>>,
    calls: Calls,
    /// What the program put on function keys, if the owner lets it.
    key_texts: Option<Box<KeyTexts>>,
    takes_key_texts: bool,
    takes_status_lines: bool,
    /// Bytes above 7F are characters of the sets, as a program asked for ISO 2022.
    eight_bit: bool,
    /// The level of conformance that a program set by DECSCL, which it can only ask for again.
    level: u16,
    /// Answers begin with one byte instead of ESC and a letter, while text is no UTF-8.
    single: bool,
    /// Controls of one byte that come lose their high bit, and are some other control.
    cuts: bool,
    /// DECCARA and DECRARA keep to the columns of their corners in every row.
    exact: bool,
    /// Whether a program may ask for sums of what is on the screen, and how it wants them.
    sums: bool,
    sum: u16,
    saved_modes: Modes,
    /// Scroll region, half-open.
    rows: Range<usize>,
    columns: Range<usize>,
    tabs: BTreeSet<usize>,
    palette: Palette,
    /// What a program chose, until it says that the usual one will do.
    cursor_shape: Option<CursorShape>,
    usual: UsualCursor,
    /// How the bell sounds, if a program changed that.
    bell: Option<Note>,
    statuses: status::Statuses,
    /// Whether nobody can see it, as far as the owner told.
    unseen: bool,
    /// Whether the cursor blinked before a program made it very visible.
    calm: Option<bool>,
    /// Whether what is ambiguous in width takes two columns.
    ambiguous_wide: bool,
    /// Whether the last letter took one all the same. Only kept while the others take two.
    repeats_narrow: bool,
    /// Whether what joins a letter leaves it as wide as it is, for text that is printed once more.
    keeps_width: bool,
    /// What a program wants of the mouse beyond its reports.
    wants_shift: bool,
    hides_pointer: Option<u8>,
    extras: Extras,
    modify_other_keys: OtherKeys,
    titles: titles::Titles,
    window: Window,
    styles: Box<stacks::Styles>,
    locator: locator::Locator,
    cell: (u16, u16),
    /// The most that the pictures of all screens may take together.
    picture_memory: usize,
    arriving: Arriving,
    work: Option<Work>,
    /// What is no longer needed and may be large.
    gone: Vec<Box<dyn Send>>,
    /// The previous action printed a character that a cluster may extend.
    joinable: bool,
    last_printed: Option<char>,
    /// A letter and what came after it, to see whether they are one. Kept so that not every
    /// character that is asked about takes memory. It is never longer than what one cell holds
    /// and one character more. After a letter that had no room, it is that one.
    asked: String,
    /// What REP repeats: the last character that took cells of its own.
    repeatable: Option<char>,
    /// What the shell told of itself.
    shell: osc::marks::Shell,
    /// What comes was written down with every coloured cell it had, so that a new row takes
    /// no colour from the text that wraps into it.
    printing_again: bool,
    told: Option<Box<written::Told>>,
    /// Reads the files that pictures are in.
    reads: Option<kitty::Reads>,
    /// Notifications of which only a part has come.
    pieces: notice::Pieces,
    /// What was printed since a program said that it goes to the clipboard as well.
    copying: Option<String>,
    /// Data for the clipboard that a program has begun to send.
    writing: Option<Box<clip::Writing>>,
    /// Set while the program takes what is dragged over it.
    takes_drops: Option<Box<drops::Taker>>,
    gives_drags: Option<Box<drags::Source>>,
    tells_drags: Option<(drags::Takes, u64)>,
    /// How input was reported when the command that runs began.
    before: Option<([bool; osc::marks::INPUT.len()], Vec<u8>)>,
    transfers: transfer::Transfers,
    events: Events,
    replies: Vec<u8>,
    /// The sum of what lasts of its manner, until something comes that may change that.
    manner: Option<u64>,
}

impl Machine {
    fn new(size: Size, scrollback: usize) -> Self {
        let screen = Screen::new(size, scrollback);
        let size = screen.grid.size();
        Self {
            screen,
            hidden: None,
            on_alternate: false,
            aside: None,
            modes: Modes::default(),
            path: Path::default(),
            preferred: Charset::SUPPLEMENTAL,
            loaded: None,
            macros: None,
            calls: Calls::default(),
            key_texts: None,
            takes_key_texts: false,
            takes_status_lines: true,
            eight_bit: false,
            level: LEVEL,
            single: false,
            cuts: false,
            exact: false,
            sums: false,
            sum: 0,
            saved_modes: Modes::default(),
            rows: 0..size.rows,
            columns: 0..size.columns,
            tabs: default_tabs(0..size.columns),
            palette: Palette::default(),
            cursor_shape: None,
            usual: UsualCursor::default(),
            bell: None,
            statuses: Default::default(),
            unseen: false,
            ambiguous_wide: false,
            repeats_narrow: false,
            keeps_width: false,
            wants_shift: false,
            hides_pointer: None,
            extras: Extras::default(),
            modify_other_keys: OtherKeys::default(),
            titles: Default::default(),
            window: Window::default(),
            styles: Default::default(),
            calm: None,
            locator: Default::default(),
            cell: (0, 0),
            picture_memory: MOST_HELD,
            arriving: Arriving::default(),
            work: None,
            gone: Vec::new(),
            joinable: false,
            last_printed: None,
            asked: String::new(),
            repeatable: None,
            before: None,
            transfers: Default::default(),
            printing_again: false,
            told: None,
            reads: None,
            shell: osc::marks::Shell::default(),
            pieces: notice::Pieces::default(),
            copying: None,
            writing: None,
            takes_drops: None,
            gives_drags: None,
            tells_drags: None,
            events: Events::default(),
            replies: Vec::new(),
            manner: None,
        }
    }

    fn screen(&self) -> &Screen {
        &self.screen
    }

    fn screen_mut(&mut self) -> &mut Screen {
        &mut self.screen
    }

    fn primary(&self) -> &Screen {
        self.hidden.as_deref().filter(|_| self.on_alternate).unwrap_or(&self.screen)
    }

    fn primary_mut(&mut self) -> &mut Screen {
        self.hidden.as_deref_mut().filter(|_| self.on_alternate).unwrap_or(&mut self.screen)
    }

    fn alternate(&self) -> Option<&Screen> {
        if self.on_alternate { Some(&self.screen) } else { self.hidden.as_deref() }
    }

    /// Those there are.
    fn screens_mut(&mut self) -> impl Iterator<Item = &mut Screen> {
        let aside = self.aside.iter_mut().flat_map(|a| a.screens());
        std::iter::once(&mut self.screen).chain(self.hidden.as_deref_mut()).chain(aside)
    }

    /// Shows the other screen, as it was left.
    fn swap_screens(&mut self) {
        let size = self.size();
        let hidden = self.hidden.get_or_insert_with(|| Box::new(Screen::new(size, 0)));
        std::mem::swap(&mut self.screen, hidden);
        self.on_alternate = !self.on_alternate;
        if self.size() != size {
            let (drawn, cell) = (self.drawn_again(), self.cell);
            self.screen.resize(size, cell, None, true, drawn);
        }
        self.look_for_large();
    }

    fn cursor(&mut self) -> &mut Cursor {
        &mut self.screen_mut().cursor
    }

    fn size(&self) -> Size {
        self.screen.grid.size()
    }

    /// A cell in pixels. Whoever shows nothing need not say, but pictures still
    /// take some room.
    fn cell_size(&self) -> (u16, u16) {
        if self.cell.0 == 0 || self.cell.1 == 0 { (10, 20) } else { self.cell }
    }

    /// The first row of what the shell draws anew at another width. It goes up by the
    /// rows it drew: had they been rewrapped, it would begin too low and leave pieces.
    fn drawn_again(&self) -> Option<usize> {
        let Screen { grid, cursor, redraws, .. } = self.primary();
        let mut above = (0..=cursor.point.row).rev();
        match redraws {
            _ if !self.is_at_prompt() => None,
            Redraws::Nothing => None,
            Redraws::Last => above.find(|&r| r == 0 || !grid.row(r - 1).wrapped),
            // If its beginning has left the screen, all of the screen is of it.
            Redraws::All => above.find(|&r| r == 0 || grid.row(r).mark == Mark::Prompt),
        }
    }

    fn resize(&mut self, size: Size, cell: (u16, u16), mut line: Option<u64>) -> Option<u64> {
        let writes_status = self.leave_status();
        let old = self.size();
        let size = self.beside_status(size);
        self.extras.resize(size);
        let mut drawn = self.drawn_again();
        let shown = line.take_if(|_| !self.shows_another());
        let on_first = self.page() == 0;
        let on_alternate = self.on_alternate;
        let screens = [Some(&mut self.screen), self.hidden.as_deref_mut()];
        let [primary, alternate] = if self.on_alternate { let [a, b] = screens; [b, a] } else { screens };
        // Whoever draws it changes it once, when it shows again.
        let primary = primary.filter(|p| !(on_alternate && p.grid.redrawn));
        let main = [(primary, on_first), (alternate, false)].into_iter().filter_map(|(screen, reflow)| Some((screen?, reflow)));
        let aside = self.aside.iter_mut().flat_map(|a| a.pages());
        for (screen, reflow) in main.chain(aside) {
            let shown = shown.filter(|_| reflow);
            let now = screen.resize(size, cell, shown, reflow, drawn.take());
            if shown.is_some() {
                line = now;
            }
        }
        let size = self.size();
        if size.columns > old.columns {
            self.tabs.extend(default_tabs(old.columns..size.columns));
        }
        self.rows = 0..size.rows;
        self.columns = 0..size.columns;
        self.settle_aside();
        self.look_for_large();
        self.cell = cell;
        self.joinable = false;
        if self.modes.get(Mode::ResizeReports) {
            self.report_size();
        }
        if writes_status {
            self.enter_status();
        }
        // Nobody may feed it for long after this.
        drop(self.take_gone());
        line
    }

    fn reset(&mut self) {
        self.refuse_drops();
        self.keep_drags();
        self.set_status_line(0);
        if self.on_alternate {
            self.swap_screens();
        }
        self.drop_pages();
        let fresh = Self::new(Size { rows: 1, columns: 2 }, 0);
        // Each field is named, so that a new one is not left out unseen: these stay, or are let
        // go of where others wait for that, and those with a `_` just begin anew.
        let Self {
            screen: Screen { grid, graphics, .. },
            hidden,
            mut palette,
            shell,
            cell,
            usual,
            unseen,
            mut locator,
            reads,
            transfers,
            events,
            replies,
            statuses,
            picture_memory,
            arriving,
            pieces,
            copying,
            writing,
            gone,
            work,
            on_alternate: _,
            aside,
            modes: _,
            path: _,
            preferred: _,
            loaded,
            macros: _,
            calls,
            key_texts: _,
            manner: _,
            takes_key_texts,
            takes_status_lines,
            eight_bit: _,
            saved_modes: _,
            rows: _,
            columns: _,
            tabs: _,
            cursor_shape: _,
            bell: _,
            calm: _,
            ambiguous_wide,
            repeats_narrow: _,
            keeps_width: _,
            wants_shift: _,
            hides_pointer: _,
            extras: _,
            modify_other_keys: _,
            titles: _,
            sums,
            window,
            sum: _,
            exact: _,
            level: _,
            single: _,
            cuts: _,
            styles: _,
            joinable: _,
            last_printed: _,
            asked: _,
            repeatable: _,
            printing_again: _,
            told: _,
            before: _,
            takes_drops: _,
            gives_drags: _,
            tells_drags,
        } = std::mem::replace(self, fresh);
        palette.reset_all();
        locator.stop();
        let size = grid.size();
        *self = Self { palette, shell: shell.after_reset(), cell, loaded, calls, takes_key_texts, takes_status_lines, picture_memory, usual, unseen, sums, window, ambiguous_wide, locator, reads, transfers, tells_drags, events, replies, ..Self::new(size, 0) };
        self.screen.grid = grid;
        self.screen.graphics = Graphics::default();
        if !statuses.is_empty() {
            self.events.push(Event::Status);
        }
        self.let_go((hidden, aside, graphics, arriving, pieces, copying, writing, gone, work));
        self.erase_rows(0..self.size().rows);
        self.erase_all_ruled();
        self.screen.grid.clear_scrollback();
        Store::reset(&mut self.loaded);
        self.end_call();
        self.events.push(Event::PaletteChanged);
        self.events.push(Event::PointerShape);
    }

    fn cursor_blinks(&self) -> bool {
        let asked = self.modes.get(Mode::CursorBlink);
        match self.usual.blinks {
            // Programs reset the mode each time they show the cursor, without a thought of
            // how it looks. Only one that chose a cursor chose this as well.
            Some(true) => asked || self.cursor_shape.is_none(),
            Some(false) => false,
            None => asked,
        }
    }

    /// DECSTR: resets state but keeps the screen's content.
    fn soft_reset(&mut self) {
        self.leave_status();
        let size = self.size();
        self.widen_margins();
        self.modes.restore(Modes::SOFT);
        self.preferred = Charset::SUPPLEMENTAL;
        self.exact = false;
        self.sum = 0;
        self.rows = 0..size.rows;
        self.columns = 0..size.columns;
        let screen = self.screen_mut();
        screen.cursor = Cursor { point: screen.cursor.point, ..Cursor::default() };
        screen.saved = None;
        screen.keyboard.clear();
    }
}

fn default_tabs(columns: Range<usize>) -> BTreeSet<usize> {
    columns.filter(|c| c % 8 == 0 && *c > 0).collect()
}

/// As of a VT220, which is what the answer to who this is says too.
const LEVEL: u16 = 62;

impl Handler for Machine {
    fn print(&mut self, c: char) {
        if self.screen().cursor.letters.special() {
            return self.put_translated(c);
        }
        self.put(c);
    }

    fn print_ascii(&mut self, run: &[u8]) {
        self.put_ascii(run);
    }

    fn print_text(&mut self, text: &[u8]) -> usize {
        self.put_text(text)
    }

    fn lines(&mut self, text: &[u8]) -> usize {
        self.pass_lines(text)
    }

    fn takes_bytes(&self) -> bool {
        self.eight_bit
    }

    fn cuts_controls(&self) -> bool {
        self.cuts
    }

    fn print_byte(&mut self, byte: u8) {
        self.put_byte(byte);
    }

    fn execute(&mut self, control: u8) {
        self.joinable = false;
        match control {
            0x05 => {}
            0x07 => self.ring(),
            0x08 => self.move_left(1),
            0x09 => {
                if self.modes.any(Modes::COPYING) {
                    self.copies('\t');
                }
                self.tab(1);
            }
            0x0a..=0x0c => {
                self.line_feed();
            }
            0x0d => self.carriage_return(),
            0x0e => self.cursor().letters.invoke_left(1),
            0x0f => self.cursor().letters.invoke_left(0),
            _ => {}
        }
    }

    fn csi(&mut self, params: &Params, intermediates: &[u8], action: u8) {
        self.joinable = false;
        self.control_sequence(params, intermediates, action);
    }

    fn esc(&mut self, intermediates: &[u8], action: u8) {
        // ST ends a string sequence and does nothing itself.
        if (intermediates, action) == (b"", b'\\') {
            return;
        }
        self.joinable = false;
        // Any but these, which programs send as they draw, may change how it is set.
        if !matches!((intermediates, action), (b"", b'7' | b'8' | b'D' | b'E' | b'M') | ([b'(' | b')', ..], _)) {
            self.manner = None;
        }
        match (intermediates, action) {
            (b"", b'7') => self.save_cursor(),
            (b"", b'8') => self.restore_cursor(),
            (b"", b'D') => self.index(),
            (b"", b'E') => {
                self.index();
                self.carriage_return();
            }
            (b"", b'H') => {
                let column = self.cursor().point.column;
                self.tabs.insert(column);
            }
            (b"", b'M') => self.reverse_index(),
            // HP's, and in the description of xterm: what is above the cursor stays.
            (b"", b'l' | b'm') => {
                let row = self.cursor().point.row;
                let top = if action == b'l' { row } else { 0 };
                // A region of one row is refused, as elsewhere.
                if top + 1 < self.rows.end {
                    self.rows.start = top;
                }
            }
            (b"", b'6') => self.back_index(),
            (b"", b'9') => self.forward_index(),
            (b"", b'c') => self.reset(),
            (b"", b'=') => self.modes.set(Mode::KeypadApplication, true),
            (b"", b'>') => self.modes.set(Mode::KeypadApplication, false),
            // The bell that is seen: how a bell is told is for the person to say.
            (b"", b'g') => self.ring(),
            (b"", b'Z') => self.report_attributes(),
            (b"", b'n') => self.cursor().letters.invoke_left(2),
            (b"", b'o') => self.cursor().letters.invoke_left(3),
            (b"", b'~') => self.cursor().letters.invoke_right(1),
            (b"", b'}') => self.cursor().letters.invoke_right(2),
            (b"", b'|') => self.cursor().letters.invoke_right(3),
            (b"", b'N') => self.cursor().letters.shift(2),
            (b"", b'O') => self.cursor().letters.shift(3),
            // The announced levels 1 and 2 begin with ASCII and Latin-1, level 3 with ASCII.
            (b" ", b'L'..=b'N') => {
                let letters = &mut self.screen_mut().cursor.letters;
                letters.designate(0, Charset::ASCII);
                letters.invoke_left(0);
                if action != b'N' {
                    letters.designate(1, Charset::LATIN_1);
                    letters.invoke_right(1);
                }
            }
            (b" ", b'F' | b'G') => self.single = action == b'G',
            (b" ", b'6' | b'7') => self.cuts = action == b'6',
            (b"%", b'@') => self.eight_bit = true,
            (b"%", b'G') | (b"%/", b'G'..=b'I') => self.eight_bit = false,
            (b"#", b'3') => self.size_line(LineSize::Upper),
            (b"#", b'4') => self.size_line(LineSize::Lower),
            (b"#", b'5') => self.size_line(LineSize::Ordinary),
            (b"#", b'6') => self.size_line(LineSize::Wide),
            (b"#", b'8') => self.alignment_pattern(),
            ([b'(' | b')' | b'*' | b'+' | b'-' | b'.' | b'/' | b'$', ..], _) => self.designate(intermediates, action),
            _ => {}
        }
    }

    fn waits(&self) -> bool {
        self.work.is_some()
    }

    fn osc(&mut self, data: &mut Vec<u8>, bell: bool) {
        self.manner = None;
        self.operating_system_command(data, bell);
    }

    fn dcs(&mut self, params: &Params, intermediates: &[u8], action: u8, data: &[u8]) {
        self.manner = None;
        match (intermediates, action) {
            (b"$", b'q') => self.report_setting(data),
            (b"$", b't') => self.restore_presentation(params.get(0, 0), data),
            (b"$", b'p') if params.get(0, 0) == 2 => self.restore_color_table(data),
            (b"+", b'q') => self.report_capabilities(data),
            (b"+", b'Q') => self.report_resources(data),
            (b"!", b'u') => self.prefer(params.get(0, 0) == 1, data),
            (b"!", b'z') => {
                if !self.calls.is_printing() {
                    let macros = self.macros.get_or_insert_default();
                    macros.define(params.get(0, 0), params.get(1, 0), params.get(2, 0), data);
                    if macros.is_empty() {
                        self.macros = None;
                    }
                }
            }
            (b"", b'|') => {
                if self.takes_key_texts {
                    let texts = self.key_texts.get_or_insert_default();
                    texts.load(params.get(0, 0), params.get(1, 0), params.get(2, 0), data);
                    if texts.is_empty() && !texts.locked() {
                        self.key_texts = None;
                    }
                }
            }
            (b"", b'{') => Store::soft(&mut self.loaded, &params.groups().map(|g| g[0]).collect::<Vec<_>>(), data),
            _ => {
                let mut whole = params.groups().map(|g| g[0].map_or(String::new(), |v| v.to_string())).collect::<Vec<_>>().join(";").into_bytes();
                whole.extend_from_slice(intermediates);
                whole.push(action);
                whole.extend_from_slice(data);
                self.events.push(Event::Unhandled { kind: Sequence::Dcs, data: whole });
            }
        }
    }

    fn dcs_begins(&mut self, params: &Params, intermediates: &[u8], action: u8) -> bool {
        let sixel = (intermediates, action) == (b"", b'q');
        if sixel {
            self.sixel_begins(params);
        }
        sixel
    }

    fn dcs_part(&mut self, data: &[u8]) -> usize {
        self.sixel_part(data)
    }

    fn dcs_ends(&mut self, whole: bool) {
        self.manner = None;
        if whole {
            self.sixel_ends();
        } else if let Some(mut sixel) = self.arriving.sixel.take() {
            self.keep_registers(&mut sixel);
            self.let_go(sixel);
        }
    }

    fn tune(&mut self, tune: &[u8]) {
        self.manner = None;
        self.play(crate::music::tune(tune).unwrap_or_default());
    }

    fn apc(&mut self, data: &mut Vec<u8>) {
        self.manner = None;
        if data.first() == Some(&b'G') {
            return self.graphics_command(data);
        }
        if data.starts_with(protocol::START.as_bytes()) {
            if let Some(answer) = protocol::hear(&mut self.loaded, data) {
                self.reply(format!("\x1b_{answer}\x1b\\"));
            }
            return;
        }
        self.events.push(Event::Unhandled { kind: Sequence::Apc, data: std::mem::take(data) });
    }
}
