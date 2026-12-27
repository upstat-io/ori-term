//! Modes: setting, resetting, saving and asking for them.

use super::{Event, Machine, Wish, multiplexers};
use crate::cell::LineSize;
use crate::grid::Size;
use crate::mode::{Mode, Modes, Space};
use crate::parser::Params;

/// What is set and told like a mode, but is something that the terminal does and nowhere kept as
/// one.
#[derive(Clone, Copy)]
enum Switch {
    /// To the other screen and back. Some clear it, and one brings back the cursor.
    Screen { clears: bool, with_cursor: bool },
    Cursor,
    /// Whether the page that is written to is the one on show.
    View,
}

impl Switch {
    fn find(space: Space, number: u16) -> Option<Self> {
        Some(match (space, number) {
            (Space::Dec, 47) => Self::Screen { clears: false, with_cursor: false },
            (Space::Dec, 1047) => Self::Screen { clears: true, with_cursor: false },
            (Space::Dec, 1049) => Self::Screen { clears: true, with_cursor: true },
            (Space::Dec, 1048) => Self::Cursor,
            (Space::Dec, 64) => Self::View,
            _ => return None,
        })
    }
}

impl Machine {
    fn switch(&mut self, switch: Switch, on: bool) {
        match switch {
            Switch::Screen { .. } if on == self.on_alternate || !self.modes.get(Mode::AllowAlternate) => {}
            Switch::Screen { clears, with_cursor } => {
                if with_cursor && on {
                    self.save_cursor();
                }
                self.use_alternate(on, clears);
                if with_cursor && !on {
                    self.restore_cursor();
                }
            }
            Switch::Cursor if on => self.save_cursor(),
            Switch::Cursor => self.restore_cursor(),
            Switch::View => self.set_view_follows(on),
        }
    }

    fn is_on(&self, switch: Switch) -> bool {
        match switch {
            Switch::Screen { .. } => self.on_alternate,
            Switch::Cursor => self.screen().saved.is_some(),
            Switch::View => self.view_follows(),
        }
    }

    pub(super) fn set_mode(&mut self, space: Space, number: u16, on: bool) {
        // The modes first, as they come far more often.
        let Some(mode) = Mode::find(space, number) else {
            if let Some(switch) = Switch::find(space, number) {
                // The status line has a cursor of its own, and all else is of the page beside it.
                if self.writes_status() && !matches!(switch, Switch::Cursor) {
                    self.on_page(|machine| machine.switch(switch, on));
                } else {
                    self.switch(switch, on);
                }
            } else if (space, number) == (Space::Ansi, multiplexers::CALM) {
                self.calm_cursor(on);
            }
            return;
        };
        if self.writes_status() && matches!(mode, Mode::Columns132 | Mode::AllowAlternate | Mode::ResizeReports) {
            return self.on_page(|machine| machine.set_mode(space, number, on));
        }
        if mode == Mode::Columns132 && !self.modes.get(Mode::AllowColumns132) {
            return;
        }
        if on && Modes::ENCODING.get(mode) {
            self.modes.note(Modes::ENCODING, false);
        }
        if Modes::TRACKING.get(mode) {
            self.stop_mouse();
            if on {
                self.locator.stop();
            }
        }
        self.modes.set(mode, on);
        match mode {
            Mode::Origin => self.move_to(0, 0),
            Mode::CursorBlink => self.calm = None,
            Mode::VisibilityReports if on => self.report_visibility(),
            // A line that is half as long has no place for them.
            Mode::LeftRightMargins if on && !self.printing_again => {
                for screen in self.screens_mut().filter(|s| s.grid.has_large()) {
                    (0..screen.grid.size().rows).for_each(|row| screen.grid.size_line(row, LineSize::Ordinary));
                }
                self.look_for_large();
            }
            Mode::LeftRightMargins if !on => {
                self.columns = 0..self.size().columns;
                self.widen_margins();
            }
            Mode::Columns132 => {
                let size = self.size();
                self.rows = 0..size.rows;
                self.columns = 0..size.columns;
                if !self.modes.get(Mode::KeepScreen) {
                    self.erase_rows(0..size.rows);
                    self.erase_all_ruled();
                    self.clear_status_line();
                }
                self.move_to(0, 0);
                self.events.push(Event::Wish(Wish::Cells(Size { rows: size.rows, columns: if on { 132 } else { 80 } })));
            }
            Mode::AllowAlternate if !on => self.use_alternate(false, false),
            Mode::Arranged | Mode::DirectionGuessed | Mode::FramesTurn => self.direct(),
            Mode::ResizeReports if on => self.report_size(),
            _ => {}
        }
    }

    pub(super) fn stop_mouse(&mut self) {
        self.modes.note(Modes::TRACKING, false);
    }

    /// XTSAVE
    pub(super) fn save_modes(&mut self, p: &Params) {
        if p.is_empty() {
            self.saved_modes = self.modes.plain();
            self.saved_modes.set_alternate(self.on_alternate);
        }
        for number in p.groups().filter_map(|g| g[0]) {
            if let Some(mode) = Mode::find(Space::Dec, number) {
                self.saved_modes.set(mode, self.modes.get(mode));
            } else if let Some(Switch::Screen { .. }) = Switch::find(Space::Dec, number) {
                self.saved_modes.set_alternate(self.on_alternate);
            }
        }
    }

    /// XTRESTORE
    pub(super) fn restore_modes(&mut self, p: &Params) {
        if p.is_empty() {
            self.restore_all_modes();
        }
        for number in p.groups().filter_map(|g| g[0]) {
            if let Some(Switch::Screen { .. }) = Switch::find(Space::Dec, number)
                && self.saved_modes.alternate() != self.on_alternate
            {
                self.set_mode(Space::Dec, number, self.saved_modes.alternate());
            }
            // Setting a mode can act on its own or on others, as the
            // mouse modes do, so one that is right already stays.
            if let Some(mode) = Mode::find(Space::Dec, number).filter(|&m| self.saved_modes.get(m) != self.modes.get(m)) {
                self.set_mode(Space::Dec, number, self.saved_modes.get(mode));
            }
        }
    }

    /// Kitty's: all that were saved, but nothing on the screen changes, and nothing is sent.
    #[cold]
    fn restore_all_modes(&mut self) {
        for &(mode, space, number, _) in Mode::ALL {
            let on = self.saved_modes.get(mode);
            match mode {
                _ if on == self.modes.get(mode) => {}
                Mode::Columns132 | Mode::LeftRightMargins | Mode::AllowAlternate => {}
                Mode::Origin | Mode::ResizeReports => self.modes.set(mode, on),
                _ => self.set_mode(space, number, on),
            }
        }
    }

    /// DECRQM
    pub(super) fn report_mode(&mut self, space: Space, number: u16) {
        let on = match Switch::find(space, number) {
            Some(switch) => Some(self.is_on(switch)),
            None => Mode::find(space, number).map(|m| self.modes.get(m)),
        };
        let state = match (on, Mode::fixed(space, number)) {
            (Some(true), _) => 1,
            (Some(false), _) => 2,
            (None, Some(true)) => 3,
            (None, Some(false)) => 4,
            (None, None) => 0,
        };
        let prefix = if space == Space::Dec { "?" } else { "" };
        self.reply(format!("\x1b[{prefix}{number};{state}$y"));
    }
}
