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

pub use client::{Daemon, Older};
pub use server::{run, serve};
pub use views::Counts;
pub use wire::{Listed, PROTOCOL, ShellId};

use anyhow::Result;
use std::path::Path;
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
use windows as system;

/// Held by a window that looks for the daemon or starts it, and by the daemon while it
/// ends, so that neither happens during the other.
fn gate(socket: &Path) -> Result<std::fs::File> {
    Ok(std::fs::File::options().create(true).read(true).append(true).open(socket.with_extension("lock"))?)
}
