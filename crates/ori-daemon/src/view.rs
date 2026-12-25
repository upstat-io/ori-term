//! A shell in a window, which shows it alone or beside others. Alone, the window reads its
//! terminal itself. With others the daemon does, and all goes over a line of its own: what is
//! printed, and what is typed. Whoever has the shell here notices nothing of the change but
//! what [`Sink`] is told.

use crate::client::hello;
use crate::shared::AHEAD;
use crate::system::{self, Line, Note};
use crate::views::{Counts, PARTS};
use crate::wire::{Ask, PROTOCOL, ShellId, Tell, With, receive, send};
use anyhow::{Context, Result, bail};
use ori_pty::{HearOn, Input, Session, Sink, Size, Source, State, Terminal, Writer};
use std::net::Shutdown;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::{self, JoinHandle};

/// All shells that one window has of one daemon.
pub struct Bodies {
    socket: PathBuf,
    of: Mutex<Of>,
}

#[derive(Default)]
struct Of {
    /// The number of its first line.
    window: Option<u64>,
    counts: Counts,
    all: Vec<Weak<Body>>,
    /// Those that are asked for before they are here.
    early: Vec<ShellId>,
}

pub struct Body {
    id: ShellId,
    now: Mutex<Now>,
    way: Way,
    /// Somebody changes from alone to beside others.
    changing: Mutex<()>,
    /// Whoever had it here has let go of it.
    closed: AtomicBool,
    /// Its line has ended, and with it what the daemon knew.
    gone: AtomicBool,
    /// Says to the other windows that this one reads on without a daemon.
    claim: Mutex<Option<PathBuf>>,
}

struct Now {
    /// Reads it, or is only asked about it while the daemon reads. None if it has no terminal.
    session: Option<Session>,
    note: Option<Note>,
    /// Once there were others.
    line: Option<Arc<Mutex<Line>>>,
    /// There are others.
    shared: bool,
    watches: bool,
    /// The writer that was given out first goes the [`Way`] now.
    turned: bool,
    /// The one its window wants.
    size: Size,
    follows: Option<JoinHandle<()>>,
}

/// Where what is typed goes, in the order in which it is typed.
type Way = Arc<(Mutex<To>, Condvar)>;

enum To {
    Terminal(Writer),
    Daemon(Arc<Mutex<Line>>),
    /// Kept until it is known which of the two it is.
    Waits(Vec<(Vec<u8>, Input)>),
    /// Neither will take it.
    Nowhere,
}

fn type_to(to: &mut To, bytes: Vec<u8>, from: Input) {
    match to {
        To::Terminal(writer) if from == Input::Answer => writer.answer(bytes),
        To::Terminal(writer) => writer.write(bytes),
        To::Daemon(line) => {
            let sent = send(&lock(line), &Ask::Typed { answer: from == Input::Answer }, With { rest: &bytes, handed: None });
            if sent.is_err() {
                // The daemon has just died, and this window may be the one that reads on.
                *to = To::Waits(vec![(bytes, from)]);
            }
        }
        To::Waits(all) => all.push((bytes, from)),
        To::Nowhere => {}
    }
}

/// All that waited goes there first.
fn turn(way: &Way, mut to: To) {
    let mut now = lock(&way.0);
    if let To::Waits(all) = &mut *now {
        std::mem::take(all).into_iter().for_each(|(bytes, from)| type_to(&mut to, bytes, from));
    }
    *now = to;
    way.1.notify_all();
}

fn into(way: &Way) -> impl Fn(Vec<u8>, Input) + Send + Sync + 'static {
    let way = way.clone();
    move |bytes, from| type_to(&mut lock(&way.0), bytes, from)
}

impl Bodies {
    pub fn new(socket: &Path) -> Self {
        Self { socket: socket.into(), of: Mutex::default() }
    }

    pub fn window(&self, line: Option<u64>) {
        lock(&self.of).window = line;
    }

    pub fn count(&self, counts: Counts) {
        lock(&self.of).counts = counts;
        self.all().iter().for_each(|b| b.say(&Ask::Count { counts }));
    }

    fn all(&self) -> Vec<Arc<Body>> {
        lock(&self.of).all.iter().filter_map(Weak::upgrade).collect()
    }

    /// As if this process had died.
    pub fn cut(&self) {
        for body in self.all() {
            let line = lock(&body.now).line.clone();
            if let Some(line) = line {
                body.closed.store(true, Ordering::Release);
                let _ = lock(&line).shutdown(Shutdown::Both);
            }
        }
    }

    fn add(&self, body: &Arc<Body>) {
        let mut of = lock(&self.of);
        of.all.retain(|b| b.strong_count() > 0);
        of.all.push(Arc::downgrade(body));
    }

    /// One that the window reads itself.
    pub fn held(self: &Arc<Self>, id: ShellId, session: Session, note: Note, size: Size) -> Arc<Body> {
        let way = Way::new((Mutex::new(To::Terminal(session.writer())), Condvar::new()));
        let now = Now { session: Some(session), note: Some(note), line: None, shared: false, watches: false, turned: false, size, follows: None };
        let body = Arc::new(Body { id, now: Mutex::new(now), way, changing: Mutex::default(), closed: AtomicBool::new(false), gone: AtomicBool::new(false), claim: Mutex::default() });
        self.add(&body);
        let mut of = lock(&self.of);
        let asked = of.early.iter().position(|e| *e == id).map(|at| of.early.remove(at));
        drop(of);
        if asked.is_some() {
            self.begin(&body);
        }
        body
    }

    /// Others are to show it as well. False if that cannot be.
    pub fn share(self: &Arc<Self>, id: ShellId) -> bool {
        let mut of = lock(&self.of);
        let held = of.all.iter().filter_map(Weak::upgrade).find(|b| b.id == id && lock(&b.now).line.is_none());
        let Some(body) = held else {
            of.early.push(id);
            return true;
        };
        drop(of);
        self.begin(&body)
    }

    /// Changes by a thread of its own, as whoever hears the shell may take its time.
    fn begin(self: &Arc<Self>, body: &Arc<Body>) -> bool {
        let (bodies, of) = (self.clone(), body.clone());
        let mut now = lock(&body.now);
        let follows = thread::Builder::new().name("view".into()).stack_size(256 << 10).spawn(move || {
            if let Next::Follows(follower) = of.share(&bodies, None) {
                follower.run(&bodies);
            }
        });
        now.follows = follows.ok();
        now.follows.is_some()
    }

    /// A line of its own to the daemon, on which one shell is spoken of.
    fn line(&self) -> Result<(Line, Counts)> {
        let (window, counts) = {
            let of = lock(&self.of);
            (of.window, of.counts)
        };
        let line = system::connect(&self.socket)?;
        send(&line, &hello(PROTOCOL, window), With::default())?;
        match hear(&line)?.0 {
            Tell::Hello { .. } => Ok((line, counts)),
            other => bail!("the daemon said {other:?}"),
        }
    }

    pub fn join(self: &Arc<Self>, id: ShellId, size: Size, watches: bool, hears: HearOn) -> Result<(Arc<Body>, Writer)> {
        let (line, counts) = self.line()?;
        send(&line, &Ask::Join { shell: id, size, watches, counts }, With::default())?;
        let (mut session, mut note, mut answers) = (None, None, false);
        let (state, at) = loop {
            let (tell, rest, handed) = hear(&line)?;
            match tell {
                Tell::Joined { pid, .. } => {
                    if let Some((terminal, with)) = handed {
                        (session, note) = (Some(Session::beside(terminal, pid)?), Some(with));
                    }
                }
                Tell::Answers { on } => answers = on,
                Tell::Again { size } => break (rest, size),
                Tell::Resized { .. } => {}
                other => bail!("the daemon said {other:?}"),
            }
        };
        let speaks = Arc::new(Mutex::new(line.try_clone()?));
        let way = Way::new((Mutex::new(To::Daemon(speaks.clone())), Condvar::new()));
        let input = Writer::through(into(&way));
        let mut sink = hears(State { bytes: &state, size: at, blank: false, redraws: false }, input.clone());
        sink.answers(answers);
        let now = Now { session, note, line: Some(speaks), shared: true, watches, turned: true, size, follows: None };
        let body = Arc::new(Body { id, now: Mutex::new(now), way, changing: Mutex::default(), closed: AtomicBool::new(false), gone: AtomicBool::new(false), claim: Mutex::default() });
        let follower = Follower { body: body.clone(), line, sink: Some(sink), code: None, answers, size: at, read: 0, alone: None };
        let bodies = self.clone();
        let follows = thread::Builder::new().name("view".into()).stack_size(256 << 10).spawn(move || follower.run(&bodies))?;
        lock(&body.now).follows = Some(follows);
        self.add(&body);
        Ok((body, input))
    }
}

/// What it says, what came with it, and a terminal if there was one.
type Said = (Tell, Vec<u8>, Option<(Terminal, Note)>);

/// Reads what the daemon says next, which must be something.
fn hear(line: &Line) -> Result<Said> {
    let said = receive::<Tell>(line)?.context("background session service has stopped")?;
    match said.message? {
        Tell::Refused { why } => bail!(why),
        tell => Ok((tell, said.rest, said.handed)),
    }
}

impl Body {
    /// Asks the terminal something, if there is one here.
    pub fn ask<T>(&self, what: impl FnOnce(&Session) -> T) -> Option<T> {
        lock(&self.now).session.as_ref().map(what)
    }

    /// Whether the daemon still knows it, if that shows on a line of its own.
    pub fn is_known(&self) -> Option<bool> {
        lock(&self.now).line.as_ref().map(|_| !self.gone.load(Ordering::Acquire))
    }

    pub fn note(&self, manner: &[u8]) {
        // Without it a shell is only less at home after its window died.
        let _ = lock(&self.now).note.as_ref().map(|n| n.write(manner));
    }

    /// Only for one that others show too.
    pub fn say(&self, ask: &Ask) {
        let now = lock(&self.now);
        if let Some(line) = now.line.as_ref().filter(|_| now.shared) {
            let _ = send(&lock(line), ask, With::default());
        }
    }

    pub fn watch(&self, on: bool) {
        lock(&self.now).watches = on;
        self.say(&Ask::Watch { on });
    }

    pub fn resize(&self, size: Size) -> Result<()> {
        let mut now = lock(&self.now);
        now.size = size;
        match &now.line {
            Some(line) if now.shared => send(&lock(line), &Ask::Resize { shell: self.id, size }, With::default()),
            _ => now.session.as_ref().map_or(Ok(()), |s| s.resize(size)),
        }
    }

    /// Lets go of it so that it runs on, and says whether it does. None if the daemon has to be
    /// told on the line of the window.
    pub fn leave(&self, state: &mut dyn FnMut() -> Vec<u8>) -> Option<bool> {
        let changing = lock(&self.changing);
        let mut now = lock(&self.now);
        let (line, shared) = (now.line.clone(), now.shared);
        if line.is_some() && !shared {
            drop(now);
            // What was typed before others left is still on its way back.
            let waits = |to: &mut To| matches!(to, To::Waits(_));
            drop(self.way.1.wait_while(lock(&self.way.0), waits).unwrap_or_else(PoisonError::into_inner));
            now = lock(&self.now);
        }
        self.closed.store(true, Ordering::Release);
        let (session, follows) = (now.session.take(), now.follows.take());
        drop(now);
        if !shared {
            session.into_iter().for_each(Session::stop);
        }
        let left = line.map(|line| {
            // Others print on, so what the daemon has is newer than what is here.
            let state = if shared { Vec::new() } else { state() };
            let line = lock(&line);
            let left = send(&line, &Ask::Leave { shell: self.id }, With { rest: &state, handed: None }).is_ok();
            let _ = line.shutdown(Shutdown::Write);
            left
        });
        drop(changing);
        // It ends once the daemon has done all that, as what is told on another line may
        // build on it.
        let _ = follows.map(JoinHandle::join);
        left
    }

    /// Closes it. False if the daemon has to be told on the line of the window.
    pub fn end(&self) -> bool {
        let mut now = lock(&self.now);
        self.closed.store(true, Ordering::Release);
        now.session = None;
        now.line.as_ref().is_some_and(|line| {
            self.say_end(&lock(line));
            true
        })
    }

    fn say_end(&self, line: &Line) {
        let _ = send(line, &Ask::End { shell: self.id }, With::default());
        let _ = line.shutdown(Shutdown::Write);
    }

    /// Hands the terminal to the daemon, which reads it for all from here on. `again` is there
    /// if that was so before.
    fn share(self: Arc<Self>, bodies: &Bodies, again: Option<(&Line, &Lent)>) -> Next {
        let _changing = lock(&self.changing);
        let line = again.map(|a| a.0);
        let keeps = || {
            // Whoever lets go of it says so, and then it is free for others.
            if self.closed.load(Ordering::Acquire) {
                return;
            }
            let on = line.and_then(|l| l.try_clone().ok()).map_or_else(|| bodies.line().map(|l| l.0), Ok);
            let _ = on.map(|on| send(&on, &Ask::Keeps { shell: self.id }, With::default()));
        };
        let taken = {
            let mut now = lock(&self.now);
            let terminal = now.session.as_ref().and_then(Session::terminal).filter(|_| !self.closed.load(Ordering::Acquire));
            terminal.and_then(|terminal| {
                let pid = now.session.as_ref()?.pid();
                let beside = Session::beside(terminal.copy().ok()?, pid).ok()?;
                let turned = std::mem::replace(&mut now.turned, true);
                Some((terminal, pid, now.session.replace(beside)?, turned))
            })
        };
        let Some((terminal, pid, reads, turned)) = taken else {
            keeps();
            return Next::Ended(None);
        };
        // The writer ends with the one who reads, so nothing more goes there.
        if turned {
            let mut to = lock(&self.way.0);
            let waits = Arc::new(Mutex::new(Vec::new()));
            let all = waits.clone();
            reads.writer().turn(move |bytes, from| lock(&all).push((bytes, from)));
            *to = To::Waits(std::mem::take(&mut lock(&waits)));
        } else {
            *lock(&self.way.0) = To::Waits(Vec::new());
            reads.writer().turn(into(&self.way));
        }
        // Whoever hears it may take its time, and is asked for nothing meanwhile.
        let stopped = reads.stop_for();
        let goes = stopped.is_some();
        let (mut sink, code) = match (again, stopped) {
            (Some((_, lent)), _) => (lock(&lent.0).take(), None),
            (None, stopped) => stopped.map_or((None, None), |(sink, code)| (Some(sink), Some(code))),
        };
        let Some(mut sink) = sink.take_if(|_| goes) else {
            turn(&self.way, To::Nowhere);
            keeps();
            return Next::Ended(sink);
        };
        let mut ended = None;
        let given = sink.state().context("it cannot be shown elsewhere").and_then(|state| self.give(bodies, line, &state, &mut ended));
        let given = given.and_then(|(line, size)| Ok((Arc::new(Mutex::new(line.try_clone()?)), line, size)));
        match given {
            Ok((speaks, line, size)) => {
                let mut now = lock(&self.now);
                (now.line, now.shared) = (Some(speaks.clone()), true);
                if self.closed.load(Ordering::Acquire) {
                    self.say_end(&lock(&speaks));
                } else if now.size != size {
                    let _ = send(&lock(&speaks), &Ask::Resize { shell: self.id, size: now.size }, With::default());
                }
                turn(&self.way, To::Daemon(speaks));
                drop(now);
                let body = self.clone();
                Next::Follows(Follower { body, line, sink: Some(sink), code, answers: true, size, read: 0, alone: None })
            }
            Err(_) => {
                let next = match code {
                    Some(code) => {
                        self.read(terminal, pid, code, sink);
                        Next::Ended(None)
                    }
                    None => {
                        let alone = self.alone(terminal, pid, sink);
                        if let Some(alone) = &alone {
                            turn(&self.way, To::Terminal(alone.writer.clone()));
                            let _ = ended.map(|code| alone.tells.send(code));
                        }
                        Next::Reads(alone)
                    }
                };
                keeps();
                next
            }
        }
    }

    /// `ended` is what the program ended with, if that is said meanwhile.
    fn give(&self, bodies: &Bodies, line: Option<&Line>, state: &[u8], ended: &mut Option<u32>) -> Result<(Line, Size)> {
        let (line, counts) = match line {
            Some(line) => (line.try_clone()?, lock(&bodies.of).counts),
            None => bodies.line()?,
        };
        let (size, watches) = {
            let now = lock(&self.now);
            (now.size, now.watches)
        };
        send(&line, &Ask::Give { shell: self.id, size, watches, counts }, With { rest: state, handed: None })?;
        loop {
            match hear(&line)?.0 {
                Tell::Joined { .. } => return Ok((line, size)),
                // Then nothing comes of this.
                Tell::Exited { code, .. } => *ended = Some(code),
                // What was on its way still.
                Tell::Yours => {}
                other => bail!("the daemon said {other:?}"),
            }
        }
    }

    /// Reads it here again. What is typed goes there at once.
    fn read(&self, terminal: Terminal, pid: Option<u32>, code: Receiver<u32>, sink: impl Sink) {
        if let Some(writer) = self.reads(terminal, pid, code, sink) {
            turn(&self.way, To::Terminal(writer));
        }
    }

    /// Reads it here, so that it can be handed back.
    fn alone(&self, terminal: Terminal, pid: Option<u32>, sink: Box<dyn Sink>) -> Option<Alone> {
        let (tells, code) = channel();
        let lent = Lent(Arc::new(Mutex::new(Some(sink))), Arc::default());
        let writer = self.reads(terminal, pid, code, lent.clone())?;
        Some(Alone { tells, writer, lent, ended: false })
    }

    fn reads(&self, terminal: Terminal, pid: Option<u32>, code: Receiver<u32>, sink: impl Sink) -> Option<Writer> {
        let mut now = lock(&self.now);
        if self.closed.load(Ordering::Acquire) {
            return None;
        }
        let session = Session::over(terminal, pid, code, |_| sink).ok()?;
        let writer = session.writer();
        now.session = Some(session);
        now.shared = false;
        Some(writer)
    }
}

/// How it goes on with a shell that others wanted to see as well.
enum Next {
    Follows(Follower),
    /// It could not be, and the window reads on.
    Reads(Option<Alone>),
    /// The program has ended. Whoever is still here was not told with what.
    Ended(Option<Box<dyn Sink>>),
}

/// The window reads the shell itself after others have left it.
struct Alone {
    /// Hears what the program ends with, which is said on the line.
    tells: Sender<u32>,
    writer: Writer,
    lent: Lent,
    ended: bool,
}

/// Whoever hears a shell, given to the one who reads it until it is asked back. The end of the
/// program is told on the line on which it is asked back too, so the one cannot wait for the other.
#[derive(Clone)]
struct Lent(Arc<Mutex<Option<Box<dyn Sink>>>>, Arc<AtomicBool>);

impl Lent {
    fn with(&self, tell: impl FnOnce(&mut dyn Sink)) {
        if let Some(sink) = &mut *lock(&self.0) {
            tell(&mut **sink);
        }
    }
}

impl Sink for Lent {
    fn output(&mut self, bytes: &[u8]) {
        self.with(|s| s.output(bytes));
    }

    fn exited(&mut self, code: u32) {
        if !self.1.load(Ordering::Acquire) {
            self.with(|s| s.exited(code));
        }
    }
}

impl Body {
    /// Whether this is the window that reads on, which only the first is that asks. What the
    /// daemon said last cannot tell, as it may have died before all had heard it.
    fn claims(&self, bodies: &Bodies) -> bool {
        if lock(&self.now).watches {
            return false;
        }
        let path = bodies.socket.with_file_name(format!("reads-{}", self.id.0));
        let first = std::fs::File::create_new(&path).is_ok();
        if first {
            *lock(&self.claim) = Some(path);
        }
        first
    }
}

impl Drop for Body {
    fn drop(&mut self) {
        let _ = lock(&self.claim).take().map(std::fs::remove_file);
    }
}

/// Hears what the daemon says of one shell, until the line is closed.
struct Follower {
    body: Arc<Body>,
    line: Line,
    /// None while the window reads the shell itself.
    sink: Option<Box<dyn Sink>>,
    /// Who tells the end of the program, from the time before there were others.
    code: Option<Receiver<u32>>,
    answers: bool,
    /// What the sink was told last.
    size: Size,
    /// What the daemon does not know yet to be read.
    read: usize,
    alone: Option<Alone>,
}

impl Follower {
    fn run(mut self, bodies: &Bodies) {
        while let Ok(Some(said)) = receive::<Tell>(&self.line) {
            // One that is not known here says nothing that has to be done.
            let Ok(tell) = said.message else { continue };
            if self.body.closed.load(Ordering::Acquire) {
                continue;
            }
            let bytes = said.rest;
            match tell {
                Tell::Printed => {
                    self.sink.iter_mut().for_each(|s| s.output(&bytes));
                    self.read += bytes.len();
                    if self.read >= AHEAD / PARTS {
                        self.body.say(&Ask::Read { length: std::mem::take(&mut self.read) });
                    }
                }
                Tell::Again { size } => {
                    self.size = size;
                    self.sink.iter_mut().for_each(|s| s.again(State { bytes: &bytes, size, blank: false, redraws: false }));
                }
                Tell::Resized { size } => {
                    self.size = size;
                    self.sink.iter_mut().for_each(|s| s.resized(size));
                }
                Tell::Answers { on } => {
                    self.answers = on;
                    self.sink.iter_mut().for_each(|s| s.answers(on));
                }
                Tell::Exited { code, .. } => match &mut self.alone {
                    Some(alone) => {
                        alone.ended = true;
                        let _ = alone.tells.send(code);
                    }
                    None => self.sink.take().into_iter().for_each(|mut s| s.exited(code)),
                },
                Tell::Alone { .. } => self.alone(said.handed),
                Tell::Yours => {
                    if let Some(alone) = &self.alone {
                        alone.writer.write(bytes);
                        turn(&self.body.way, To::Terminal(alone.writer.clone()));
                    }
                }
                Tell::Share { .. } => {
                    // One that has ended needs no more.
                    let Some(Alone { tells, lent, .. }) = self.alone.take_if(|a| !a.ended) else { continue };
                    lent.1.store(true, Ordering::Release);
                    drop(tells);
                    match self.body.clone().share(bodies, Some((&self.line, &lent))) {
                        Next::Follows(next) => (self.sink, self.size, self.answers, self.read) = (next.sink, next.size, true, 0),
                        Next::Reads(alone) => self.alone = alone,
                        Next::Ended(sink) => self.sink = sink,
                    }
                }
                _ => {}
            }
        }
        self.lost(bodies);
    }

    fn alone(&mut self, handed: Option<(Terminal, Note)>) {
        let (Some((terminal, note)), Some(mut sink)) = (handed, self.sink.take()) else { return };
        // What is typed from here on waits for what was typed before.
        *lock(&self.body.way.0) = To::Waits(Vec::new());
        let size = {
            let mut now = lock(&self.body.now);
            now.note = Some(note);
            now.size
        };
        if size != self.size {
            self.size = size;
            let _ = terminal.resize(size);
            sink.resized(size);
        }
        self.read = 0;
        let pid = self.body.ask(Source::pid).flatten();
        self.alone = self.body.alone(terminal, pid, sink);
        if self.alone.is_none() {
            // The daemon reads it on once this line has ended.
            let _ = self.line.shutdown(Shutdown::Both);
            return;
        }
        let speaks = lock(&self.body.now).line.clone();
        speaks.into_iter().for_each(|line| drop(send(&lock(&line), &Ask::Got { shell: self.body.id }, With::default())));
    }

    /// The daemon is gone, or this one has let go. Without a daemon one of the windows reads on,
    /// or each would get a part of it.
    fn lost(mut self, bodies: &Bodies) {
        self.body.gone.store(true, Ordering::Release);
        if !self.body.closed.load(Ordering::Acquire)
            && let Some(mut sink) = self.sink.take()
        {
            let own = self.body.ask(|s| Some((s.terminal()?, s.pid()))).flatten();
            match own.filter(|_| self.body.claims(bodies)) {
                Some((terminal, pid)) => {
                    if !self.answers {
                        sink.answers(true);
                    }
                    self.body.read(terminal, pid, self.code.take().unwrap_or_else(|| channel().1), sink);
                }
                None => sink.lost(),
            }
        }
        if !matches!(*lock(&self.body.way.0), To::Terminal(_)) {
            turn(&self.body.way, self.alone.map_or(To::Nowhere, |a| To::Terminal(a.writer)));
        }
    }
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}
