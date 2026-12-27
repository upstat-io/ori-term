//! The daemon that starts every shell and owns it, and the way to it.
//!
//! Windows are its clients. They ask for a shell and get its terminal itself, which they
//! read and write as if it were their own (on Windows its two ends, as the rest cannot be given); what a shell prints never passes through here.
//! While a window has a shell, the daemon only sleeps. When the window is gone, however it
//! went, the daemon reads on in its place, or programs would wait for somebody who does.
//!
//! It knows nothing of settings, scripts, fonts or the GPU.

#![forbid(unsafe_code)]

mod client;
mod ends;
pub mod far;
#[cfg(unix)]
mod note;
mod server;
mod shared;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
#[cfg(unix)]
mod view;
mod views;
mod wire;

pub use client::{Daemon, Older, Silent};
pub use server::{run, serve};
pub use views::Counts;
pub use wire::{Listed, PROTOCOL, ShellId};

use anyhow::Result;
use ori_vt::Terminal;
use std::path::Path;
use std::time::Duration;
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
use windows as system;

/// The lines above the screen that a terminal holds if nobody says how many.
pub const LINES: usize = 10_000;

/// The most that one message brings, in bytes. More goes in parts, to those that take them.
const PART: usize = 16 << 20;

/// The longest that is made of a terminal for somebody else, which has to fit into the memory of
/// both. A million lines of many colours are half of that.
pub const WHOLE: usize = 256 << 20;

/// How long a window waits for a daemon that lives and says nothing. It bounds something broken: on
/// a machine with three times the work it can do, the longest answer of thousands took a tenth of a
/// second.
const PATIENCE: Duration = Duration::from_secs(5);

/// The same for all that a terminal holds, which is written down only when it is asked for. For a
/// million lines on such a machine that took six seconds.
const LONG_PATIENCE: Duration = Duration::from_secs(60);

/// So many bytes of a state a daemon reads in a second at the least, before it answers what is
/// asked next. On such a machine it was ten times as many.
const PACE: u64 = 4 << 20;

/// All that a terminal holds as `write` makes it, or as many of its last lines as are not longer
/// than `longest`. `write` is told how many.
pub fn fitting(terminal: &mut Terminal, longest: usize, write: impl Fn(&mut Terminal, usize) -> Vec<u8>) -> Vec<u8> {
    // Lines that still wait for that are not counted as held.
    while terminal.rewrap_more(usize::MAX) {}
    let mut lines = terminal.grid().scrollback() + terminal.grid().size().rows;
    // What millions of them come to is found out from a few, and not by writing all. The usual
    // number is written once.
    let mut most = if lines <= 2 * LINES { lines } else { LINES };
    loop {
        let written = write(terminal, most);
        let fits = written.len() <= longest;
        if fits && most == lines || most == 0 {
            return written;
        }
        let fit = (most as u64 * longest as u64 / written.len().max(1) as u64) as usize;
        // The next are not as long as these to the letter.
        lines = if fits { lines.min(fit) } else { fit * 9 / 10 };
        most = lines;
    }
}

/// The longest for one that takes parts, or does not.
fn longest(parts: bool) -> usize {
    if parts { WHOLE } else { PART }
}

/// Bytes that bring another terminal into the state of this one, for one that takes `parts` or
/// does not.
pub fn state_of(terminal: &mut Terminal, parts: bool) -> Vec<u8> {
    fitting(terminal, longest(parts), Terminal::again)
}

/// Held by a window that looks for the daemon or starts it, and by the daemon while it
/// ends, so that neither happens during the other.
fn gate(socket: &Path) -> Result<std::fs::File> {
    Ok(std::fs::File::options().create(true).read(true).append(true).open(socket.with_extension("lock"))?)
}
