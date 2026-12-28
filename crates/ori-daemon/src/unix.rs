//! How windows and the daemon reach each other on Linux and macOS: by a socket, over which a
//! terminal travels itself.

pub use crate::note::Note;

use anyhow::{Context, Result, bail};
use ori_pty::peer::Spare;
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
pub fn may_come(line: &Line) -> bool {
    ori_pty::peer::is_ours(line)
}

/// The same once something was read, where that is needed to know.
pub fn may_ask(_: &Line) -> bool {
    true
}

pub struct Listener {
    path: PathBuf,
    listener: UnixListener,
    spare: Spare,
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
        Ok((Self { path: path.into(), listener, spare: Spare::new(), woken }, Waker(waker)))
    }

    /// The next that comes. None if it was woken instead, or if they did not stay.
    pub fn next(&self) -> Result<Option<Line>> {
        let mut both = [PollFd::new(&self.listener, PollFlags::IN), PollFd::new(&self.woken, PollFlags::IN)];
        rustix::io::retry_on_intr(|| poll(&mut both, None))?;
        while (&self.woken).read(&mut [0; 64]).is_ok_and(|n| n > 0) {}
        let Ok(line) = self.spare.accept(&self.listener) else { return Ok(None) };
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
    let mut send = || rustix::io::retry_on_intr(|| sendmsg(line, &[IoSlice::new(frame)], &mut control, SendFlags::empty()));
    let mut sent = send();
    if cfg!(target_os = "macos") && handed.is_some() && sent == Err(rustix::io::Errno::MSGSIZE) {
        // It does not wait with what is handed over while the other side has much to read, and
        // says that it is too long. Once the line takes anything again, there is room for it.
        rustix::io::retry_on_intr(|| poll(&mut [PollFd::new(line, PollFlags::OUT)], None))?;
        sent = send();
    }
    let sent = sent?;
    (&mut &*line).write_all(&frame[sent..])?;
    Ok(())
}

/// Does `read`, and waits for what it reads. All who wait for something on a line do it here.
#[cfg(not(target_os = "macos"))]
fn once_there<T>(_: &Line, mut read: impl FnMut(RecvFlags) -> rustix::io::Result<T>) -> rustix::io::Result<T> {
    rustix::io::retry_on_intr(|| read(RecvFlags::empty()))
}

/// The same on a Mac, which does not always wake one who begins to read a line just as it is shut.
/// One who waits by `poll` it does wake. That knows nothing of the time limit of the line.
#[cfg(target_os = "macos")]
fn once_there<T>(line: &Line, mut read: impl FnMut(RecvFlags) -> rustix::io::Result<T>) -> rustix::io::Result<T> {
    use rustix::io::Errno;
    use std::time::Instant;
    let mut until = None;
    loop {
        // Tried first, as with much to read there is nothing to wait for.
        match read(RecvFlags::DONTWAIT) {
            Err(Errno::AGAIN) => {}
            Err(Errno::INTR) => continue,
            done => return done,
        }
        if until.is_none() {
            let limit = rustix::net::sockopt::socket_timeout(line, rustix::net::sockopt::Timeout::Recv)?;
            until = Some(limit.map(|limit| Instant::now() + limit));
        }
        let left = until.flatten().map(|until| until.saturating_duration_since(Instant::now()));
        let left = left.map(|left| left.try_into().map_err(|_| Errno::INVAL)).transpose()?;
        match poll(&mut [PollFd::new(line, PollFlags::IN)], left.as_ref()) {
            // As a read says it that has waited for so long.
            Ok(0) => return Err(Errno::AGAIN),
            Ok(_) | Err(Errno::INTR) => {}
            Err(why) => return Err(why),
        }
    }
}

/// What reads the rest of a message.
#[cfg(not(target_os = "macos"))]
pub fn reading(line: &Line) -> &Line {
    line
}

#[cfg(target_os = "macos")]
pub fn reading(line: &Line) -> Reading<'_> {
    Reading(line)
}

#[cfg(target_os = "macos")]
pub struct Reading<'a>(&'a Line);

#[cfg(target_os = "macos")]
impl Read for Reading<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        Ok(once_there(self.0, |flags| rustix::net::recv(self.0, &mut *into, flags))?.1)
    }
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
    let got = once_there(line, |flags| recvmsg(line.as_fd(), &mut [IoSliceMut::new(begin)], &mut control, FLAGS | flags))?.bytes;
    if got == 0 {
        return Ok(None);
    }
    let handed: Vec<OwnedFd> = control.drain().filter_map(|m| if let RecvAncillaryMessage::ScmRights(all) = m { Some(all) } else { None }).flatten().collect();
    #[cfg(not(target_os = "linux"))]
    for one in &handed {
        rustix::io::fcntl_setfd(one, rustix::io::FdFlags::CLOEXEC)?;
    }
    let mut from = reading(line);
    from.read_exact(&mut begin[got..])?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::is_late;
    use crate::wire::{Tell, receive};
    use std::net::Shutdown;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    /// A bound on a broken test, not a wait: all that is waited for is told.
    const LIMIT: Duration = Duration::from_secs(60);
    const TURNS: usize = 40_000;

    /// Two lengths, of which the first promises more than ever comes.
    const PROMISE: [u8; 8] = [9, 0, 0, 0, 0, 0, 0, 0];

    /// The line stays open on both sides, so nothing else wakes who reads.
    #[test]
    fn whoever_begins_to_read_just_as_a_line_is_shut_hears_of_it() {
        let (begun, (gives, given), (tells, told)) = (Arc::new(AtomicUsize::new(0)), channel::<Line>(), channel());
        let begins = begun.clone();
        std::thread::spawn(move || {
            for (turn, line) in given.iter().enumerate() {
                begins.store(turn + 1, Ordering::Release);
                let heard = receive::<Tell>(&line).is_ok_and(|said| said.is_some());
                if tells.send((heard, line)).is_err() {
                    return;
                }
            }
        });
        for turn in 0..TURNS {
            let (here, there) = Line::pair().unwrap();
            let (own, midway) = (turn % 2 == 1, turn % 4 > 1);
            if midway {
                (&there).write_all(&PROMISE).unwrap();
            }
            gives.send(here.try_clone().unwrap()).unwrap();
            while begun.load(Ordering::Acquire) <= turn {
                std::thread::yield_now();
            }
            // Another moment of its way into the wait each time.
            (0..turn / 4 % 256).for_each(|_| std::hint::spin_loop());
            if own { &here } else { &there }.shutdown(Shutdown::Both).unwrap();
            let Ok((heard, _line)) = told.recv_timeout(LIMIT) else {
                panic!("turn {turn}: it still reads, shut on its own side: {own}, in the middle of a message: {midway}");
            };
            assert!(!heard);
        }
    }

    #[test]
    fn a_time_limit_counts_wherever_in_a_message_one_waits() {
        const SHORT: Duration = Duration::from_millis(50);
        let (here, there) = Line::pair().unwrap();
        there.set_read_timeout(Some(SHORT)).unwrap();
        let some = [&PROMISE[..], b"a"].concat();
        for comes in [&[][..], &PROMISE[..3], &PROMISE, &some] {
            (&here).write_all(comes).unwrap();
            let begun = Instant::now();
            let why = receive::<Tell>(&there).err().unwrap();
            assert!(is_late(&why), "after {} bytes: {why:?}", comes.len());
            assert!(begun.elapsed() >= SHORT, "after {} bytes it waited {:?}", comes.len(), begun.elapsed());
        }
    }

    /// A line that takes nothing more, and how much is on it.
    fn full() -> (Line, Line, usize) {
        let (here, there) = Line::pair().unwrap();
        here.set_nonblocking(true).unwrap();
        // All at once, as little by little a Mac leaves some room.
        let (much, mut before) = (vec![0; 1 << 20], 0);
        while let Ok(more) = (&here).write(&much) {
            before += more;
        }
        here.set_nonblocking(false).unwrap();
        (here, there, before)
    }

    fn handed() -> (Terminal, Note) {
        let nothing = || OwnedFd::from(std::fs::File::open("/dev/null").unwrap());
        (nothing().into(), nothing().into())
    }

    #[test]
    fn what_is_handed_over_waits_for_one_who_has_much_to_read() {
        let (here, there, before) = full();
        let (begins, begun) = std::sync::mpsc::channel();
        let reads = std::thread::spawn(move || {
            begun.recv().unwrap();
            // Little by little, so that the line is full for long.
            let mut one = [0];
            (0..before).for_each(|_| (&there).read_exact(&mut one).unwrap());
            let mut word = [0; 4];
            let handed = head(&there, &mut word).unwrap().unwrap();
            (word, handed.is_some())
        });
        begins.send(()).unwrap();
        put(&here, b"word", Some(&handed())).unwrap();
        assert_eq!(reads.join().unwrap(), (*b"word", true));
    }

    #[test]
    fn whoever_is_the_same_user_comes_in() {
        let (here, there) = Line::pair().unwrap();
        assert!(may_come(&here) && may_come(&there));
    }

    #[test]
    fn nobody_waits_for_one_who_has_gone() {
        let (here, there, _) = full();
        let puts = std::thread::spawn(move || put(&here, b"word", Some(&handed())).is_err());
        drop(there);
        assert!(puts.join().unwrap());
    }
}
