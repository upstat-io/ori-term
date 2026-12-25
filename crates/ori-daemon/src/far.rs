//! Shells on another machine, over any line that carries bytes both ways.
//!
//! Nothing here waits for the line: what is asked for goes on its way, and what comes of it
//! is heard of like what a program prints.

mod frames;
mod relay;

pub use relay::relay;

use anyhow::{Result, bail};
use frames::{CREDIT, Frame, LANGUAGE, News, Order, begins, bytes, credit, next, say};
use ori_pty::{Hear, HearOn, Host, Sink, Size, Source, Spec, State, Writer};
use std::collections::HashMap;
use std::io::{Read, Write};
#[cfg(unix)]
use std::{net::Shutdown, os::unix::net::UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

/// How the line does.
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// The other side is there, and is of this version.
    Hello(String),
    /// What it says cannot be understood, for this reason.
    Strange(String),
    /// It is of a version that means other things by the same words, so the line ends.
    Unlike(String),
    /// What runs there without a window, and what windows kept that left it: in the words of
    /// whoever wrote that down, and not to be trusted.
    Left { shells: Vec<u64>, kept: Vec<String> },
    /// The line has ended. Nothing is said after that.
    Gone,
}

/// Another machine, for as long as the line to it holds.
pub struct Far(Arc<Link>);

struct Link {
    line: Writer,
    /// Those that are shown here, and none any more once the line has ended.
    shells: Mutex<Option<HashMap<u64, Entry>>>,
    /// The last number given to one.
    last: AtomicU64,
}

struct Entry {
    heard: Sender<Heard>,
    known: Arc<Mutex<Known>>,
    /// How much of what it printed was not read yet.
    unread: Arc<AtomicUsize>,
}

enum Heard {
    Printed(Vec<u8>),
    Taken { size: Size, blank: bool, state: Vec<u8> },
    Exited(u32),
    Refused(String),
    Gone,
}

/// What was told of a shell.
#[derive(Default)]
struct Known {
    number: Option<u64>,
    running: Option<String>,
    directory: Option<PathBuf>,
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Words of another machine, which may be anything, as they may be shown.
fn plain(words: &str) -> String {
    const MOST: usize = 500;
    words.chars().filter(|c| !c.is_control()).take(MOST).collect()
}

/// One end of a pair of sockets, whose other side hears when this lets go of it, though it is
/// read here as well.
#[cfg(unix)]
struct End(UnixStream);

#[cfg(unix)]
impl Write for End {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

#[cfg(unix)]
impl Drop for End {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Write);
    }
}

impl Far {
    /// The same over a socket.
    #[cfg(unix)]
    pub fn on(line: UnixStream, said: impl Fn(Said) + Send + 'static) -> Result<Self> {
        Self::over(line.try_clone()?, End(line), said)
    }

    /// What stands at the other end is [`relay`]. `said` hears how it goes, on a thread.
    pub fn over(from: impl Read + Send + 'static, to: impl Write + Send + 'static, said: impl Fn(Said) + Send + 'static) -> Result<Self> {
        let link = Arc::new(Link { line: Writer::to(to)?, shells: Mutex::new(Some(HashMap::new())), last: AtomicU64::new(0) });
        link.say(0, &Order::Hello { language: LANGUAGE, version: env!("CARGO_PKG_VERSION").into(), any_folder: true })?;
        // It keeps no line open that nobody uses.
        let heard = Arc::downgrade(&link);
        let mut from = from;
        thread::Builder::new().name("far".into()).stack_size(256 << 10).spawn(move || {
            let mut follow = || -> Result<()> {
                if !begins(&mut from)? {
                    return Ok(());
                }
                while let Some((shell, frame)) = next(&mut from)? {
                    let Some(link) = heard.upgrade() else { break };
                    if !link.hear(shell, frame, &said)? {
                        break;
                    }
                }
                Ok(())
            };
            if let Err(why) = follow() {
                said(Said::Strange(plain(&format!("{why:#}"))));
            }
            if let Some(link) = heard.upgrade() {
                let shells = lock(&link.shells).take();
                shells.into_iter().flatten().for_each(|(_, entry)| drop(entry.heard.send(Heard::Gone)));
            }
            said(Said::Gone);
        })?;
        Ok(Self(link))
    }

    /// Asks for what runs there without a window. That is [`Said::Left`].
    pub fn list(&self) -> Result<()> {
        self.0.say(0, &Order::List)
    }

    /// Whether the line has ended.
    pub fn is_over(&self) -> bool {
        lock(&self.0.shells).is_none()
    }

    /// Shows a shell that `order` brings, and has `listen` hear it on a thread of its own.
    fn shell(&self, order: Order, listen: impl FnOnce(Listener) + Send + 'static) -> Result<(Box<Shell>, Writer)> {
        let id = self.0.last.fetch_add(1, Ordering::Relaxed) + 1;
        let input = Writer::to(Input { id, link: self.0.clone() })?;
        let (heard, hears) = channel();
        let (known, unread) = (Arc::new(Mutex::new(Known::default())), Arc::new(AtomicUsize::new(0)));
        match &mut *lock(&self.0.shells) {
            Some(shells) => drop(shells.insert(id, Entry { heard, known: known.clone(), unread: unread.clone() })),
            None => drop(heard.send(Heard::Refused("the connection to the remote host was closed".into()))),
        }
        let shell = Box::new(Shell { id, input: input.clone(), known, link: self.0.clone(), left: false });
        self.0.say(id, &order)?;
        let listener = Listener { id, hears, link: self.0.clone(), unread };
        thread::Builder::new().name("far-read".into()).spawn(move || listen(listener))?;
        Ok((shell, input))
    }
}

impl Host for Far {
    fn start(&self, spec: &Spec, size: Size, hear: Hear) -> Result<Box<dyn Source>> {
        let (tell, sink) = channel::<Box<dyn Sink>>();
        let (shell, input) = self.shell(Order::Start { spec: spec.clone(), size }, move |listener| {
            if let Ok(sink) = sink.recv() {
                listener.listen(sink);
            }
        })?;
        let _ = tell.send(hear(input));
        Ok(shell)
    }

    fn take(&self, number: u64, hear: HearOn) -> Result<Box<dyn Source>> {
        let (tell, writer) = channel();
        let (shell, input) = self.shell(Order::Take { number }, move |listener| {
            if let Ok(writer) = writer.recv() {
                listener.take(hear, writer);
            }
        })?;
        let _ = tell.send(input);
        Ok(shell)
    }

    fn keep(&self, windows: &str) {
        // Without it, what is left comes back as one tab each.
        let _ = self.0.say(0, &Order::Keep { windows: windows.into() });
    }

    fn set_down(&self, windows: &str, programs: &[u64]) {
        let _ = self.0.say(0, &Order::SetDown { windows: windows.into(), shells: programs.into() });
    }
}

impl Link {
    /// Goes on its way as soon as the line takes it.
    fn say(&self, shell: u64, order: &Order) -> Result<()> {
        self.line.write(say(shell, order, &[])?);
        Ok(())
    }

    /// Whether to listen on.
    fn hear(&self, shell: u64, frame: Frame<News>, said: &impl Fn(Said)) -> Result<bool> {
        let shells = lock(&self.shells);
        let entry = shells.as_ref().and_then(|s| s.get(&shell));
        let tell = |heard| {
            if let Some(entry) = entry {
                let _ = entry.heard.send(heard);
            }
        };
        match frame {
            Frame::Bytes(printed) => {
                // It was told how much there is room for, and would fill the memory here.
                if let Some(entry) = entry && entry.unread.fetch_add(printed.len(), Ordering::Relaxed) + printed.len() > 2 * CREDIT {
                    bail!("the other machine sends more than it was allowed to");
                }
                tell(Heard::Printed(printed));
            }
            Frame::Credit(_) => {}
            Frame::Say(news, with) => match news {
                News::Hello { language: LANGUAGE, version } => {
                    drop(shells);
                    said(Said::Hello(plain(&version)));
                }
                News::Hello { version, .. } => {
                    drop(shells);
                    said(Said::Unlike(format!("app version {1} does not match {0} on the remote host. Use the same version.", plain(&version), env!("CARGO_PKG_VERSION"))));
                    return Ok(false);
                }
                News::Started { number } => {
                    if let Some(entry) = entry {
                        lock(&entry.known).number = number;
                    }
                }
                News::Taken { number, size, blank } => {
                    if let Some(entry) = entry {
                        lock(&entry.known).number = Some(number);
                    }
                    tell(Heard::Taken { size, blank, state: with });
                }
                News::Now { running, directory } => {
                    if let Some(entry) = entry {
                        let mut known = lock(&entry.known);
                        known.running = running.map(|name| plain(&name));
                        known.directory = directory;
                    }
                }
                News::Exited { code } => tell(Heard::Exited(code)),
                News::Refused { why } => tell(Heard::Refused(plain(&why))),
                News::Left { shells: left, kept } => {
                    drop(shells);
                    said(Said::Left { shells: left, kept });
                }
            },
        }
        Ok(true)
    }
}

/// What is typed into one shell.
struct Input {
    id: u64,
    link: Arc<Link>,
}

impl Write for Input {
    fn write(&mut self, typed: &[u8]) -> std::io::Result<usize> {
        self.link.line.write(bytes(self.id, typed));
        Ok(typed.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Hears one shell.
struct Listener {
    id: u64,
    hears: Receiver<Heard>,
    link: Arc<Link>,
    unread: Arc<AtomicUsize>,
}

impl Listener {
    /// Until it ends, or nobody here wants it any more.
    fn listen(self, mut sink: Box<dyn Sink>) {
        let mut read = 0;
        for heard in &self.hears {
            match heard {
                Heard::Printed(printed) => {
                    sink.output(&printed);
                    self.unread.fetch_sub(printed.len(), Ordering::Relaxed);
                    read += printed.len();
                    if read >= CREDIT / 4 {
                        self.link.line.write(credit(self.id, read));
                        read = 0;
                    }
                }
                Heard::Exited(code) => return sink.exited(code),
                Heard::Refused(why) => {
                    sink.output(format!("{why}\r\n").as_bytes());
                    return sink.exited(1);
                }
                Heard::Gone => return sink.lost(),
                Heard::Taken { .. } => {}
            }
        }
    }

    /// The same with one that ran before, whose state comes first.
    fn take(self, hear: HearOn, writer: Writer) {
        const UNKNOWN: Size = Size { rows: 24, columns: 80, width: 0, height: 0 };
        let nothing = State { bytes: &[], size: UNKNOWN, blank: true, redraws: false };
        match self.hears.recv() {
            Ok(Heard::Taken { size, blank, state }) => {
                let sink = hear(State { bytes: &state, size, blank, redraws: false }, writer);
                drop(state);
                self.listen(sink);
            }
            Ok(Heard::Gone) => hear(nothing, writer).lost(),
            Ok(Heard::Refused(why)) => {
                let mut sink = hear(nothing, writer);
                sink.output(format!("{why}\r\n").as_bytes());
                sink.exited(1);
            }
            _ => {}
        }
    }
}

/// One that is shown here. Letting go of it ends it.
struct Shell {
    id: u64,
    input: Writer,
    known: Arc<Mutex<Known>>,
    link: Arc<Link>,
    left: bool,
}

impl Source for Shell {
    fn writer(&self) -> Writer {
        self.input.clone()
    }

    fn resize(&self, size: Size) -> Result<()> {
        self.link.say(self.id, &Order::Resize { size })
    }

    fn running(&self) -> Option<String> {
        lock(&self.known).running.clone()
    }

    fn directory(&self) -> Option<PathBuf> {
        lock(&self.known).directory.clone()
    }

    fn number(&self) -> Option<u64> {
        lock(&self.known).number
    }

    /// The other side knows how it stands, as all that is printed goes through there.
    fn leave(mut self: Box<Self>, _: &mut dyn FnMut() -> Vec<u8>) -> bool {
        self.left = lock(&self.link.shells).is_some() && self.link.say(self.id, &Order::Leave).is_ok();
        self.left
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        if !self.left {
            let _ = self.link.say(self.id, &Order::End);
        }
        if let Some(shells) = &mut *lock(&self.link.shells) {
            shells.remove(&self.id);
        }
    }
}
