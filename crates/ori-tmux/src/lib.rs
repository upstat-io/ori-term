//! tmux in control mode: its windows and panes, over the line that `tmux -CC` was started on.
//!
//! [`Talk`] has no input or output of its own. It takes the bytes that came and says what they
//! mean, and it holds the lines that are to be sent. Whatever comes may be made up by a program
//! that only prints, so nothing of it is ever sent back: lines are made of fixed words, of
//! numbers, and of what the person typed.

#![forbid(unsafe_code)]

mod command;
mod layout;
mod lines;
mod link;
mod notes;
mod pane;
mod talk;

pub use command::{Arrangement, Side, Turn};
pub use layout::{Cell, Float, Shape};
pub use link::Link;
pub use talk::{Hear, News, Talk, Window};
