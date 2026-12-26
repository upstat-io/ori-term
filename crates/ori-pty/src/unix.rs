//! Terminals of Linux and macOS.

pub mod peer;
mod start;

pub use start::{Command, First};
#[cfg(target_os = "macos")]
pub use start::{as_before, open_more};

use crate::{Master, Size, To, Writer, line};
use anyhow::Result;
use rustix::termios::{Winsize, tcgetpgrp, tcgetwinsize, tcsetwinsize};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;

/// What keeps the terminal open besides its master. The system tells the processes in it
/// once nobody holds our end any more.
pub struct Hold(#[allow(dead_code)] line::Open);

impl Hold {
    pub fn let_go(&mut self) {}
}

/// Our end of a terminal, open once for all that share it here. Any process may have a copy, and what runs there is told that its
/// window is gone when the last is closed.
#[derive(Debug)]
pub struct Terminal(Arc<OwnedFd>);

/// Starts a program on a new one.
pub fn start(command: Command, size: Size) -> Result<(First, Terminal)> {
    let (first, ours) = command.start(size)?;
    Ok((first, ours.into()))
}

fn told(size: Size) -> Winsize {
    Winsize { ws_row: size.rows, ws_col: size.columns, ws_xpixel: size.width, ws_ypixel: size.height }
}

impl Terminal {
    pub fn copy(&self) -> Result<Self> {
        Ok(Self(self.0.clone()))
    }

    pub fn resize(&self, size: Size) -> Result<()> {
        Ok(tcsetwinsize(&self.0, told(size))?)
    }

    /// The size that its programs are told.
    pub fn size(&self) -> Result<Size> {
        let now = tcgetwinsize(&self.0)?;
        Ok(Size { rows: now.ws_row, columns: now.ws_col, width: now.ws_xpixel, height: now.ws_ypixel })
    }

    pub fn foreground(&self, _: Option<u32>) -> Option<u32> {
        Some(tcgetpgrp(&self.0).ok()?.as_raw_nonzero().get() as u32)
    }
}

impl AsFd for Terminal {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// A new one, or one that another process handed over.
impl From<OwnedFd> for Terminal {
    fn from(handed: OwnedFd) -> Self {
        Self(Arc::new(handed))
    }
}

pub type Ends = (Hold, line::End, Writer);

/// The ends to read from and to write to.
pub fn ends(terminal: &Terminal) -> Result<Ends> {
    let (open, reader, typing) = line::open(&terminal.0)?;
    Ok((Hold(open), reader, Writer(To::Line(typing))))
}

pub fn open(terminal: &Terminal, _: &First) -> Result<Ends> {
    ends(terminal)
}

/// The output ends by itself, after what programs left behind still print.
pub struct Ended;

impl Ended {
    pub fn of(_: &Master) -> Self {
        Self
    }

    pub fn told(self) {}
}

/// The person's shell, started as a login shell.
pub fn usual() -> Command {
    Command::shell()
}

/// The shell that runs where no program is named.
pub fn shell() -> std::ffi::OsString {
    Command::shell().get_shell()
}
