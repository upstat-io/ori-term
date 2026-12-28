//! A shell in a window, which shows it alone or beside others. Alone, the window reads its
//! terminal itself. With others the daemon does, and all goes over a line of its own: what is
//! printed, and what is typed. Whoever has the shell here notices nothing of the change but
//! what [`Sink`] is told.

use crate::{LONG_PATIENCE, PACE, PATIENCE};
use crate::client::{Silent, hello, is_late};
use crate::shared::AHEAD;
use crate::system::{self, Line, Note};
use crate::views::{Counts, PARTS};
use crate::wire::{Ask, PROTOCOL, ShellId, Tell, With, receive, send};
use anyhow::{Context, Result, bail};
use ori_pty::{HearOn, Input, Session, Sink, Size, Source, State, Terminal, Writer};
use std::net::Shutdown;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

/// All shells that one window has of one daemon.
pub struct Bodies {
    socket: PathBuf,
    of: Mutex<Of>,
    /// The daemon did not answer in time, on any line. It is not waited for again until it does.
    quiet: Arc<AtomicBool>,
}

#[derive(Default)]
struct Of {
    /// The number of its first line.
    window: Option<u64>,
    /// The daemon can clear what it has of one.
    clears: bool,
    counts: Counts,
    all: Vec<Weak<Body>>,
    /// Those that are asked for before they are here.
    early: Vec<ShellId>,
}

pub struct Body {
    id: ShellId,
    now: Mutex<Now>,
    way: Way,
    /// The daemon knows what to do if it is cleared.
    clears: bool,
    /// Somebody changes from alone to beside others.
    changing: (Mutex<bool>, Condvar),
    /// As that of [`Bodies`].
    quiet: Arc<AtomicBool>,
    /// Whoever had it here has let go of it.
    closed: AtomicBool,
    /// The same, but it runs on. Only if that could not be said at once.
    leaves: AtomicBool,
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
    /// The state of it is on its way to the daemon. What is cleared meanwhile, and whether the
    /// screen is too, is said once it is there.
    given: Option<Option<bool>>,
    /// How much a copy is to hold, if that was said meanwhile.
    holds: Option<usize>,
    watches: bool,
    /// The writer that was given out first goes the [`Way`] now.
    turned: bool,
    /// The one its window wants.
    size: Size,
    /// The thread that hears of it. This ends with that.
    follows: Option<Receiver<()>>,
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
            if !speak(line, &Ask::Typed { answer: from == Input::Answer }, &bytes) {
                // The daemon has just died, and this window may be the one that reads on.
                *to = To::Waits(vec![(bytes, from)]);
            }
        }
        To::Waits(all) => all.push((bytes, from)),
        To::Nowhere => {}
    }
}

/// Says something of a shell that the daemon reads. If it cannot be said the line ends, as part of
/// it may have gone: the daemon loses only a view with that, and this window hears of it.
fn speak(line: &Mutex<Line>, ask: &Ask, rest: &[u8]) -> bool {
    let line = lock(line);
    let said = send(&line, ask, With { rest, handed: None }).is_ok();
    if !said {
        let _ = line.shutdown(Shutdown::Both);
    }
    said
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
    pub fn new(socket: &Path, quiet: Arc<AtomicBool>) -> Self {
        Self { socket: socket.into(), of: Mutex::default(), quiet }
    }

    fn body(&self, id: ShellId, now: Now, way: Way) -> Arc<Body> {
        Arc::new(Body { id, now: Mutex::new(now), way, clears: self.clears(), changing: Default::default(), quiet: self.quiet.clone(), closed: AtomicBool::new(false), leaves: AtomicBool::new(false), gone: AtomicBool::new(false), claim: Mutex::default() })
    }

    /// Remembers it if somebody has waited in vain.
    fn heed<T>(&self, done: Result<T>) -> Result<T> {
        done.map_err(|why| {
            if !is_late(&why) {
                return why;
            }
            self.quiet.store(true, Ordering::Release);
            Silent.into()
        })
    }

    pub fn window(&self, line: Option<u64>, clears: bool) {
        let mut of = lock(&self.of);
        (of.window, of.clears) = (line, clears);
    }

    fn clears(&self) -> bool {
        lock(&self.of).clears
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
        let with_line = |body: Arc<Body>| {
            let line = lock(&body.now).line.clone()?;
            Some((body, line))
        };
        let all: Vec<_> = self.all().into_iter().filter_map(with_line).collect();
        // One that still lived when the line of another ended would take the shell over.
        all.iter().for_each(|(body, _)| body.closed.store(true, Ordering::Release));
        for (_, line) in all {
            let _ = lock(&line).shutdown(Shutdown::Both);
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
        let now = Now { session: Some(session), note: Some(note), line: None, shared: false, given: None, holds: None, watches: false, turned: false, size, follows: None };
        let body = self.body(id, now, way);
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
        let (ends, follows) = channel();
        let begun = thread::Builder::new().name("view".into()).stack_size(256 << 10).spawn(move || {
            let _ends: Sender<()> = ends;
            if let Next::Follows(follower) = of.share(&bodies, None) {
                follower.run(&bodies);
            }
        });
        now.follows = begun.ok().map(|_| follows);
        now.follows.is_some()
    }

    /// A line of its own to the daemon, on which one shell is spoken of. What is asked there has to
    /// be answered in time until [`at_leisure`].
    fn line(&self) -> Result<(Line, Counts)> {
        if self.quiet.load(Ordering::Acquire) {
            return Err(Silent.into());
        }
        self.new_line()
    }

    /// The same though it did not answer before.
    fn new_line(&self) -> Result<(Line, Counts)> {
        let (window, counts) = {
            let of = lock(&self.of);
            (of.window, of.counts)
        };
        let greet = || {
            let line = system::connect(&self.socket)?;
            line.set_write_timeout(Some(PATIENCE))?;
            line.set_read_timeout(Some(PATIENCE))?;
            send(&line, &hello(PROTOCOL, window), With::default())?;
            Ok((hear(&line)?.0, line))
        };
        match self.heed(greet())? {
            (Tell::Hello { .. }, line) => Ok((line, counts)),
            (other, _) => bail!("the daemon said {other:?}"),
        }
    }

    /// Whether there is a daemon that knows this shell. One that hangs may, and reads it once it
    /// wakes. It is asked even if it hung before, as it may have been ended for that.
    fn has(&self, id: ShellId) -> bool {
        let list = || {
            let (line, _) = self.new_line()?;
            send(&line, &Ask::List, With::default())?;
            Ok(hear(&line)?.0)
        };
        match self.heed(list()) {
            Ok(Tell::Listed { shells, .. }) => shells.iter().any(|s| s.shell == id),
            Ok(_) => false,
            Err(why) => why.is::<Silent>(),
        }
    }

    pub fn join(self: &Arc<Self>, id: ShellId, size: Size, watches: bool, hears: HearOn) -> Result<(Arc<Body>, Writer)> {
        let (line, counts) = self.line()?;
        line.set_read_timeout(Some(LONG_PATIENCE))?;
        send(&line, &Ask::Join { shell: id, size, watches, counts }, With::default())?;
        let (mut session, mut note, mut answers) = (None, None, false);
        let (state, at) = loop {
            // It may also be the other window that hangs, so nothing is said of the daemon.
            let (tell, rest, handed) = hear(&line).map_err(|why| if is_late(&why) { Silent.into() } else { why })?;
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
        at_leisure(&line)?;
        let speaks = Arc::new(Mutex::new(line.try_clone()?));
        let way = Way::new((Mutex::new(To::Daemon(speaks.clone())), Condvar::new()));
        let input = Writer::through(into(&way));
        let mut sink = hears(State { bytes: &state, size: at, blank: false, redraws: false }, input.clone());
        sink.answers(answers);
        let now = Now { session, note, line: Some(speaks), shared: true, given: None, holds: None, watches, turned: true, size, follows: None };
        let body = self.body(id, now, way);
        let follower = Follower { body: body.clone(), line, sink: Some(sink), code: None, answers, size: at, read: 0, alone: None };
        let bodies = self.clone();
        let (ends, follows) = channel();
        thread::Builder::new().name("view".into()).stack_size(256 << 10).spawn(move || {
            let _ends: Sender<()> = ends;
            follower.run(&bodies);
        })?;
        lock(&body.now).follows = Some(follows);
        self.add(&body);
        Ok((body, input))
    }
}

/// What it says, what came with it, and a terminal if there was one.
type Said = (Tell, Vec<u8>, Option<(Terminal, Note)>);

/// What comes on a line from here on may take days.
fn at_leisure(line: &Line) -> Result<()> {
    Ok(line.set_read_timeout(None)?)
}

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
            speak(line, ask, &[]);
        }
    }

    /// Says how much a copy of it is to hold, on the line on which it is left too. What comes on
    /// another one may be read after that, and would cut what others want. False if it has none.
    pub fn hold(&self, lines: usize) -> bool {
        let mut now = lock(&self.now);
        if now.given.is_some() || now.holds.is_some() {
            now.holds = Some(lines);
            return true;
        }
        let Some(line) = &now.line else { return false };
        let ask = Ask::Hold { shell: self.id, lines };
        if now.shared {
            speak(line, &ask, &[]);
        } else {
            // The line stays whatever comes of it, or the daemon would read beside this window. If it
            // has ended, nothing is kept for this window any more.
            let _ = send(&lock(line), &ask, With::default());
        }
        true
    }

    /// How long one waits for the daemon where nothing is lost without its word.
    fn patience(&self) -> Duration {
        if self.quiet.load(Ordering::Acquire) { Duration::ZERO } else { PATIENCE }
    }

    /// Until nobody changes it, and nobody does before the guard goes. None if that takes too long.
    fn change(&self) -> Option<Changing<'_>> {
        let (changing, over) = &self.changing;
        let (mut now, late) = over.wait_timeout_while(lock(changing), self.patience(), |c| *c).unwrap_or_else(PoisonError::into_inner);
        if late.timed_out() {
            return None;
        }
        *now = true;
        Some(Changing(self))
    }

    /// The same however long it takes.
    fn change_at_leisure(&self) -> Changing<'_> {
        let (changing, over) = &self.changing;
        *over.wait_while(lock(changing), |c| *c).unwrap_or_else(PoisonError::into_inner) = true;
        Changing(self)
    }

    pub fn watch(&self, on: bool) {
        lock(&self.now).watches = on;
        self.say(&Ask::Watch { on });
    }

    /// While the window has the terminal nobody else has a copy, and the daemon takes no notice.
    pub fn clear(&self, screen_too: bool) -> bool {
        let mut now = lock(&self.now);
        if let Some(cleared) = &mut now.given {
            *cleared = Some(screen_too || *cleared == Some(true));
            return self.clears;
        }
        let Some(line) = &now.line else { return true };
        if now.shared && (now.watches || !self.clears) {
            return false;
        }
        if self.clears {
            // If the daemon is gone, so is what it had.
            let _ = send(&lock(line), &Ask::Clear { screen_too }, With::default());
        }
        true
    }

    pub fn resize(&self, size: Size) -> Result<()> {
        let mut now = lock(&self.now);
        now.size = size;
        match &now.line {
            Some(line) if now.shared => speak(line, &Ask::Resize { shell: self.id, size }, &[]).then_some(()).context("the line has ended"),
            _ => now.session.as_ref().map_or(Ok(()), |s| s.resize(size)),
        }
    }

    /// Lets go of it so that it runs on, and says whether it does. None if the daemon has to be
    /// told on the line of the window.
    pub fn leave(&self, state: &mut dyn FnMut() -> Vec<u8>) -> Option<bool> {
        let Some(changing) = self.change() else {
            // It is on its way to a daemon that hangs, with its state. What is left to say is said
            // once that has it, and if this process ends before, the daemon keeps it all the same.
            self.leaves.store(true, Ordering::Release);
            self.closed.store(true, Ordering::Release);
            return Some(true);
        };
        let mut now = lock(&self.now);
        let (line, shared) = (now.line.clone(), now.shared);
        if line.is_some() && !shared {
            drop(now);
            // What was typed before others left is still on its way back.
            let waits = |to: &mut To| matches!(to, To::Waits(_));
            drop(self.way.1.wait_timeout_while(lock(&self.way.0), self.patience(), waits).unwrap_or_else(PoisonError::into_inner));
            now = lock(&self.now);
        }
        self.closed.store(true, Ordering::Release);
        let (session, follows) = (now.session.take(), now.follows.take());
        drop(now);
        if !shared {
            session.into_iter().for_each(Session::stop);
        }
        let mut reads = Duration::ZERO;
        let left = line.map(|line| {
            // Others print on, so what the daemon has is newer than what is here.
            let state = if shared { Vec::new() } else { state() };
            reads = Duration::from_secs(state.len() as u64 / PACE);
            self.say_leave(&lock(&line), &state)
        });
        drop(changing);
        // It ends once the daemon has done all that, as what is told on another line may
        // build on it.
        if follows.is_some_and(|f| f.recv_timeout(self.patience() + reads) == Err(RecvTimeoutError::Timeout)) {
            self.quiet.store(true, Ordering::Release);
        }
        left
    }

    fn say_leave(&self, line: &Line, state: &[u8]) -> bool {
        let said = send(line, &Ask::Leave { shell: self.id }, With { rest: state, handed: None });
        if said.as_ref().is_err_and(is_late) {
            self.quiet.store(true, Ordering::Release);
        }
        let _ = line.shutdown(Shutdown::Write);
        said.is_ok()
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
        let _changing = self.change_at_leisure();
        let line = again.map(|a| a.0);
        let keeps = || {
            // Whoever lets go of it says so, and then it is free for others.
            if self.closed.load(Ordering::Acquire) {
                return;
            }
            let on = line.and_then(|l| l.try_clone().ok()).map_or_else(|| bodies.line().map(|l| l.0), Ok);
            // What is said from here on must not overtake it.
            let mut now = lock(&self.now);
            let holds = now.holds.take();
            let _ = on.map(|on| {
                holds.into_iter().for_each(|lines| drop(send(&on, &Ask::Hold { shell: self.id, lines }, With::default())));
                send(&on, &Ask::Keeps { shell: self.id }, With::default())
            });
        };
        let taken = {
            let mut now = lock(&self.now);
            let terminal = now.session.as_ref().and_then(Session::terminal).filter(|_| !self.closed.load(Ordering::Acquire));
            terminal.and_then(|terminal| {
                let pid = now.session.as_ref()?.pid();
                let beside = Session::beside(terminal.copy().ok()?, pid).ok()?;
                let turned = std::mem::replace(&mut now.turned, true);
                now.given = Some(None);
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
            lock(&self.now).given = None;
            turn(&self.way, To::Nowhere);
            keeps();
            return Next::Ended(sink);
        };
        let mut ended = None;
        let given = sink.state().context("it cannot be shown elsewhere").and_then(|state| self.give(bodies, line, &state, &mut ended));
        let given = given.and_then(|(line, size, watches)| Ok((Arc::new(Mutex::new(line.try_clone()?)), line, size, watches)));
        match given {
            Ok((speaks, line, size, watches)) => {
                let mut now = lock(&self.now);
                (now.line, now.shared) = (Some(speaks.clone()), true);
                // Keys, a clear and the end count only from one that may type. So that is said before
                // them if it may by now, and after them if it no longer may.
                let changed = (now.watches != watches).then_some(now.watches);
                let watch = |on| drop(send(&lock(&speaks), &Ask::Watch { on }, With::default()));
                changed.filter(|on| !on).into_iter().for_each(watch);
                now.holds.take().into_iter().for_each(|lines| drop(send(&lock(&speaks), &Ask::Hold { shell: self.id, lines }, With::default())));
                if self.leaves.load(Ordering::Acquire) {
                    self.say_leave(&lock(&speaks), &[]);
                } else if self.closed.load(Ordering::Acquire) {
                    self.say_end(&lock(&speaks));
                } else if now.size != size {
                    let _ = send(&lock(&speaks), &Ask::Resize { shell: self.id, size: now.size }, With::default());
                }
                if let Some(screen_too) = now.given.take().flatten().filter(|_| self.clears) {
                    let _ = send(&lock(&speaks), &Ask::Clear { screen_too }, With::default());
                }
                turn(&self.way, To::Daemon(speaks.clone()));
                changed.filter(|on| *on).into_iter().for_each(watch);
                drop(now);
                let body = self.clone();
                Next::Follows(Follower { body, line, sink: Some(sink), code, answers: true, size, read: 0, alone: None })
            }
            Err(_) => {
                lock(&self.now).given = None;
                sink.alone();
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

    /// Gives back the size and whether the window only watches, as the daemon was told them. `ended`
    /// is what the program ended with, if that is said meanwhile.
    fn give(&self, bodies: &Bodies, line: Option<&Line>, state: &[u8], ended: &mut Option<u32>) -> Result<(Line, Size, bool)> {
        let (line, counts) = match line {
            Some(line) => (line.try_clone()?, lock(&bodies.of).counts),
            None => bodies.line()?,
        };
        let (size, watches) = {
            let now = lock(&self.now);
            (now.size, now.watches)
        };
        // Once it is told this it reads the terminal, however late that is. So its word is waited for
        // without a limit, or both would read. Only this shell stands still meanwhile.
        at_leisure(&line)?;
        send(&line, &Ask::Give { shell: self.id, size, watches, counts }, With { rest: state, handed: None })?;
        loop {
            match hear(&line)?.0 {
                Tell::Joined { .. } => return Ok((line, size, watches)),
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

/// Held while a shell changes from alone to beside others, or is left.
struct Changing<'a>(&'a Body);

impl Drop for Changing<'_> {
    fn drop(&mut self) {
        *lock(&self.0.changing.0) = false;
        self.0.changing.1.notify_all();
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
        sink.alone();
        self.read = 0;
        let pid = self.body.ask(Source::pid).flatten();
        self.alone = self.body.alone(terminal, pid, sink);
        if self.alone.is_none() {
            // The daemon reads it on once this line has ended. Whoever has let go of it says so
            // on this line, and ends it then.
            if !self.body.closed.load(Ordering::Acquire) {
                let _ = self.line.shutdown(Shutdown::Both);
            }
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
            // Only this line may have ended, and then the daemon reads it on.
            match own.filter(|_| !bodies.has(self.body.id) && self.body.claims(bodies)) {
                Some((terminal, pid)) => {
                    if !self.answers {
                        sink.answers(true);
                    }
                    sink.alone();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Daemon;
    use ori_pty::{Host, Program, Spec};

    const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };
    const LAST: u32 = 50_000;

    enum Heard {
        Printed(Vec<u8>),
        Alone,
        Lost,
    }

    struct Hears(Sender<Heard>);

    impl Sink for Hears {
        fn output(&mut self, bytes: &[u8]) {
            let _ = self.0.send(Heard::Printed(bytes.into()));
        }
        fn exited(&mut self, _: u32) {}
        fn alone(&mut self) {
            let _ = self.0.send(Heard::Alone);
        }
        fn lost(&mut self) {
            let _ = self.0.send(Heard::Lost);
        }
        fn state(&mut self) -> Option<Vec<u8>> {
            Some(Vec::new())
        }
    }

    /// A bound on a broken test, not a wait: all that is waited for is told.
    const LIMIT: Duration = Duration::from_secs(60);

    /// A daemon in a thread of the test.
    struct Serves {
        folder: PathBuf,
        socket: PathBuf,
        over: Receiver<Result<()>>,
    }

    impl Serves {
        fn new(name: &str) -> Self {
            let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
            let folder = checkout.join(format!(".local/test/{name}-{}", std::process::id()));
            let socket = Daemon::socket(&folder);
            system::private(&socket).unwrap();
            let ((tell, told), (ends, over), at) = (channel(), channel(), socket.clone());
            thread::spawn(move || ends.send(crate::serve(&at, || Ok(tell.send(())?))));
            told.recv().unwrap();
            Self { folder, socket, over }
        }

        /// Waits until it has ended by itself, as it does without a shell and a window.
        fn end(self) {
            match self.over.recv_timeout(LIMIT) {
                Ok(ended) => ended.unwrap(),
                Err(_) => panic!("the daemon should have ended, and still has {}", self.keeps()),
            }
            std::fs::remove_dir_all(self.folder).unwrap();
        }

        /// What it answers when it is asked for its shells, if it does.
        fn keeps(&self) -> String {
            let ((tell, told), socket) = (channel(), self.socket.clone());
            thread::spawn(move || tell.send(format!("{:?}", Daemon::connect(&socket, || unreachable!()).and_then(|d| d.list()))));
            told.recv_timeout(LIMIT).unwrap_or_else(|_| "no answer to what it has".into())
        }
    }

    #[test]
    fn a_window_whose_line_ends_does_not_read_beside_a_daemon_that_goes_on() {
        let serves = Serves::new("beside");
        let window = Daemon::connect(&serves.socket, || unreachable!()).unwrap();
        let script = format!("stty -echo -onlcr; echo go; read a; seq 1 {LAST}; echo end; exec cat");
        let spec = Spec { command: ["/bin/sh", "-c", &script].map(String::from).into(), ..Spec::default() };
        let (hears, heard) = channel();
        let shell = window.start(&spec, SIZE, Box::new(|_| Box::new(Hears(hears)))).unwrap();
        let mut all = Vec::new();
        let mut until = |last: &str| {
            while !String::from_utf8_lossy(&all).ends_with(last) {
                if let Heard::Printed(more) = heard.recv_timeout(LIMIT).unwrap() {
                    all.extend(more);
                }
            }
            std::mem::take(&mut all)
        };
        until("go\n");
        let others = Arc::new(Bodies::new(&serves.socket, Arc::default()));
        let (hears, theirs) = channel();
        let (body, _input) = others.join(ShellId(shell.number().unwrap()), SIZE, false, Box::new(|_, _| Box::new(Hears(hears)))).unwrap();
        let _ = lock(lock(&body.now).line.as_ref().unwrap()).shutdown(Shutdown::Both);
        // The first that it hears after the line has ended.
        let heard = theirs.iter().find(|h| !matches!(h, Heard::Printed(_)));
        assert!(matches!(heard, Some(Heard::Lost)), "it reads the terminal too");
        shell.writer().write("on\n");
        let whole = (1..=LAST).map(|n| format!("{n}\n")).collect::<String>() + "end\n";
        assert!(until("end\n") == whole.as_bytes(), "some of it went elsewhere");
        drop((body, shell, window));
        serves.end();
    }

    #[test]
    fn who_may_type_is_said_again_if_it_changes_while_the_daemon_takes_the_shell() {
        for watches in [false, true] {
            let spec = Spec { command: vec!["/bin/cat".into()], ..Spec::default() };
            let (program, terminal) = Program::start(&spec, SIZE, None).unwrap();
            let ((_ends, code), (hears, _heard)) = (channel(), channel());
            let session = Session::over(terminal, program.pid(), code, |_| Hears(hears.clone())).unwrap();
            let bodies = Arc::new(Bodies::new(Path::new("nobody listens here"), Arc::default()));
            bodies.window(None, true);
            let note = std::os::fd::OwnedFd::from(std::fs::File::open("/dev/null").unwrap()).into();
            let body = bodies.held(ShellId(1), session, note, SIZE);
            body.watch(!watches);
            // The test is the daemon, so the shell is on its way for as long as it likes.
            let (line, daemon) = Line::pair().unwrap();
            daemon.set_read_timeout(Some(LIMIT)).unwrap();
            let hear = || receive::<Ask>(&daemon).unwrap().unwrap().message.unwrap();
            let lent = Lent(Arc::new(Mutex::new(Some(Box::new(Hears(hears))))), Arc::default());
            let shares = thread::spawn({
                let (body, bodies) = (body.clone(), bodies.clone());
                move || body.share(&bodies, Some((&line, &lent)))
            });
            assert!(matches!(hear(), Ask::Give { watches: before, .. } if before != watches));
            // Keys and a clear of a window that only watches are refused, so they have to come while
            // it may type.
            let acts = || {
                body.clear(true);
                type_to(&mut lock(&body.way.0), b"a".into(), Input::Typed);
            };
            if watches {
                acts();
            }
            body.watch(watches);
            if !watches {
                acts();
            }
            send(&daemon, &Tell::Joined { shell: ShellId(1), pid: None }, With::default()).unwrap();
            let next = shares.join().unwrap();
            assert!(matches!(next, Next::Follows(_)));
            // The last that is heard, so that a word that is missing is not waited for.
            body.say(&Ask::Choose);
            let mut all = Vec::new();
            while all.last() != Some(&Ask::Choose) {
                all.push(hear());
            }
            let (says, clears, types) = (Ask::Watch { on: watches }, Ask::Clear { screen_too: true }, Ask::Typed { answer: false });
            let wanted = if watches { [clears, types, says, Ask::Choose] } else { [says, clears, types, Ask::Choose] };
            assert_eq!(all, wanted);
            drop((next, body));
            program.wait();
        }
    }

    #[test]
    fn a_window_that_goes_while_it_becomes_the_only_one_can_still_say_so() {
        let serves = Serves::new("going");
        let window = Daemon::connect(&serves.socket, || unreachable!()).unwrap();
        let spec = Spec { command: vec!["/bin/cat".into()], ..Spec::default() };
        let (hears, heard) = channel();
        let shell = window.start(&spec, SIZE, Box::new(|_| Box::new(Hears(hears)))).unwrap();
        let others = Arc::new(Bodies::new(&serves.socket, Arc::default()));
        let (body, _input) = others.join(ShellId(shell.number().unwrap()), SIZE, false, Box::new(|_, _| Box::new(Hears(channel().0)))).unwrap();
        let terminal = body.ask(Session::terminal).flatten().unwrap();
        let note = lock(&body.now).note.take().unwrap();
        let (line, daemon) = Line::pair().unwrap();
        let speaks = line.try_clone().unwrap();
        let mut follower = Follower { body: body.clone(), line, sink: Some(Box::new(Hears(channel().0))), code: None, answers: true, size: SIZE, read: 0, alone: None };
        // It has let go, and what the daemon said before it knew of that comes now.
        body.closed.store(true, Ordering::Release);
        follower.alone(Some((terminal, note)));
        send(&speaks, &Ask::Leave { shell: body.id }, With::default()).unwrap();
        assert!(matches!(receive::<Ask>(&daemon).unwrap().unwrap().message, Ok(Ask::Leave { .. })));
        let _ = lock(lock(&body.now).line.as_ref().unwrap()).shutdown(Shutdown::Both);
        // Closed before the daemon knows that the other is gone, the shell would be left to that
        // one, and be kept as that of a window that died.
        while !matches!(heard.recv_timeout(LIMIT).expect("the first window should have the shell alone again"), Heard::Alone) {}
        drop((follower, body, shell, window));
        serves.end();
    }
}
