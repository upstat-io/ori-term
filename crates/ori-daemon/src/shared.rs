//! A shell that several windows show. The daemon reads it and passes on what it prints, each
//! view by a thread of its own, so that one that reads slowly keeps nobody waiting.

use crate::server::{cell, cells, screen};
use crate::state_of;
use crate::system::Note;
use crate::views::{Counts, Due, News, Views};
use crate::wire::{ShellId, Tell};
use anyhow::Result;
use ori_pty::{Input, Session, Sink, Size, Source, Terminal, Writer};
use std::collections::HashMap;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// How much a view may be sent ahead of what it has read. That is all that waits for a slow one.
pub const AHEAD: usize = 256 << 10;

/// The longest that is sent in one piece.
const PIECE: usize = 16 << 10;

/// What goes to a view.
pub struct Out {
    pub tell: Tell,
    pub rest: Arc<[u8]>,
    pub handed: Option<(Terminal, Note)>,
}

impl From<Tell> for Out {
    fn from(tell: Tell) -> Self {
        Self { tell, rest: Arc::new([]), handed: None }
    }
}

pub struct Shared {
    terminal: Terminal,
    now: Mutex<Now>,
    /// A view has read some, or nobody waits for them any more.
    more: Condvar,
    session: Mutex<Option<Session>>,
    /// Hears what the program ended with.
    code: Mutex<Option<Sender<u32>>>,
}

pub struct Now {
    shell: ShellId,
    views: Views,
    /// What all of them show, for one that comes or could not keep up.
    screen: ori_vt::Terminal,
    lines: HashMap<u64, Sender<Out>>,
    /// All that ever showed it take what comes in parts.
    parts: bool,
    /// It is about to be read by somebody else, who gets the rest of what was read here.
    over: Option<Vec<u8>>,
}

impl Now {
    /// The window that showed it alone until now, and lacks nothing.
    pub fn begin(&mut self, id: u64, line: Sender<Out>, parts: bool, size: Size, watches: bool, counts: Counts) {
        let _ = line.send(Tell::Joined { shell: self.shell, pid: None }.into());
        self.lines.insert(id, line);
        self.parts &= parts;
        // It has the size of that one already.
        self.views.count(counts);
        for (id, news) in self.views.begin(id, size, watches).tell {
            if let News::Answers(on) = news {
                let _ = self.lines.get(&id).map(|line| line.send(Tell::Answers { on }.into()));
            }
        }
    }
}

struct Reader(Arc<Shared>);

impl Sink for Reader {
    fn output(&mut self, mut printed: &[u8]) {
        while !printed.is_empty() {
            let shared = &self.0;
            let waits = |now: &mut Now| now.over.is_none() && now.views.len() > 0 && now.views.room() == 0;
            let mut now = shared.more.wait_while(shared.now(), waits).unwrap_or_else(PoisonError::into_inner);
            let room = if now.over.is_some() || now.views.len() == 0 { usize::MAX } else { now.views.room() };
            let (piece, rest) = printed.split_at(printed.len().min(room).min(PIECE));
            now.screen.advance(piece);
            // The views hear of all that themselves, and one of them answers.
            now.screen.take_events();
            now.screen.take_replies();
            match &mut now.over {
                Some(rest) => rest.extend(piece),
                None => {
                    let due = now.views.printed(piece.len());
                    shared.tell(&mut now, due, piece);
                }
            }
            printed = rest;
        }
    }

    fn exited(&mut self, code: u32) {
        let now = self.0.now();
        if now.over.is_some() {
            // Whoever has it next finds that out, and is told the right number.
            return;
        }
        for line in now.lines.values() {
            let _ = line.send(Tell::Exited { shell: now.shell, code }.into());
        }
    }
}

/// What is left when it is shown by several no more.
#[derive(Default)]
pub struct Rest {
    /// All that it holds.
    pub state: Vec<u8>,
    /// What the terminal has not taken of what was typed.
    pub typed: Vec<u8>,
    /// It was cleared since, and whether the screen was too.
    pub cleared: Option<bool>,
}

impl Shared {
    /// Reads it from here on. `state` is what it held when it was read last. Nothing is passed on
    /// before `first` is done, which is told how to add a view.
    pub fn new(shell: ShellId, terminal: &Terminal, pid: Option<u32>, size: Size, state: &[u8], lines: usize, first: impl FnOnce(&mut Now)) -> Result<Arc<Self>> {
        let screen = screen(size, cell(size), state, lines);
        let now = Now { shell, views: Views::new(size, Counts::default(), AHEAD), screen, lines: HashMap::new(), parts: true, over: None };
        let (tell, code) = channel();
        let shared = Arc::new(Self { terminal: terminal.copy()?, now: Mutex::new(now), more: Condvar::new(), session: Mutex::default(), code: Mutex::new(Some(tell)) });
        let reader = Reader(shared.clone());
        let mut now = shared.now();
        *lock(&shared.session) = Some(Session::over(terminal.copy()?, pid, code, |_| reader)?);
        first(&mut now);
        drop(now);
        Ok(shared)
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        lock(&self.now)
    }

    /// Does what is due, and passes on `piece` to those who are to get it.
    fn tell(&self, now: &mut Now, due: Due, piece: &[u8]) {
        if let Some(size) = due.size {
            // One that is just ending needs none.
            let _ = self.terminal.resize(size);
            now.screen.resize(cells(size), cell(size));
        }
        let mut state: Option<Arc<[u8]>> = None;
        let mut printed: Option<Arc<[u8]>> = None;
        for (id, news) in due.tell {
            let out = match news {
                News::Bytes => Out { rest: printed.get_or_insert_with(|| Arc::from(piece)).clone(), ..Tell::Printed.into() },
                News::State => {
                    let size = now.views.size();
                    let state = state.get_or_insert_with(|| Arc::from(state_of(&mut now.screen, now.parts)));
                    Out { rest: state.clone(), ..Tell::Again { size }.into() }
                }
                News::Size(size) => Tell::Resized { size }.into(),
                News::Answers(on) => Tell::Answers { on }.into(),
            };
            // One that has gone is about to be taken away.
            let _ = now.lines.get(&id).map(|line| line.send(out));
        }
    }

    /// Changes who shows it, or how.
    pub fn change(&self, with: impl FnOnce(&mut Views) -> Due) {
        let mut now = self.now();
        let due = with(&mut now.views);
        self.tell(&mut now, due, &[]);
        drop(now);
        self.more.notify_all();
    }

    pub fn join(&self, id: u64, line: Sender<Out>, parts: bool, with: impl FnOnce(&mut Views) -> Due) {
        let mut now = self.now();
        now.lines.insert(id, line);
        now.parts &= parts;
        drop(now);
        self.change(with);
    }

    /// One shows it no more. Gives how many still do.
    pub fn part(&self, id: u64) -> usize {
        self.now().lines.remove(&id);
        self.change(|views| views.leave(id));
        self.now().views.len()
    }

    /// The one that shows it alone, or None in it if nobody does.
    pub fn is_left(&self) -> Option<Option<u64>> {
        let now = self.now();
        if now.views.len() == 0 { Some(None) } else { now.views.alone().map(Some) }
    }

    /// Whether what is typed there is for the shell.
    pub fn may_type(&self, id: u64) -> bool {
        self.now().views.may_type(id)
    }

    /// Passes on what was typed in a view, unless that only watches.
    pub fn typed(&self, id: u64, bytes: &[u8], answer: bool) {
        if !self.may_type(id) {
            return;
        }
        let writer = lock(&self.session).as_ref().map(Source::writer);
        if answer {
            return writer.into_iter().for_each(|w| w.answer(bytes.into()));
        }
        // Its size counts from here on, so that the answer to this is made for it.
        self.change(|views| views.typed(id));
        writer.into_iter().for_each(|w| w.write(bytes));
    }

    /// The person has cleared it in a view, which has done so itself. Whoever only watches clears
    /// nothing for others.
    pub fn clear(&self, id: u64, screen_too: bool) {
        let mut now = self.now();
        if !now.views.may_type(id) {
            return;
        }
        now.screen.clear(screen_too);
        let due = now.views.changed(id);
        self.tell(&mut now, due, &[]);
    }

    pub fn hold(&self, lines: usize) {
        self.now().screen.set_scrollback(lines);
    }

    /// The program has ended. The views are told once all that it printed is there.
    pub fn ended(&self, code: u32) {
        let _ = lock(&self.code).take().map(|tell| tell.send(code));
    }

    /// Reads no more. The view that is left, if any, has all that was read, and goes on from there.
    pub fn finish(&self) -> Rest {
        self.now().over = Some(Vec::new());
        self.more.notify_all();
        // The program may have ended, and whoever knows with what waits for this to be done.
        drop(lock(&self.code).take());
        let typed = Arc::new(Mutex::new(Vec::new()));
        if let Some(session) = lock(&self.session).take() {
            let takes = typed.clone();
            turn(&session.writer(), move |bytes, _| lock(&takes).extend(bytes));
            session.stop();
        }
        let mut now = self.now();
        let rest = now.over.take().unwrap_or_default();
        if let Some(id) = now.views.alone() {
            let due = if now.views.keeps_up(id) { vec![(id, News::Bytes)] } else { vec![(id, News::State)] };
            let due = due.into_iter().filter(|d| d.1 == News::State || !rest.is_empty()).collect();
            self.tell(&mut now, Due { size: None, tell: due }, &rest);
        }
        let state = state_of(&mut now.screen, true);
        let typed = std::mem::take(&mut *lock(&typed));
        Rest { state, typed, cleared: None }
    }
}

#[cfg(unix)]
fn turn(writer: &Writer, to: impl Fn(Vec<u8>, Input) + Send + Sync + 'static) {
    writer.turn(to);
}

/// There a thread of its own writes, and goes on until it is done.
#[cfg(windows)]
fn turn(_: &Writer, _: impl Fn(Vec<u8>, Input) + Send + Sync + 'static) {}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}
