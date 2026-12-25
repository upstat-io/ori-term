//! Our end of a Unix terminal. Closing it is how a program learns that its window
//! is gone: the system hangs up on all that runs there, as long as nobody holds this
//! end any more. So whoever waits on it has to let go of it at once.

use crate::{Input, MOST_ANSWERS, Queued};
use anyhow::{Context, Result};
use filedescriptor::{AsRawFileDescriptor, FileDescriptor, POLLERR, POLLHUP, POLLIN, POLLOUT, Pipe, poll, pollfd};
use rustix::io::Errno;
use std::collections::VecDeque;
use std::io::{Error, ErrorKind, Read, Write};
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

/// What the system hands over at most in one read. Less means that it had no more.
const FULL: usize = 4095;

/// As long as it is there, the line is open.
pub struct Open {
    closed: Arc<AtomicBool>,
    typing: Arc<Typing>,
    _held: FileDescriptor,
}

impl Drop for Open {
    fn drop(&mut self) {
        // Before the pipe ends, which wakes those that wait.
        self.closed.store(true, Ordering::Release);
        self.typing.close();
    }
}

/// Reads, and fails as soon as the line is closed.
pub struct End {
    line: Arc<OwnedFd>,
    /// Ends when the line is closed, for one that waits.
    ending: FileDescriptor,
    /// The same for one that never does, as a program may print without a pause.
    closed: Arc<AtomicBool>,
    /// The last read took all there was, so another would be in vain.
    empty: bool,
}

/// The ends to read from and to write to.
pub fn open(line: &Arc<OwnedFd>) -> Result<(Open, End, Arc<Typing>)> {
    let Pipe { read, write } = Pipe::new().context("watching for the end")?;
    // This holds for all that share the line.
    rustix::io::ioctl_fionbio(line, true).context("reading without waiting")?;
    let (closed, typing) = (Arc::<AtomicBool>::default(), Typing::new(line.clone()));
    let reader = End { line: line.clone(), ending: read, closed: closed.clone(), empty: false };
    Ok((Open { closed, typing: typing.clone(), _held: write }, reader, typing))
}

impl End {
    fn check(&self) -> std::io::Result<()> {
        if self.closed.load(Ordering::Acquire) { Err(ErrorKind::BrokenPipe.into()) } else { Ok(()) }
    }

    /// Waits until there is something to read. A program that prints more than is read
    /// meanwhile is read without it.
    fn wait(&self) -> std::io::Result<()> {
        let mut ends = [pollfd { fd: self.line.as_raw_file_descriptor(), events: POLLIN, revents: 0 }, pollfd { fd: self.ending.as_raw_file_descriptor(), events: POLLIN, revents: 0 }];
        match poll(&mut ends, None) {
            Ok(_) if ends[1].revents != 0 => Err(ErrorKind::BrokenPipe.into()),
            Ok(_) => Ok(()),
            Err(_) if Error::last_os_error().kind() == ErrorKind::Interrupted => Ok(()),
            Err(error) => Err(Error::other(error)),
        }
    }
}

impl Read for End {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        loop {
            self.check()?;
            if std::mem::take(&mut self.empty) {
                self.wait()?;
            }
            match rustix::io::read(&self.line, &mut *buffer).map_err(Error::from) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => self.empty = true,
                result => {
                    self.empty = result.as_ref().is_ok_and(|n| *n < FULL.min(buffer.len()));
                    return result;
                }
            }
        }
    }
}

/// How much one terminal takes before others have their turn.
const TURN: usize = 64 << 10;

/// What is written to a terminal, in the order in which it came. Most is taken at once, on the
/// thread that writes. For the rest there is one thread for all terminals, as long as
/// anything waits.
pub struct Typing(Mutex<State>);

struct State {
    /// None once the line is closed, as nobody may hold it then.
    line: Option<Arc<OwnedFd>>,
    queue: VecDeque<Queued>,
    /// How much of the first of them is written.
    begun: usize,
    waiting: usize,
    answers: usize,
    /// The thread sees to it.
    watched: bool,
    /// Who takes it instead from now on.
    turned: Option<Arc<Turned>>,
}

/// Where what is typed goes instead of to the terminal.
pub type Turned = dyn Fn(Vec<u8>, Input) + Send + Sync;

impl Queued {
    fn turn(self, to: &Turned) {
        to(self.bytes, if self.answer { Input::Answer } else { Input::Typed });
        let _ = self.written.map(|w| w.send(()));
    }
}

impl Typing {
    fn new(line: Arc<OwnedFd>) -> Arc<Self> {
        Arc::new(Self(Mutex::new(State { line: Some(line), queue: VecDeque::new(), begun: 0, waiting: 0, answers: 0, watched: false, turned: None })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Bytes that the terminal did not take yet.
    pub fn waiting(&self) -> usize {
        self.state().waiting
    }

    /// What the terminal has not taken yet goes there first.
    pub fn turn(&self, to: Arc<Turned>) {
        let mut state = self.state();
        let begun = state.begun;
        for (at, mut queued) in std::mem::take(&mut state.queue).into_iter().enumerate() {
            queued.bytes.drain(..if at == 0 { begun } else { 0 });
            queued.turn(&*to);
        }
        state.forget();
        state.turned = Some(to);
    }

    /// Writes it, or keeps it until the terminal takes it.
    pub fn put(self: &Arc<Self>, queued: Queued) {
        let mut state = self.state();
        if let Some(to) = &state.turned {
            return queued.turn(&**to);
        }
        if state.line.is_none() || queued.answer && state.answers >= MOST_ANSWERS {
            return;
        }
        state.waiting += queued.bytes.len();
        state.answers += if queued.answer { queued.bytes.len() } else { 0 };
        state.queue.push_back(queued);
        if state.watched {
            return;
        }
        state.go_on(false);
        if state.queue.is_empty() {
            return;
        }
        state.watched = true;
        drop(state);
        if watch(self.clone()).is_err() {
            // The next that is written tries again. Who waits must not do so in vain.
            let mut state = self.state();
            state.watched = false;
            state.queue.iter_mut().for_each(|q| q.written = None);
        }
    }

    fn close(&self) {
        let mut state = self.state();
        state.line = None;
        state.forget();
        let watched = state.watched;
        drop(state);
        if watched {
            wake();
        }
    }
}

impl State {
    /// Writes what the terminal takes. If its programs are gone, nobody will read the rest.
    fn go_on(&mut self, gone: bool) {
        let Some(line) = self.line.clone() else { return };
        let mut taken = 0;
        while let Some(first) = self.queue.front() {
            let rest = &first.bytes[self.begun..];
            let result = if rest.is_empty() { Ok(0) } else { rustix::io::write(&line, rest) };
            match result {
                Ok(count) => {
                    let whole = count == rest.len();
                    self.begun += count;
                    self.waiting -= count;
                    taken += count;
                    if whole {
                        self.done();
                    }
                    if !whole || taken >= TURN {
                        return;
                    }
                }
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) if !gone => return,
                Err(Errno::AGAIN) => return self.forget(),
                Err(_) => {
                    self.line = None;
                    return self.forget();
                }
            }
        }
    }

    fn done(&mut self) {
        self.begun = 0;
        let Some(Queued { bytes, answer, written }) = self.queue.pop_front() else { return };
        self.answers -= if answer { bytes.len() } else { 0 };
        if let Some(written) = written {
            let _ = written.send(());
        }
    }

    fn forget(&mut self) {
        self.queue = VecDeque::new();
        (self.begun, self.waiting, self.answers) = (0, 0, 0);
    }
}

/// What the thread that writes is told.
struct Told {
    more: Vec<Arc<Typing>>,
    /// Wakes it, if there is one.
    wake: Option<FileDescriptor>,
}

static TOLD: Mutex<Told> = Mutex::new(Told { more: Vec::new(), wake: None });

fn told() -> MutexGuard<'static, Told> {
    TOLD.lock().unwrap_or_else(PoisonError::into_inner)
}

fn watch(typing: Arc<Typing>) -> Result<()> {
    let mut told = told();
    if told.wake.is_none() {
        let Pipe { mut read, mut write } = Pipe::new().context("the system refused to let the app watch panes")?;
        read.set_non_blocking(true)?;
        // A full one wakes it as well.
        write.set_non_blocking(true)?;
        thread::Builder::new().name("pty-write".into()).stack_size(128 << 10).spawn(move || write_all(read))?;
        told.wake = Some(write);
    }
    told.more.push(typing);
    drop(told);
    wake();
    Ok(())
}

fn wake() {
    if let Some(wake) = &mut told().wake {
        let _ = wake.write(&[0]);
    }
}

fn write_all(mut woken: FileDescriptor) {
    let mut all: Vec<Arc<Typing>> = Vec::new();
    loop {
        let mut told = told();
        all.append(&mut told.more);
        // Held only while it waits here, and closing one wakes it.
        let lines: Vec<_> = all.iter().map(|t| t.state().line.clone()).collect();
        let mut open = lines.iter().map(Option::is_some);
        all.retain(|_| open.next() == Some(true));
        if all.is_empty() {
            told.wake = None;
            return;
        }
        drop(told);
        let lines: Vec<_> = lines.into_iter().flatten().collect();
        let mut ends = vec![pollfd { fd: woken.as_raw_file_descriptor(), events: POLLIN, revents: 0 }];
        ends.extend(lines.iter().map(|line| pollfd { fd: line.as_raw_file_descriptor(), events: POLLOUT, revents: 0 }));
        if poll(&mut ends, None).is_err() {
            if Error::last_os_error().kind() != ErrorKind::Interrupted {
                all.iter().for_each(|typing| typing.close());
            }
            continue;
        }
        while woken.read(&mut [0; 64]).is_ok_and(|n| n == 64) {}
        let mut ready = ends[1..].iter().map(|end| end.revents);
        all.retain(|typing| {
            let ready = ready.next().unwrap_or(0);
            let mut state = typing.state();
            if ready != 0 {
                state.go_on(ready & (POLLHUP | POLLERR) != 0);
            }
            state.watched = !state.queue.is_empty();
            state.watched
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;

    #[test]
    fn a_closed_line_is_let_go_of_with_output_still_waiting() {
        let mut pipe = Pipe::new().unwrap();
        let line = Arc::new(pipe.read.as_fd().try_clone_to_owned().unwrap());
        let (open, mut reader, typing) = super::open(&line).unwrap();
        pipe.write.write_all(b"ab").unwrap();
        let mut one = [0];
        assert_eq!((reader.read(&mut one).unwrap(), &one), (1, b"a"));
        drop(open);
        assert_eq!(reader.read(&mut one).unwrap_err().kind(), ErrorKind::BrokenPipe);
        typing.put(typed(b"c"));
        assert_eq!(typing.waiting(), 0);
        drop(reader);
        assert_eq!(Arc::strong_count(&line), 1, "nobody holds it");
    }

    fn typed(bytes: &[u8]) -> Queued {
        Queued { bytes: bytes.into(), answer: false, written: None }
    }

    /// A line that is full, and the other end of it.
    fn full() -> (Arc<OwnedFd>, FileDescriptor, usize) {
        let Pipe { read, mut write } = Pipe::new().unwrap();
        write.set_non_blocking(true).unwrap();
        let line = Arc::new(write.as_fd().try_clone_to_owned().unwrap());
        let mut held = 0;
        while let Ok(count) = write.write(&[b'.'; 4096]) {
            held += count;
        }
        (line, read, held)
    }

    #[test]
    fn what_does_not_fit_waits_in_its_order_and_holds_up_nobody() {
        let (stuck, _unread, _) = full();
        let (line, mut other, held) = full();
        let (stuck, typing) = (Typing::new(stuck), Typing::new(line));
        stuck.put(typed(b"never"));
        (0..200u32).for_each(|n| typing.put(Queued { bytes: n.to_be_bytes().repeat(300), answer: n % 2 == 1, written: None }));
        assert_eq!((stuck.waiting(), typing.waiting()), (5, 200 * 1200));
        let mut all = vec![0; held + 200 * 1200];
        other.read_exact(&mut all).unwrap();
        assert!(all[held..].chunks(1200).zip(0..200u32).all(|(got, n)| *got == n.to_be_bytes().repeat(300)));
        // Once nothing waits it goes in at once.
        while typing.state().watched {
            thread::yield_now();
        }
        typing.put(typed(b"now"));
        assert_eq!(typing.waiting(), 0);
        stuck.close();
        assert_eq!(stuck.waiting(), 0);
    }

    #[test]
    fn what_is_typed_goes_another_way_from_one_moment_on_from_every_copy() {
        let (line, _unread, _) = full();
        let typing = Typing::new(line);
        typing.put(typed(b"before"));
        // The terminal took the first two letters of it.
        typing.state().begun = 2;
        let (tell, told) = std::sync::mpsc::channel();
        typing.turn(Arc::new(move |bytes, from| tell.send((bytes, from)).unwrap()));
        typing.clone().put(typed(b"a"));
        typing.put(Queued { bytes: b"b".into(), answer: true, written: None });
        assert_eq!(told.try_iter().collect::<Vec<_>>(), [(b"fore".into(), Input::Typed), (b"a".into(), Input::Typed), (b"b".into(), Input::Answer)]);
        assert_eq!(typing.waiting(), 0);
        // Its terminal is closed here once somebody else reads it.
        typing.close();
        typing.put(typed(b"c"));
        assert_eq!(told.recv().unwrap().0, b"c");
    }

    #[test]
    fn who_waits_for_it_to_be_written_hears_of_a_line_that_closes() {
        let (line, _unread, _) = full();
        let typing = Typing::new(line.clone());
        let (written, heard) = std::sync::mpsc::channel();
        typing.put(Queued { bytes: vec![0; 10], answer: false, written: Some(written) });
        typing.close();
        assert!(heard.recv().is_err());
        while Arc::strong_count(&line) > 1 {
            thread::yield_now();
        }
    }
}
