//! Which way lines run, as programs say it.

use super::again::Out;
use super::{Machine, Terminal};
use crate::bidi::Path;
use crate::mode::{Mode, Modes};
use std::fmt::Write;

impl Machine {
    /// SCP and SPD: from now on, and for the line that the cursor is in.
    pub(super) fn turn(&mut self, leftwards: bool) {
        self.path.leftwards = leftwards;
        self.direct();
    }

    /// Takes up what the modes say of it.
    pub(super) fn direct(&mut self) {
        let on = |mode| self.modes.get(mode);
        self.path = Path { leftwards: self.path.leftwards, explicit: !on(Mode::Arranged), guessed: on(Mode::DirectionGuessed), mirrored: on(Mode::FramesTurn) };
        self.modes.note(Modes::TURNED, self.path != Path::default());
        let (path, again) = (self.path, self.printing_again);
        let screen = self.screen();
        let row = screen.grid.line_start(screen.cursor.point.row);
        // What is set after all lines were written down says nothing of the last of them.
        if again && screen.grid.row(row).used() > 0 {
            return;
        }
        self.give_path(row, path);
    }

    /// Gives a row that begins a line the direction that is in force.
    pub(super) fn give_path(&mut self, row: usize, path: Path) {
        let grid = &mut self.screen_mut().grid;
        if grid.row(row).path != path {
            grid.directed = true;
            grid.row_mut(row).path = path;
        }
    }
}

/// What brings one direction into force after another.
pub(super) fn change(from: Path, to: Path, out: &mut dyn Write) {
    let mut mode = |was: bool, on: bool, what: &str| {
        if was != on {
            let _ = write!(out, "\x1b[{what}{}", if on { 'h' } else { 'l' });
        }
    };
    mode(!from.explicit, !to.explicit, "8");
    mode(from.guessed, to.guessed, "?2501");
    mode(from.mirrored, to.mirrored, "?2500");
    if from.leftwards != to.leftwards {
        out.push_str(if to.leftwards { "\x1b[2 k" } else { "\x1b[1 k" });
    }
}

impl Terminal {
    /// Whether the keys for left and right change places, as the line that the cursor is in
    /// runs from right to left.
    pub fn turns_arrows(&self) -> bool {
        let screen = self.state.view();
        screen.grid.directed && self.state.modes.get(Mode::ArrowsTurn) && {
            let row = screen.grid.row(screen.grid.line_start(screen.cursor.point.row));
            row.path.runs_leftwards(row.cells().iter().map(|c| c.ch))
        }
    }
}
