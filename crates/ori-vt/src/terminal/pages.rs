//! Pages of memory and the status line. Hardly any program asks for either, so nothing of
//! them is there before one does. Wherever text goes, it is the screen that all else works
//! on: what is not written to waits here.

use super::again::Out;
use super::{Cursor, Event, Machine, Screen, Terminal};
use crate::grid::{Grid, Point, Size};
use crate::mode::{Mode, Modes};
use crate::parser::Params;
use std::fmt::Write;
use std::mem::swap;
use std::ops::Range;

/// As many as a VT420 has at 24 lines.
const MOST: usize = 6;

/// What the status line has for itself, as measured on a VT420.
const OWN: [Mode; 4] = [Mode::Origin, Mode::AutoWrap, Mode::CursorVisible, Mode::NationalSets];

/// What there is beside the screen that is written to.
#[derive(Default)]
pub(super) struct Aside {
    /// Those with something on them, the first, and the one that shows. Never the one that
    /// is written to.
    pages: [Option<Box<Page>>; MOST],
    /// Which one is written to, and which one shows.
    active: usize,
    shown: usize,
    /// The view does not go along when a program writes to another (DECPCCM).
    apart: bool,
    /// The page that the saved cursor was on.
    saved_on: usize,
    strip: Option<Box<Strip>>,
}

struct Page {
    screen: Screen,
    rows: Range<usize>,
    columns: Range<usize>,
}

/// The status line. While it is written to, it is the screen, and the screen waits here.
struct Strip {
    page: Page,
    modes: Modes,
    written_to: bool,
    /// The rows there are with this one.
    room: usize,
}

impl Page {
    /// Without scrollback, as what is on these is not output of the shell.
    fn new(size: Size) -> Self {
        Self { screen: Screen::new(size, 0), rows: 0..size.rows, columns: 0..size.columns }
    }

    fn is_blank(&self) -> bool {
        let Screen { grid, graphics, ruled, .. } = &self.screen;
        let size = grid.size();
        graphics.is_empty() && ruled.is_empty() && (self.rows.len(), self.columns.len()) == (size.rows, size.columns) && (0..size.rows).all(|r| grid.row(r).used() == 0 && !grid.row(r).stands_alone())
    }
}

impl Aside {
    /// Those that wait here, and whether each is the one with the scrollback.
    pub fn pages(&mut self) -> impl Iterator<Item = (&mut Screen, bool)> {
        self.pages.iter_mut().enumerate().filter_map(|(at, page)| Some((&mut page.as_deref_mut()?.screen, at == 0)))
    }

    pub fn screens(&mut self) -> impl Iterator<Item = &mut Screen> {
        let strip = self.strip.as_deref_mut().map(|s| &mut s.page.screen);
        self.pages.iter_mut().flatten().map(|p| &mut p.screen).chain(strip)
    }

    fn is_needed(&self) -> bool {
        self.active != 0 || self.shown != 0 || self.apart || self.saved_on != 0 || self.strip.is_some() || self.pages.iter().any(Option::is_some)
    }

    /// The screen, if it waits while the status line is written to.
    fn waiting(&self) -> Option<&Strip> {
        self.strip.as_deref().filter(|s| s.written_to)
    }
}

impl Screen {
    /// Takes over what a screen has once for all its pages.
    fn take_along(&mut self, from: &mut Self) {
        swap(&mut self.keyboard, &mut from.keyboard);
        swap(&mut self.shapes, &mut from.shapes);
        swap(&mut self.prompt_open, &mut from.prompt_open);
        swap(&mut self.redraws, &mut from.redraws);
    }
}

impl Machine {
    /// The one that is looked at.
    pub(super) fn view(&self) -> &Screen {
        let Some(aside) = &self.aside else { return &self.screen };
        let screen = aside.waiting().map_or(&self.screen, |s| &s.page.screen);
        match &aside.pages[aside.shown] {
            Some(page) if !self.on_alternate && aside.shown != aside.active => &page.screen,
            _ => screen,
        }
    }

    pub(super) fn view_mut(&mut self) -> &mut Screen {
        let Some(aside) = self.aside.as_deref_mut() else { return &mut self.screen };
        if !self.on_alternate && aside.shown != aside.active && let Some(page) = &mut aside.pages[aside.shown] {
            return &mut page.screen;
        }
        aside.strip.as_deref_mut().filter(|s| s.written_to).map_or(&mut self.screen, |s| &mut s.page.screen)
    }

    /// The status line, wherever it is, if there is one.
    pub(super) fn strip(&self) -> Option<&Screen> {
        let strip = self.aside.as_deref()?.strip.as_deref()?;
        Some(if strip.written_to { &self.screen } else { &strip.page.screen })
    }

    /// The first page, which has the scrollback.
    pub(super) fn first<'a>(&'a self) -> &'a Screen {
        let waiting = |aside: &'a Aside| aside.waiting().filter(|_| !self.on_alternate).map(|s| &s.page);
        self.aside.as_deref().and_then(|a| a.pages[0].as_deref().or_else(|| waiting(a))).map_or(self.primary(), |p| &p.screen)
    }

    pub(super) fn first_mut(&mut self) -> &mut Screen {
        let on_alternate = self.on_alternate;
        let Some(aside) = self.aside.as_deref_mut().filter(|a| a.pages[0].is_some() || !on_alternate && a.waiting().is_some()) else {
            return self.hidden.as_deref_mut().filter(|_| on_alternate).unwrap_or(&mut self.screen);
        };
        let strip = aside.strip.as_deref_mut().map(|s| &mut s.page);
        &mut aside.pages[0].as_deref_mut().or(strip).expect("it was there").screen
    }

    /// Whether something other than the scrollback and what follows it is looked at.
    pub(super) fn shows_another(&self) -> bool {
        self.on_alternate || self.aside.as_deref().is_some_and(|a| a.shown != 0)
    }

    /// The page that text goes to, from 0.
    pub(super) fn page(&self) -> usize {
        self.aside.as_deref().filter(|_| !self.on_alternate).map_or(0, |a| a.active)
    }

    pub(super) fn view_follows(&self) -> bool {
        !self.aside.as_deref().is_some_and(|a| a.apart)
    }

    /// DECPCCM
    pub(super) fn set_view_follows(&mut self, on: bool) {
        self.aside.get_or_insert_default().apart = !on;
        if on {
            self.show_active();
        }
        self.forget_aside();
    }

    fn show_active(&mut self) {
        let Some(aside) = &mut self.aside else { return };
        let before = std::mem::replace(&mut aside.shown, aside.active);
        if before == aside.active {
            return;
        }
        if before != 0 {
            aside.pages[before].take_if(|p| p.is_blank());
        }
        self.extras.clear();
    }

    fn forget_aside(&mut self) {
        self.aside.take_if(|a| !a.is_needed());
    }

    /// Writes to another page from now on, with the cursor where it was. The alternate screen
    /// has no others.
    pub(super) fn go_to_page(&mut self, number: usize) {
        if self.on_alternate {
            return;
        }
        let number = number.min(MOST - 1);
        if number == self.page() {
            return;
        }
        let writes_status = self.leave_status();
        let size = self.size();
        let aside = self.aside.get_or_insert_default();
        let mut page = aside.pages[number].take().unwrap_or_else(|| Box::new(Page::new(size)));
        let left = std::mem::replace(&mut aside.active, number);
        swap(&mut self.screen, &mut page.screen);
        swap(&mut self.rows, &mut page.rows);
        swap(&mut self.columns, &mut page.columns);
        self.screen.take_along(&mut page.screen);
        swap(&mut self.screen.saved, &mut page.screen.saved);
        self.screen.cursor = page.screen.cursor.clone();
        if left == 0 || left == aside.shown || !page.is_blank() {
            aside.pages[left] = Some(page);
        }
        self.joinable = false;
        let apart = aside.apart;
        self.stay_in_margins();
        self.look_for_large();
        if !apart {
            self.show_active();
        }
        self.forget_aside();
        if writes_status {
            self.enter_status();
        }
    }

    /// Goes back to the first page, and has no other.
    pub(super) fn drop_pages(&mut self) {
        self.leave_status();
        // The alternate screen may be in front of another one.
        if self.on_alternate && self.aside.as_deref().is_some_and(|a| a.active != 0) {
            self.swap_screens();
            self.go_to_page(0);
            self.swap_screens();
        }
        self.go_to_page(0);
        self.set_view_follows(true);
        if let Some(aside) = &mut self.aside {
            aside.saved_on = 0;
            let pages = std::mem::take(&mut aside.pages);
            self.let_go(pages);
        }
        self.forget_aside();
    }

    /// NP and PP
    pub(super) fn turn_pages(&mut self, by: isize) {
        if !self.on_alternate {
            self.go_to_page(self.page().saturating_add_signed(by));
            self.on_page(|machine| machine.move_to(0, 0));
        }
    }

    /// Does something on a page, which need not show, and comes back.
    pub(super) fn visit<T>(&mut self, number: usize, act: impl FnOnce(&mut Self) -> T) -> T {
        let back = self.page();
        if self.on_alternate || number.min(MOST - 1) == back || self.aside.as_deref().is_some_and(|a| a.waiting().is_some()) {
            return act(self);
        }
        let apart = std::mem::replace(&mut self.aside.get_or_insert_default().apart, true);
        self.go_to_page(number);
        let done = act(self);
        self.go_to_page(back);
        self.aside.get_or_insert_default().apart = apart;
        self.forget_aside();
        done
    }

    /// DECRQDE. Pages are as large as the view.
    pub(super) fn report_view(&mut self) {
        let size = self.view().grid.size();
        let page = self.aside.as_deref().filter(|_| !self.on_alternate).map_or(0, |a| a.shown);
        self.reply(format!("\x1b[{};{};1;1;{}\"w", size.rows, size.columns, page + 1));
    }

    /// DECCRA. Each corner is on a page of its own, and measured by the margins there.
    pub(super) fn copy_asked(&mut self, p: &Params) {
        let source = self.visit(p.count(4) - 1, |machine| {
            let (rows, columns) = machine.corners(p, 0);
            let grid = &machine.screen.grid;
            (!columns.is_empty()).then(|| (rows.map(|r| grid.row(r).clone()).collect::<Vec<_>>(), columns))
        });
        let to = Point { row: p.count(5) - 1, column: p.count(6) - 1 };
        if let Some((rows, columns)) = source.filter(|(rows, _)| !rows.is_empty()) {
            self.visit(p.count(7) - 1, |machine| machine.put_rectangle(&rows, columns, to));
        }
    }

    pub(super) fn note_saved_page(&mut self) {
        if let Some(aside) = self.aside.as_deref_mut().filter(|_| !self.on_alternate).filter(|a| a.waiting().is_none()) {
            aside.saved_on = aside.active;
            self.forget_aside();
        }
    }

    pub(super) fn go_to_saved_page(&mut self) {
        let on = self.aside.as_deref().filter(|a| a.waiting().is_none() && self.screen.saved.is_some()).map(|a| a.saved_on);
        on.into_iter().for_each(|page| self.go_to_page(page));
    }

    /// Takes the left and right margins away on whatever is not written to.
    pub(super) fn widen_margins(&mut self) {
        let columns = self.size().columns;
        if let Some(aside) = &mut self.aside {
            aside.pages.iter_mut().flatten().for_each(|p| p.columns = 0..columns);
            aside.strip.iter_mut().for_each(|s| s.page.columns = 0..columns);
        }
    }

    /// DECSSDT. The terminal has no status of its own to show, so there is that kind no more
    /// than none.
    pub(super) fn set_status_line(&mut self, kind: u16) {
        let there = self.has_status_line();
        // What is handed over writes to the line, and would do so on the screen if there were none.
        let may = self.takes_status_lines || self.printing_again;
        if kind > 2 || (kind == 2) == there || kind == 2 && !may {
            return;
        }
        self.leave_status();
        let Size { rows, columns } = self.size();
        let aside = self.aside.get_or_insert_default();
        let room = match aside.strip.take() {
            Some(strip) => strip.room,
            None => {
                let page = Page::new(Size { rows: 1, columns });
                aside.strip = Some(Box::new(Strip { page, modes: Modes::default(), written_to: false, room: rows }));
                rows
            }
        };
        self.forget_aside();
        self.resize(Size { rows: room, columns }, self.cell, None);
        self.events.push(Event::StatusLine);
    }

    /// Takes the line away if programs may not have one.
    pub(super) fn mind_status_line(&mut self) {
        if !self.takes_status_lines {
            self.set_status_line(0);
        }
    }

    /// Empties it, with its cursor at the beginning.
    pub(super) fn clear_status_line(&mut self) {
        if let Some(strip) = self.aside.as_deref_mut().and_then(|a| a.strip.as_deref_mut()) {
            let columns = strip.page.columns.end;
            strip.page = Page::new(Size { rows: 1, columns });
        }
    }

    pub(super) fn has_status_line(&self) -> bool {
        self.aside.as_deref().is_some_and(|a| a.strip.is_some())
    }

    pub(super) fn writes_status(&self) -> bool {
        self.aside.as_deref().is_some_and(|a| a.waiting().is_some())
    }

    /// DECSASD
    pub(super) fn select_display(&mut self, which: u16) {
        match which {
            0 => {
                self.leave_status();
            }
            1 => self.enter_status(),
            _ => {}
        }
    }

    /// Says whether it was written to.
    pub(super) fn leave_status(&mut self) -> bool {
        let left = self.writes_status();
        if left {
            self.swap_status();
        }
        left
    }

    pub(super) fn enter_status(&mut self) {
        if !self.writes_status() {
            self.swap_status();
        }
    }

    fn swap_status(&mut self) {
        let Some(strip) = self.aside.as_deref_mut().and_then(|a| a.strip.as_deref_mut()) else { return };
        strip.written_to = !strip.written_to;
        swap(&mut self.screen, &mut strip.page.screen);
        swap(&mut self.rows, &mut strip.page.rows);
        swap(&mut self.columns, &mut strip.page.columns);
        self.screen.take_along(&mut strip.page.screen);
        for mode in OWN {
            let other = strip.modes.get(mode);
            strip.modes.set(mode, self.modes.get(mode));
            self.modes.set(mode, other);
        }
        self.look_for_large();
        self.joinable = false;
    }

    /// Does what concerns the screen as a whole, even while the status line is written to.
    pub(super) fn on_page(&mut self, act: impl FnOnce(&mut Self)) {
        let writes_status = self.leave_status();
        act(self);
        if writes_status {
            self.enter_status();
        }
    }

    /// The rows that are left for the screen of all there are.
    pub(super) fn beside_status(&mut self, size: Size) -> Size {
        let Some(strip) = self.aside.as_deref_mut().and_then(|a| a.strip.as_deref_mut()) else { return size };
        strip.room = size.rows;
        Size { rows: size.rows.saturating_sub(1).max(1), ..size }
    }

    /// Has the others follow a new size of the screen.
    pub(super) fn settle_aside(&mut self) {
        let size = self.size();
        let Some(aside) = &mut self.aside else { return };
        for page in aside.pages.iter_mut().flatten() {
            (page.rows, page.columns) = (0..size.rows, 0..size.columns);
        }
        if let Some(strip) = &mut aside.strip {
            let Page { screen, columns, .. } = &mut strip.page;
            let mut saved = screen.saved.as_mut().map(|s| &mut s.0.point);
            screen.cursor.point = screen.grid.resize(Size { rows: 1, ..size }, screen.cursor.point, saved.take(), &mut [], false, None);
            screen.cursor.settle(size.columns);
            *columns = 0..size.columns;
        }
    }

    /// The other pages, the way to those that are written to and seen, and the saved cursor, for
    /// a terminal that is on the first page and has that one.
    pub(super) fn screens(&self) -> impl Iterator<Item = &Screen> {
        let aside = self.aside.as_deref();
        let pages = aside.into_iter().flat_map(|a| a.pages.iter().flatten().map(|p| &p.screen));
        let strip = aside.and_then(|a| a.strip.as_deref()).map(|s| &s.page.screen);
        std::iter::once(&self.screen).chain(self.hidden.as_deref()).chain(pages).chain(strip)
    }

    pub(super) fn pages_again(&self, out: &mut dyn Write) {
        let Some(aside) = &self.aside else { return self.first().saved_again(self.first().saved.as_ref(), out) };
        // The status line comes apart, before the text.
        let Aside { pages: _, active: _, shown: _, apart: _, saved_on: _, strip: _ } = &**aside;
        let page = |at: usize| if at == aside.active { Some(self.primary()) } else { aside.pages[at].as_deref().map(|p| &p.screen) };
        for at in 0..MOST {
            let Some(screen) = page(at) else { continue };
            if at > 0 {
                let _ = write!(out, "\x1b[{} P", at + 1);
                Cursor::default().again((0, 0), out);
                screen.again(Some(usize::MAX), out);
                screen.ruled_again(out);
            }
        }
        if let Some(saved) = &self.primary().saved {
            let _ = write!(out, "\x1b[{} P", aside.saved_on + 1);
            // Nothing is on a page that is not there, as little as in a new screen.
            page(aside.saved_on).unwrap_or(&Screen::new(self.size(), 0)).saved_again(Some(saved), out);
        }
        // Where the cursor was left there says which rows a lower screen keeps.
        let leave = |at: usize, margins: bool, out: &mut dyn Write| {
            let point = page(at).filter(|_| at != aside.active).map_or(Point::default(), |s| s.cursor.point);
            let _ = write!(out, "\x1b[{} P", at + 1);
            // Those of the page that is written to come with the modes.
            if let Some(Page { screen, rows, columns }) = aside.pages[at].as_deref().filter(|_| margins && at != aside.active) {
                margins_again(rows, columns, screen.grid.size(), out);
            }
            let _ = write!(out, "\x1b[{};{}H", point.row + 1, point.column + 1);
        };
        // The saved cursor came before the margins, as with origin mode it would be put within them.
        (0..MOST).filter(|&at| aside.pages[at].is_some()).for_each(|at| leave(at, true, out));
        if aside.apart {
            leave(aside.shown, false, out);
            out.push_str("\x1b[?64l");
        }
        let _ = write!(out, "\x1b[{} P", aside.active + 1);
    }

    /// The status line, for a terminal that has none.
    pub(super) fn status_again(&self, out: &mut dyn Write) {
        // How many rows there are is for whoever gives the next one its size.
        let Some(Strip { page, modes, written_to: _, room: _ }) = self.aside.as_deref().and_then(|a| a.strip.as_deref()) else { return };
        let Page { screen, rows, columns } = page;
        out.push_str("\x1b[2$~\x1b[1$}");
        screen.again(Some(usize::MAX), out);
        screen.saved_again(screen.saved.as_ref(), out);
        margins_again(rows, columns, screen.grid.size(), out);
        Self::set(&mut Modes::default(), *modes, Modes::of(&OWN), out);
        let from = if modes.get(Mode::Origin) { columns.start } else { 0 };
        screen.place_between(&screen.cursor, (0, from), None, columns, out);
        out.push_str("\x1b[0$}");
    }

    /// Has a terminal that got `status_again` write there, and go on after the last letter.
    pub(super) fn status_goes_on(&self, out: &mut dyn Write) {
        out.push_str("\x1b[1$}");
        if !self.left_out_again(out) && self.joinable {
            let from = if self.modes.get(Mode::Origin) { self.columns.start } else { 0 };
            self.screen.place(&self.screen.cursor, (0, from), Some(self.modes.get(Mode::Insert)), out);
        }
    }

    /// How a mode is for whoever looks at the screen and types.
    pub(super) fn mode_shown(&self, mode: Mode) -> bool {
        let Some(aside) = &self.aside else { return self.modes.get(mode) };
        let modes = aside.waiting().filter(|_| OWN.contains(&mode)).map_or(&self.modes, |s| &s.modes);
        let hidden = mode == Mode::CursorVisible && !self.on_alternate && aside.shown != aside.active;
        !hidden && modes.get(mode)
    }
}

/// Those that are not the whole screen. The mode for left and right ones stays set, as it is
/// wherever there are some.
fn margins_again(rows: &Range<usize>, columns: &Range<usize>, size: Size, out: &mut dyn Write) {
    if *rows != (0..size.rows) {
        let _ = write!(out, "\x1b[{};{}r", rows.start + 1, rows.end);
    }
    if *columns != (0..size.columns) {
        let _ = write!(out, "\x1b[?69h\x1b[{};{}s", columns.start + 1, columns.end);
    }
}

impl Terminal {
    /// The row below the screen that a program writes to beside it, if it asked for one and
    /// there is room. It is one of the rows that the terminal was given.
    pub fn status_line(&self) -> Option<&Grid> {
        let state = &self.state;
        let strip = state.aside.as_deref()?.strip.as_deref().filter(|s| s.room > 1)?;
        Some(if strip.written_to { &state.screen.grid } else { &strip.page.screen.grid })
    }

    /// The column of the cursor in the status line, while a program writes there.
    pub fn status_cursor(&self) -> Option<usize> {
        let state = &self.state;
        (self.status_line().is_some() && state.writes_status() && state.modes.get(Mode::CursorVisible)).then_some(state.screen.cursor.point.column)
    }
}
