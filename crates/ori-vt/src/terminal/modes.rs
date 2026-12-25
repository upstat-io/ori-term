//! Modes: setting, resetting, saving and asking for them.

use super::{Event, Machine, Wish, multiplexers};
use crate::cell::LineSize;
use crate::grid::Size;
use crate::mode::{Mode, Modes, Space};
use crate::parser::Params;

impl Machine {
    pub(super) fn set_mode(&mut self, space: Space, number: u16, on: bool) {
        const OF_SCREEN: [u16; 7] = [3, 47, 64, 1046, 1047, 1049, 2048];
        if space == Space::Dec && self.writes_status() && OF_SCREEN.contains(&number) {
            return self.on_page(|machine| machine.set_mode(space, number, on));
        }
        // Screen switches are actions, not stored modes.
        if space == Space::Dec {
            match number {
                47 | 1047 | 1049 if !self.modes.get(Mode::AllowAlternate) => return,
                47 | 1047 => return self.use_alternate(on, number == 1047),
                1048 if on => return self.save_cursor(),
                1048 => return self.restore_cursor(),
                1049 if on => {
                    if !self.on_alternate {
                        self.save_cursor();
                        self.use_alternate(true, true);
                    }
                    return;
                }
                1049 => {
                    if self.on_alternate {
                        self.use_alternate(false, true);
                        self.restore_cursor();
                    }
                    return;
                }
                64 => return self.set_view_follows(on),
                _ => {}
            }
        }
        let Some(mode) = Mode::find(space, number) else {
            if (space, number) == (Space::Ansi, multiplexers::CALM) {
                self.calm_cursor(on);
            }
            return;
        };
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
            match Mode::find(Space::Dec, number) {
                Some(mode) => self.saved_modes.set(mode, self.modes.get(mode)),
                None if matches!(number, 47 | 1047 | 1049) => self.saved_modes.set_alternate(self.on_alternate),
                None => {}
            }
        }
    }

    /// XTRESTORE
    pub(super) fn restore_modes(&mut self, p: &Params) {
        if p.is_empty() {
            self.restore_all_modes();
        }
        for number in p.groups().filter_map(|g| g[0]) {
            if matches!(number, 47 | 1047 | 1049) && self.saved_modes.alternate() != self.on_alternate {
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
        let on = match (space, number) {
            (Space::Dec, 47 | 1047 | 1049) => Some(self.on_alternate),
            (Space::Dec, 64) => Some(self.view_follows()),
            (Space::Dec, 1048) => Some(self.screen().saved.is_some()),
            _ => Mode::find(space, number).map(|m| self.modes.get(m)),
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
