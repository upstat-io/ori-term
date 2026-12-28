//! The end of the line where the shells are. To whoever owns them it is a window like others.
//! It passes on what they print, and reads it itself as well: if the line is cut, each is left
//! as it stood there, and shows the same when somebody takes it up.

use super::frames::{AHEAD, BEGIN, CREDIT, Frame, LANGUAGE, News, Order, PIECE, bytes, next, say};
use anyhow::{Context, Result, bail};
use crate::{LINES, PART, state_of};
use ori_pty::{Host, Sink, Size, Source, Writer};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

/// So long after something was printed it is looked at what runs, and not more often.
const REST: Duration = Duration::from_millis(200);

/// A shell that is shown elsewhere.
struct Shown {
    source: Box<dyn Source>,
    passing: Arc<Passing>,
    /// What was last said of it.
    said: (Option<String>, Option<PathBuf>),
}

/// What the thread that reads a shell shares with the rest.
struct Passing {
    shell: u64,
    line: Writer,
    screen: Mutex<ori_vt::Terminal>,
    /// How much more may be sent, and none at all once nobody listens.
    credit: Mutex<Option<usize>>,
    /// The rest of the state is on its way. Changes only while the credit is locked.
    follows: AtomicBool,
    more: Condvar,
    looks: Arc<Looks>,
}

/// The shells that printed something since they were last looked at, or are new here.
#[derive(Default)]
struct Looks {
    due: Mutex<Due>,
    some: Condvar,
}

impl Looks {
    fn at(&self, shell: u64) {
        let mut due = lock(&self.due);
        if !due.shells.contains(&shell) {
            due.shells.push(shell);
            self.some.notify_all();
        }
    }
}

#[derive(Default)]
struct Due {
    shells: Vec<u64>,
    over: bool,
    /// Whoever listens can read a folder whose name is no text.
    any_folder: bool,
    /// It takes a state in parts.
    parts: bool,
}

fn lock<T: ?Sized>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cells(size: Size) -> ori_vt::grid::Size {
    ori_vt::grid::Size { rows: size.rows.max(1).into(), columns: size.columns.max(1).into() }
}

impl Passing {
    fn new(shell: u64, size: Size, line: &Writer, looks: &Arc<Looks>) -> Arc<Self> {
        let passing = Self {
            shell,
            line: line.clone(),
            screen: Mutex::new(ori_vt::Terminal::new(cells(size), LINES)),
            credit: Mutex::new(Some(CREDIT)),
            follows: AtomicBool::new(false),
            more: Condvar::new(),
            looks: looks.clone(),
        };
        passing.resize(size);
        Arc::new(passing)
    }

    fn resize(&self, size: Size) {
        lock(&self.screen).resize(cells(size), (size.width / size.columns.max(1), size.height / size.rows.max(1)));
    }

    fn say(&self, news: &News, with: &[u8]) -> Result<()> {
        self.line.write(say(self.shell, news, with)?);
        Ok(())
    }

    /// Nobody listens any more. Whoever waits for credit goes on without.
    fn hush(&self) {
        *lock(&self.credit) = None;
        self.more.notify_all();
    }

    fn give(&self, read: usize) {
        if let Some(credit) = &mut *lock(&self.credit) {
            // Nobody can have read more than there was.
            *credit = credit.saturating_add(read).min(if self.follows.load(Ordering::Acquire) { AHEAD } else { CREDIT });
        }
        self.more.notify_all();
    }

    /// Sends the rest of a state, which has more credit until all of it was read. Nothing that is
    /// printed goes out before that.
    fn follow(&self, mut state: &[u8]) {
        while !state.is_empty() {
            let Some(spent) = self.pay(state.len()) else { return };
            let (part, rest) = state.split_at(spent);
            if self.say(&News::More { last: rest.is_empty() }, part).is_err() {
                return;
            }
            state = rest;
        }
        let mut credit = self.more.wait_while(lock(&self.credit), |c| c.is_some_and(|c| c < AHEAD)).unwrap_or_else(PoisonError::into_inner);
        *credit = credit.map(|_| CREDIT);
        self.follows.store(false, Ordering::Release);
        drop(credit);
        self.more.notify_all();
    }

    /// Waits until some of so much may be sent that is printed, and says how much.
    fn spend(&self, wanted: usize) -> Option<usize> {
        self.waits();
        self.pay(wanted)
    }

    /// Until the state is there, or nobody listens.
    fn waits(&self) {
        drop(self.more.wait_while(lock(&self.credit), |c| c.is_some() && self.follows.load(Ordering::Acquire)));
    }

    fn pay(&self, wanted: usize) -> Option<usize> {
        let mut credit = self.more.wait_while(lock(&self.credit), |c| *c == Some(0)).unwrap_or_else(PoisonError::into_inner);
        let left = credit.as_mut()?;
        let spent = wanted.min(*left).min(PIECE);
        *left -= spent;
        Some(spent)
    }
}

struct Reader(Arc<Passing>);

impl Sink for Reader {
    fn output(&mut self, mut printed: &[u8]) {
        let passing = &self.0;
        {
            let mut screen = lock(&passing.screen);
            screen.advance(printed);
            // Whoever shows it hears of them, and answers.
            screen.take_events();
            screen.take_replies();
        }
        while !printed.is_empty() {
            let Some(spent) = passing.spend(printed.len()) else { return };
            let (piece, rest) = printed.split_at(spent);
            passing.line.write(bytes(passing.shell, piece));
            printed = rest;
        }
        passing.looks.at(passing.shell);
    }

    fn exited(&mut self, code: u32) {
        self.0.waits();
        let _ = self.0.say(&News::Exited { code }, &[]);
    }
}

type Shells = Mutex<HashMap<u64, Shown>>;

struct Relay<'a> {
    host: &'a dyn Host,
    line: Writer,
    shells: Arc<Shells>,
    /// Those that somebody asked for before they were among the shells. Looked at and changed only
    /// while those are locked.
    missed: Arc<Mutex<Vec<u64>>>,
    looks: Arc<Looks>,
}

/// Never waits for the line, which may be dead without anybody knowing. What waits to be
/// written is bounded, as shells print on credit.
fn begun(to: impl Write + Send + 'static) -> Result<Writer> {
    let line = Writer::to(to)?;
    line.write(BEGIN);
    Ok(line)
}

/// Serves whoever is at the other end of the line until it ends, and then leaves the shells.
pub fn relay(host: &dyn Host, mut from: impl Read, to: impl Write + Send + 'static) -> Result<()> {
    let relay = Relay { host, line: begun(to)?, shells: Arc::default(), missed: Arc::default(), looks: Arc::default() };
    let watching = (relay.looks.clone(), Arc::downgrade(&relay.shells));
    let watcher = thread::Builder::new().name("watch".into()).stack_size(128 << 10).spawn(move || watch(&watching.0, &watching.1))?;
    let (shells, missed) = (Arc::downgrade(&relay.shells), relay.missed.clone());
    host.yields(Box::new(move |number| {
        // The one who asks may be the same person, whose line broke without a word here.
        let Some(shells) = shells.upgrade() else { return };
        let mut shells = lock(&shells);
        let Some(shell) = shells.iter().find(|(_, s)| s.source.number() == Some(number)).map(|s| *s.0) else {
            // It may be on its way here, and nobody asks twice.
            return lock(&missed).push(number);
        };
        let shown = shells.remove(&shell);
        drop(shells);
        shown.into_iter().for_each(Shown::give_up);
    }));
    let ended = relay.listen(&mut from);
    lock(&relay.looks.due).over = true;
    relay.looks.some.notify_all();
    let shells: Vec<_> = lock(&relay.shells).drain().map(|s| s.1).collect();
    // All at once are told, or one whose thread waits for the line would hold up the rest.
    shells.iter().for_each(|s| s.passing.hush());
    shells.into_iter().for_each(|s| s.leave());
    let _ = watcher.join();
    ended
}

/// Tells what runs in a shell and where, once it came to rest after printing.
fn watch(looks: &Looks, shells: &Weak<Shells>) {
    loop {
        let idle = |due: &mut Due| !due.over && due.shells.is_empty();
        let due = looks.some.wait_while(lock(&looks.due), idle).unwrap_or_else(PoisonError::into_inner);
        let (mut due, _) = looks.some.wait_timeout_while(due, REST, |due| !due.over).unwrap_or_else(PoisonError::into_inner);
        let Some(shells) = shells.upgrade().filter(|_| !due.over) else { return };
        let (printed, any_folder) = (std::mem::take(&mut due.shells), due.any_folder);
        drop(due);
        for shell in printed {
            let mut shells = lock(&shells);
            let Some(shown) = shells.get_mut(&shell) else { continue };
            let now = (shown.source.running(), shown.source.directory().filter(|d| any_folder || d.to_str().is_some()));
            if shown.said != now {
                shown.said = now.clone();
                let passing = shown.passing.clone();
                drop(shells);
                let _ = passing.say(&News::Now { running: now.0, directory: now.1 }, &[]);
            }
        }
    }
}

impl Shown {
    /// Somebody else is to have it.
    fn give_up(self) {
        let _ = self.passing.say(&News::Exited { code: 0 }, &[]);
        self.leave();
    }

    fn leave(self) {
        self.passing.hush();
        let Self { source, passing, .. } = self;
        let parts = source.takes_parts();
        source.leave(&mut || state_of(&mut lock(&passing.screen), parts));
    }
}

impl Relay<'_> {
    fn listen(&self, from: &mut impl Read) -> Result<()> {
        while let Some((shell, frame)) = next(from)? {
            match frame {
                Frame::Say(order, _) => {
                    if let Err(why) = self.obey(shell, order) {
                        self.line.write(say(shell, &News::Refused { why: format!("{why:#}") }, &[])?);
                    }
                }
                Frame::Bytes(typed) => {
                    if let Some(shown) = lock(&self.shells).get(&shell) {
                        shown.source.writer().write(typed);
                    }
                }
                Frame::Credit(read) => {
                    if let Some(shown) = lock(&self.shells).get(&shell) {
                        shown.passing.give(read);
                    }
                }
            }
        }
        Ok(())
    }

    fn obey(&self, shell: u64, order: Order) -> Result<()> {
        match order {
            Order::Hello { language, any_folder, parts, .. } => {
                let mut due = lock(&self.looks.due);
                (due.any_folder, due.parts) = (any_folder, parts);
                drop(due);
                // Both sides look, so that each can name the older one.
                self.line.write(say(shell, &News::Hello { language: LANGUAGE, version: env!("CARGO_PKG_VERSION").into(), clears: true, holds: true }, &[])?);
                if language != LANGUAGE {
                    bail!("app versions on this computer and the remote host do not match. Use the same version.");
                }
            }
            Order::Start { spec, size } => {
                self.is_free(shell)?;
                let passing = Passing::new(shell, size, &self.line, &self.looks);
                let reader = Reader(passing.clone());
                let source = self.host.start(&spec, size, Box::new(move |_: Writer| Box::new(reader)))?;
                passing.say(&News::Started { number: source.number() }, &[])?;
                self.show(shell, source, passing);
            }
            Order::Take { number } => {
                self.is_free(shell)?;
                // Only who asks from now on wants it from here.
                let shells = lock(&self.shells);
                lock(&self.missed).retain(|n| *n != number);
                drop(shells);
                let (line, looks) = (self.line.clone(), self.looks.clone());
                let given = Arc::new(Mutex::new(None));
                let give = given.clone();
                let source = self.host.take(number, Box::new(move |state, _| {
                    let passing = Passing::new(shell, state.size, &line, &looks);
                    let mut screen = lock(&passing.screen);
                    // As many as there were, until it is said how many there are to be.
                    screen.set_scrollback(usize::MAX);
                    screen.go_on(state.bytes);
                    let held = screen.grid().scrollback();
                    screen.set_scrollback(held.max(LINES));
                    drop(screen);
                    // Before anything that is printed from now on.
                    let taken = |more| News::Taken { number, size: state.size, blank: state.blank, more };
                    if state.bytes.len() <= AHEAD {
                        let _ = passing.say(&taken(false), state.bytes);
                    } else if lock(&passing.looks.due).parts {
                        let _ = passing.say(&taken(true), &[]);
                        *lock(&passing.credit) = Some(AHEAD);
                        passing.follows.store(true, Ordering::Release);
                        let (sends, rest) = (passing.clone(), state.bytes.to_vec());
                        // A thread for as long as that takes, as whoever listens must not wait for credit.
                        let begun = thread::Builder::new().name("state".into()).stack_size(128 << 10).spawn(move || sends.follow(&rest));
                        if begun.is_err() {
                            // It is there at least, and nobody waits for the rest.
                            let _ = passing.say(&News::More { last: true }, &[]);
                            *lock(&passing.credit) = Some(CREDIT);
                            passing.follows.store(false, Ordering::Release);
                        }
                    } else if state.bytes.len() <= PART {
                        let _ = passing.say(&taken(false), state.bytes);
                    } else {
                        // One of before takes as much as one message holds.
                        let fits = state_of(&mut lock(&passing.screen), false);
                        let _ = passing.say(&taken(false), &fits);
                    }
                    *lock(&give) = Some(passing.clone());
                    Box::new(Reader(passing))
                }))?;
                let passing = lock(&given).take().context("nobody was told of it")?;
                self.show(shell, source, passing);
            }
            Order::Resize { size } => {
                if let Some(shown) = lock(&self.shells).get(&shell) {
                    shown.passing.resize(size);
                    shown.source.resize(size)?;
                }
            }
            Order::Clear { screen_too } => {
                if let Some(shown) = lock(&self.shells).get(&shell) {
                    lock(&shown.passing.screen).clear(screen_too);
                    shown.source.clear(screen_too);
                }
            }
            Order::Hold { lines } => {
                if let Some(shown) = lock(&self.shells).get(&shell) {
                    lock(&shown.passing.screen).set_scrollback(lines);
                    shown.source.hold(lines);
                }
            }
            Order::Leave => {
                let shown = lock(&self.shells).remove(&shell);
                shown.into_iter().for_each(Shown::leave);
            }
            Order::End => {
                let shown = lock(&self.shells).remove(&shell);
                shown.iter().for_each(|s| s.passing.hush());
            }
            Order::Keep { windows } => self.host.keep(&windows),
            Order::SetDown { windows, shells } => self.host.set_down(&windows, &shells),
            Order::List => {
                let shells = self.host.left();
                let kept = if shells.is_empty() { Vec::new() } else { self.host.kept() };
                self.line.write(say(shell, &News::Left { shells, kept }, &[])?);
            }
        }
        Ok(())
    }

    fn is_free(&self, shell: u64) -> Result<()> {
        if lock(&self.shells).contains_key(&shell) {
            bail!("the number {shell} is in use");
        }
        Ok(())
    }

    fn show(&self, shell: u64, source: Box<dyn Source>, passing: Arc<Passing>) {
        let (number, shown) = (source.number(), Shown { source, passing, said: (None, None) });
        let mut shells = lock(&self.shells);
        let mut missed = lock(&self.missed);
        if let Some(at) = missed.iter().position(|n| Some(*n) == number) {
            missed.swap_remove(at);
            drop((missed, shells));
            return shown.give_up();
        }
        shells.insert(shell, shown);
        drop((missed, shells));
        // One that was taken up may say nothing for hours, and is in a folder all the same.
        self.looks.at(shell);
    }
}
