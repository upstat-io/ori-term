//! How windows and the daemon reach each other on Linux and macOS: by a socket, over which a
//! terminal travels itself.

pub use crate::note::Note;

use anyhow::{Context, Result, bail};
use ori_pty::{Size, Terminal, Variables};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags, recvmsg, sendmsg};
use std::ffi::{OsStr, OsString};
use std::io::{IoSlice, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

pub type Line = UnixStream;

/// A window has the terminal itself, with all that it can be told.
pub const FETCHES: bool = false;

/// A program draws anew only if its size differs when it looks. Two sizes told at once are one
/// signal to it, so it is given another one as soon as its window has died, and its own when the
/// next one is there. Gives the size it has until then.
pub fn set_aside(terminal: &Terminal, size: Size) -> Result<Size> {
    let other = Size { rows: size.rows.saturating_add(1), ..size };
    terminal.resize(other)?;
    Ok(other)
}

/// What was printed since a window died, for the next one.
pub fn after_a_death(screen: &mut ori_vt::Terminal, most: usize) -> Vec<u8> {
    screen.again(most)
}

/// Whoever reaches the daemon can type into every shell, so the folder of its socket is
/// this user's alone.
pub fn private(socket: &Path) -> Result<()> {
    let folder = socket.parent().context("the socket has no folder")?;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    let known = std::fs::symlink_metadata(folder)?;
    if !known.is_dir() || known.uid() != rustix::process::getuid().as_raw() || known.mode() & 0o077 != 0 {
        bail!("{} is open to others", folder.display());
    }
    Ok(())
}

pub fn connect(socket: &Path) -> Result<Line> {
    Ok(UnixStream::connect(socket)?)
}

/// Whether the process that called is this person's, before anything of it is read.
pub fn may_come(_line: &Line) -> bool {
    #[cfg(target_os = "linux")]
    return rustix::net::sockopt::socket_peercred(_line).is_ok_and(|who| who.uid == rustix::process::getuid());
    #[cfg(not(target_os = "linux"))]
    true
}

/// The same once something was read, where that is needed to know.
pub fn may_ask(_: &Line) -> bool {
    true
}

pub struct Listener {
    path: PathBuf,
    listener: UnixListener,
    woken: UnixStream,
}

/// Has the one who waits for windows look whether anything is left to do.
pub struct Waker(UnixStream);

impl Waker {
    pub fn wake(&self) {
        let _ = (&self.0).write(&[0]);
    }
}

impl Listener {
    pub fn bind(path: &Path) -> Result<(Self, Waker)> {
        // Who starts this has found nobody there.
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path).with_context(|| format!("listening at {}", path.display()))?;
        let (waker, woken) = UnixStream::pair()?;
        woken.set_nonblocking(true)?;
        listener.set_nonblocking(true)?;
        Ok((Self { path: path.into(), listener, woken }, Waker(waker)))
    }

    /// The next that comes. None if it was woken instead, or if they did not stay.
    pub fn next(&self) -> Result<Option<Line>> {
        let mut both = [PollFd::new(&self.listener, PollFlags::IN), PollFd::new(&self.woken, PollFlags::IN)];
        rustix::io::retry_on_intr(|| poll(&mut both, None))?;
        while (&self.woken).read(&mut [0; 64]).is_ok_and(|n| n > 0) {}
        // With too many files open it is tried again after the next that happens.
        let Ok((line, _)) = self.listener.accept() else { return Ok(None) };
        line.set_nonblocking(false)?;
        Ok(Some(line))
    }

    /// Nobody finds it from here on.
    pub fn end(self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Sends a message. What is handed over goes with its first part, and what is left without.
pub fn put(line: &Line, frame: &[u8], handed: Option<&(Terminal, Note)>) -> Result<()> {
    let handed = handed.map(|(terminal, note)| [terminal.as_fd(), note.as_fd()]);
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if let Some(handed) = &handed {
        control.push(SendAncillaryMessage::ScmRights(handed));
    }
    let sent = rustix::io::retry_on_intr(|| sendmsg(line, &[IoSlice::new(frame)], &mut control, SendFlags::empty()))?;
    (&mut &*line).write_all(&frame[sent..])?;
    Ok(())
}

/// Reads how a message begins, with what was handed over. `None` once the other side has left.
pub fn head(line: &Line, begin: &mut [u8]) -> Result<Option<Option<(Terminal, Note)>>> {
    // Elsewhere, as on a Mac, it can only be set after. A shell closes what is not its own, but
    // another program that a window starts in between, such as a player of sounds, keeps the
    // terminal open until it ends.
    #[cfg(target_os = "linux")]
    const FLAGS: RecvFlags = RecvFlags::CMSG_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    const FLAGS: RecvFlags = RecvFlags::empty();
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(2))];
    let mut control = RecvAncillaryBuffer::new(&mut space);
    let got = rustix::io::retry_on_intr(|| recvmsg(line.as_fd(), &mut [IoSliceMut::new(begin)], &mut control, FLAGS))?.bytes;
    if got == 0 {
        return Ok(None);
    }
    let handed: Vec<OwnedFd> = control.drain().filter_map(|m| if let RecvAncillaryMessage::ScmRights(all) = m { Some(all) } else { None }).flatten().collect();
    #[cfg(not(target_os = "linux"))]
    for one in &handed {
        rustix::io::fcntl_setfd(one, rustix::io::FdFlags::CLOEXEC)?;
    }
    (&mut &*line).read_exact(&mut begin[got..])?;
    let mut handed = handed.into_iter();
    Ok(Some(handed.next().zip(handed.next()).map(|(terminal, note)| (terminal.into(), note.into()))))
}

pub fn note(folder: &Path, number: u64) -> Result<Note> {
    Note::new(folder, number)
}

/// The variables of this process, for a shell that it asks for.
pub fn variables() -> Variables {
    std::env::vars_os().collect()
}

/// A variable or its name, which need not be text, as it goes over the line.
pub fn bytes(word: &OsStr) -> Vec<u8> {
    word.as_bytes().to_vec()
}

pub fn word(bytes: &[u8]) -> OsString {
    OsStr::from_bytes(bytes).into()
}

pub fn spawn(mut command: Command) -> std::io::Result<Child> {
    command.spawn()
}

/// Leaves the terminal and the folder this process was started in.
pub fn leave() -> Result<()> {
    rustix::process::setsid().context("leaving the terminal")?;
    Ok(std::env::set_current_dir("/")?)
}

/// Nothing is left to do: a terminal ends with its last copy.
pub fn until_closed() {}

/// Lets go of whoever waits for what this process prints.
pub fn hush() -> Result<()> {
    let nothing = std::fs::File::options().read(true).write(true).open("/dev/null")?;
    rustix::stdio::dup2_stdin(&nothing)?;
    rustix::stdio::dup2_stdout(&nothing)?;
    Ok(rustix::stdio::dup2_stderr(&nothing)?)
}
