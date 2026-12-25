//! What programs in tmux and screen send that no other terminal knew, and the way to what tmux
//! says when it leaves showing its windows to us.

use super::{Machine, Terminal};
use crate::mode::Mode;

/// The mode in which the cursor is as usual, and very visible without it.
pub(super) const CALM: u16 = 34;

impl Terminal {
    /// Whether somebody takes over once tmux begins to speak of its windows. Without anyone
    /// its words are dropped.
    pub fn hand_over(&mut self, on: bool) {
        self.parser.hands_over = on;
    }

    /// Whether that has begun with the bytes that were taken last. Those after it are not
    /// for this terminal until the talk is over.
    pub fn take_handed_over(&mut self) -> bool {
        self.parser.take_handed_over()
    }
}

impl Machine {
    /// Very visible is blinking. Programs send that all is as usual without having changed it,
    /// so nothing comes of it then.
    #[cold]
    pub(super) fn calm_cursor(&mut self, on: bool) {
        if !on {
            self.calm.get_or_insert(self.modes.get(Mode::CursorBlink));
            self.modes.set(Mode::CursorBlink, true);
        } else if let Some(blinked) = self.calm.take() {
            self.modes.set(Mode::CursorBlink, blinked);
        }
    }
}
