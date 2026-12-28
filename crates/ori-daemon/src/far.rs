//! Shells on another machine, over any line that carries bytes both ways.
//!
//! Nothing here waits for the line: what is asked for goes on its way, and what comes of it
//! is heard of like what a program prints.

mod frames;
mod relay;

pub use relay::relay;

use crate::WHOLE;
use anyhow::{Result, bail};
use frames::{AHEAD, CREDIT, Frame, LANGUAGE, News, Order, begins, bytes, credit, next, say};
use ori_pty::{Hear, HearOn, Host, Sink, Size, Source, Spec, State, Writer};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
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
    /// Whether the other side can clear its copies, once it has said so.
    clears: OnceLock<bool>,
    /// The same of how much they hold.
    holds: OnceLock<bool>,
}

struct Entry {
    heard: Sender<Heard>,
    known: Arc<Mutex<Known>>,
    /// How much of what it printed was not read yet.
    unread: Arc<AtomicUsize>,
    /// How many lines a copy is to hold, until the other side has greeted.
    lines: Option<usize>,
}

enum Heard {
    Printed(Vec<u8>),
    Taken { size: Size, blank: bool, state: Vec<u8>, more: bool },
    More { state: Vec<u8>, last: bool },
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

impl Far {
    /// What stands at the other end is [`relay`]. `said` hears how it goes, on a thread.
    pub fn over(from: impl Read + Send + 'static, to: impl Write + Send + 'static, said: impl Fn(Said) + Send + 'static) -> Result<Self> {
        let link = Arc::new(Link { line: Writer::to(to)?, shells: Mutex::new(Some(HashMap::new())), last: AtomicU64::new(0), clears: OnceLock::new(), holds: OnceLock::new() });
        link.say(0, &Order::Hello { language: LANGUAGE, version: env!("CARGO_PKG_VERSION").into(), any_folder: true, parts: true })?;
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
            Some(shells) => drop(shells.insert(id, Entry { heard, known: known.clone(), unread: unread.clone(), lines: None })),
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
                News::Hello { language: LANGUAGE, version, clears, holds } => {
                    let _ = (self.clears.set(clears), self.holds.set(holds));
                    for (id, lines) in shells.iter().flatten().filter_map(|(id, e)| Some((*id, e.lines?))).filter(|_| holds) {
                        self.say(id, &Order::Hold { lines })?;
                    }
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
                News::Taken { number, size, blank, more } => {
                    if let Some(entry) = entry {
                        lock(&entry.known).number = Some(number);
                    }
                    tell(Heard::Taken { size, blank, state: with, more });
                }
                News::More { last } => {
                    // The same as with what is printed.
                    if let Some(entry) = entry && entry.unread.fetch_add(with.len(), Ordering::Relaxed) + with.len() > 2 * AHEAD {
                        bail!("the other machine sends more than it was allowed to");
                    }
                    tell(Heard::More { state: with, last });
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
                Heard::Taken { .. } | Heard::More { .. } => {}
            }
        }
    }

    /// The rest of a state that comes in parts. False if the line ended, or it is too long.
    fn rest(&self, state: &mut Vec<u8>) -> bool {
        let mut read = 0;
        while let Ok(Heard::More { state: part, last }) = self.hears.recv() {
            state.extend(&part);
            self.unread.fetch_sub(part.len(), Ordering::Relaxed);
            read += part.len();
            if read >= AHEAD / 8 || last {
                self.link.line.write(credit(self.id, std::mem::take(&mut read)));
            }
            if last {
                return true;
            }
            if state.len() > WHOLE {
                break;
            }
        }
        false
    }

    /// The same with one that ran before, whose state comes first.
    fn take(self, hear: HearOn, writer: Writer) {
        const UNKNOWN: Size = Size { rows: 24, columns: 80, width: 0, height: 0 };
        let nothing = State { bytes: &[], size: UNKNOWN, blank: true, redraws: false };
        match self.hears.recv() {
            Ok(Heard::Taken { size, blank, mut state, more }) => {
                if more && !self.rest(&mut state) {
                    return hear(State { bytes: &state, size, blank, redraws: false }, writer).lost();
                }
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

    /// Nothing of it was shown here before the other side has greeted.
    fn clear(&self, screen_too: bool) -> bool {
        match self.link.clears.get() {
            None => true,
            Some(true) => lock(&self.link.shells).is_some() && self.link.say(self.id, &Order::Clear { screen_too }).is_ok(),
            Some(false) => false,
        }
    }

    fn hold(&self, lines: usize) {
        // Held until this is done, so that a greeting that comes now misses none.
        let mut shells = lock(&self.link.shells);
        let Some(entry) = shells.as_mut().and_then(|s| s.get_mut(&self.id)) else { return };
        entry.lines = Some(lines);
        if self.link.holds.get() == Some(&true) {
            let _ = self.link.say(self.id, &Order::Hold { lines });
        }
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::pipe;

    /// All that a side is asked that greets so, by an app that says at once how much to hold and
    /// then once more.
    fn asked(holds: bool) -> Vec<Order> {
        let ((mut from, asks), (hears, mut to)) = (pipe().unwrap(), pipe().unwrap());
        let (hello, greeted) = channel();
        let far = Far::over(hears, asks, move |said| drop(hello.send(said))).unwrap();
        let (shell, _) = far.shell(Order::Take { number: 7 }, |_| ()).unwrap();
        shell.hold(1);
        to.write_all(frames::BEGIN).unwrap();
        let mut greeting = serde_json::to_value(News::Hello { language: LANGUAGE, version: "0.8.0".into(), clears: false, holds }).unwrap();
        if !holds {
            // One of before does not even know the word.
            greeting["hello"].as_object_mut().unwrap().remove("holds");
        }
        to.write_all(&say(0, &greeting, &[]).unwrap()).unwrap();
        assert!(matches!(greeted.recv().unwrap(), Said::Hello(_)));
        shell.hold(2);
        drop((shell, far));
        let mut all = Vec::new();
        while let Some((_, frame)) = next::<Order>(&mut from).unwrap() {
            if let Frame::Say(order, _) = frame {
                all.push(order);
            }
        }
        all
    }

    #[test]
    fn only_a_side_that_knows_it_is_told_how_much_to_hold() {
        let held = |all: &[Order]| all.iter().filter_map(|o| if let Order::Hold { lines } = o { Some(*lines) } else { None }).collect::<Vec<_>>();
        assert_eq!(held(&asked(true)), [1, 2]);
        let old = asked(false);
        assert!(matches!(old[..], [Order::Hello { .. }, Order::Take { number: 7 }, Order::End]), "{old:?}");
    }

    /// Has one shell, whose state is this.
    struct Long(Vec<u8>);

    struct Silent;

    impl Source for Silent {
        fn writer(&self) -> Writer {
            Writer::through(|_, _| ())
        }
        fn resize(&self, _: Size) -> Result<()> {
            Ok(())
        }
        fn running(&self) -> Option<String> {
            None
        }
        fn directory(&self) -> Option<PathBuf> {
            None
        }
    }

    impl Host for Long {
        fn start(&self, _: &Spec, _: Size, _: Hear) -> Result<Box<dyn Source>> {
            bail!("it runs already")
        }
        fn take(&self, _: u64, hear: HearOn) -> Result<Box<dyn Source>> {
            let size = Size { rows: 24, columns: 80, width: 640, height: 384 };
            let mut sink = hear(State { bytes: &self.0, size, blank: false, redraws: false }, Silent.writer());
            // Heard by a thread of its own, as with any other.
            thread::spawn(move || sink.exited(3));
            Ok(Box::new(Silent))
        }
    }

    /// Takes that shell up as an app does that takes parts or does not. Gives the state, and in how
    /// many messages it came.
    fn taken(state: Vec<u8>, parts: bool) -> (Vec<u8>, usize) {
        let ((orders, mut to), (mut from, news)) = (pipe().unwrap(), pipe().unwrap());
        let relaying = thread::spawn(move || relay(&Long(state), orders, news));
        let mut hello = serde_json::to_value(Order::Hello { language: LANGUAGE, version: "0.8.0".into(), any_folder: true, parts }).unwrap();
        if !parts {
            // One of before does not even know the word.
            hello["hello"].as_object_mut().unwrap().remove("parts");
        }
        to.write_all(&say(0, &hello, &[]).unwrap()).unwrap();
        to.write_all(&say(1, &Order::Take { number: 7 }, &[]).unwrap()).unwrap();
        assert!(begins(&mut from).unwrap());
        let (mut all, mut messages, mut ahead) = (Vec::new(), 0, None);
        while let Some((shell, frame)) = next::<News>(&mut from).unwrap() {
            match frame {
                Frame::Say(News::Hello { .. } | News::Now { .. }, _) => {}
                Frame::Say(News::Taken { .. } | News::More { .. }, with) => {
                    assert!(with.len() <= 16 << 20);
                    all.extend(with);
                    messages += 1;
                    if parts && all.len() >= AHEAD && ahead.is_none() {
                        // Nothing more comes now, and something else is still answered.
                        to.write_all(&say(0, &Order::List, &[]).unwrap()).unwrap();
                    } else if ahead.is_some() {
                        to.write_all(&credit(shell, all.len() - ahead.replace(all.len()).unwrap())).unwrap();
                    }
                }
                Frame::Say(News::Left { .. }, _) => {
                    to.write_all(&credit(1, all.len())).unwrap();
                    ahead = Some(all.len());
                }
                Frame::Say(News::Exited { code }, _) => {
                    assert_eq!(code, 3);
                    break;
                }
                Frame::Say(other, _) => panic!("{other:?}"),
                _ => {}
            }
        }
        drop((to, from));
        let _ = relaying.join().unwrap();
        (all, messages)
    }

    /// Somebody else asks for each shell before the one who brings it has it in its hands.
    struct Hasty {
        asks: Mutex<Box<dyn Fn(u64) + Send>>,
        left: Sender<()>,
    }

    struct Given(Sender<()>);

    impl Source for Given {
        fn writer(&self) -> Writer {
            Silent.writer()
        }
        fn resize(&self, _: Size) -> Result<()> {
            Ok(())
        }
        fn running(&self) -> Option<String> {
            None
        }
        fn directory(&self) -> Option<PathBuf> {
            None
        }
        fn number(&self) -> Option<u64> {
            Some(7)
        }
        fn leave(self: Box<Self>, _: &mut dyn FnMut() -> Vec<u8>) -> bool {
            self.0.send(()).is_ok()
        }
    }

    impl Host for Hasty {
        fn start(&self, _: &Spec, _: Size, hear: Hear) -> Result<Box<dyn Source>> {
            drop(hear(Silent.writer()));
            lock(&self.asks)(7);
            Ok(Box::new(Given(self.left.clone())))
        }
        fn take(&self, number: u64, hear: HearOn) -> Result<Box<dyn Source>> {
            let size = Size { rows: 24, columns: 80, width: 640, height: 384 };
            drop(hear(State { bytes: b"", size, blank: false, redraws: false }, Silent.writer()));
            lock(&self.asks)(number);
            Ok(Box::new(Given(self.left.clone())))
        }
        fn yields(&self, wanted: Box<dyn Fn(u64) + Send>) {
            *lock(&self.asks) = wanted;
        }
    }

    #[test]
    fn a_shell_that_is_asked_for_while_it_is_brought_is_given_up() {
        let size = Size { rows: 24, columns: 80, width: 640, height: 384 };
        let (left, gone) = channel();
        let ((orders, mut to), (mut from, news)) = (pipe().unwrap(), pipe().unwrap());
        let host = Hasty { asks: Mutex::new(Box::new(|_| ())), left };
        let relaying = thread::spawn(move || relay(&host, orders, news));
        to.write_all(&say(0, &Order::Hello { language: LANGUAGE, version: "0.8.0".into(), any_folder: true, parts: true }, &[]).unwrap()).unwrap();
        assert!(begins(&mut from).unwrap());
        // It is taken up again by the one that gave it up, and asked for once more.
        for (shell, order) in [(1, Order::Start { spec: Spec::default(), size }), (2, Order::Take { number: 7 }), (3, Order::Take { number: 7 })] {
            to.write_all(&say(shell, &order, &[]).unwrap()).unwrap();
            to.write_all(&say(0, &Order::List, &[]).unwrap()).unwrap();
            let mut over = false;
            loop {
                match next::<News>(&mut from).unwrap().unwrap() {
                    (of, Frame::Say(News::Exited { code: 0 }, _)) => over |= of == shell,
                    // What was asked for before this is done.
                    (_, Frame::Say(News::Left { .. }, _)) => break,
                    _ => {}
                }
            }
            assert!(over && gone.try_recv().is_ok(), "{shell} is kept from who wants it");
        }
        drop((to, from));
        let _ = relaying.join().unwrap();
    }

    #[test]
    fn a_long_state_goes_in_parts_on_credit_and_to_one_of_before_as_much_as_it_takes() {
        let state: Vec<u8> = (0..300_000).flat_map(|n| format!("{n:070}\r\n").into_bytes()).collect();
        let (all, messages) = taken(state.clone(), true);
        assert!(all == state && messages > 1000, "{} of {} in {messages}", all.len(), state.len());
        let (all, messages) = taken(state, false);
        assert_eq!(messages, 1);
        assert!(all.len() > 12 << 20 && String::from_utf8_lossy(&all).contains(&format!("{:070}", 299_999)), "{}", all.len());
    }
}
