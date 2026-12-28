//! A window's side: finding the daemon or starting it, and shells that belong to it.

use crate::system::{self, FETCHES, Line, Note, private};
use crate::wire::{Ask, Listed, PROTOCOL, Received, ShellId, Tell, With, pack, receive, send};
use crate::{LONG_PATIENCE, PACE, PATIENCE, gate};
#[cfg(unix)]
use crate::view::{Bodies, Body};
#[cfg(unix)]
use crate::views::Counts;
use anyhow::{Context, Result, bail};
#[cfg(windows)]
use ori_pty::Clears;
use ori_pty::{Hear, HearOn, Host, Late, Running, Session, Sink, Size, Source, Spec, State, Terminal, Writer};
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{File, TryLockError};
use std::io::{BufRead, BufReader, ErrorKind};
use std::net::Shutdown;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Whoever is asked lives, and neither answers nor reads what it is told.
#[derive(Debug)]
pub struct Silent;

impl std::fmt::Display for Silent {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the background session service is not responding")
    }
}

impl std::error::Error for Silent {}

/// Whether nothing was taken for as long as one waits for that.
pub fn is_late(why: &anyhow::Error) -> bool {
    #[cfg(unix)]
    if why.downcast_ref() == Some(&rustix::io::Errno::AGAIN) {
        return true;
    }
    why.downcast_ref::<std::io::Error>().is_some_and(|w| matches!(w.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut))
}

/// The daemon, for as long as a window is connected to it.
pub struct Daemon(Arc<Link>);

struct Link {
    /// Tells the thread that reads that the line is shut.
    #[cfg(target_os = "macos")]
    shuts: Line,
    way: Arc<Speaks>,
    /// Answers come in the order of the questions, so one is asked at a time.
    answers: Mutex<Receiver<Answer>>,
    owed: Owed,
    /// It did not answer in time, on this line or that of a shell. Its next answer ends that.
    quiet: Arc<AtomicBool>,
    /// How many bytes it was told since it answered last. It reads them before it answers again.
    unread: AtomicU64,
    wanted: Wanted,
    /// The daemon has died, or was left.
    gone: Arc<AtomicBool>,
    /// What it speaks.
    protocol: u32,
    began: Option<u32>,
    /// It can be told how much its copies hold.
    holds: AtomicBool,
    /// It says that a shell can be shown by several without harm.
    shares: AtomicBool,
    #[cfg(unix)]
    bodies: Arc<Bodies>,
}

/// The oldest that is still understood. Of 3, only what tells of windows is another in those after
/// it, and the start of a shell, which is asked of no older one.
const OLDEST: u32 = 3;

/// Why a shell is not shown in two windows at once.
#[cfg(unix)]
const OLD: &str = "background sessions are still running an older version. Close all tabs and background sessions, then quit and open the app again.";

/// Whether several may show a shell of a daemon that says so or does not. Elsewhere than on a Mac
/// nothing is known to go wrong with those of before.
#[cfg(unix)]
fn may_share(says: bool, mac: bool) -> bool {
    says || !mac
}

/// How many numbers after our own are looked for.
const AHEAD: u32 = 8;

fn name(protocol: u32) -> String {
    format!("shells-{protocol}")
}

/// The daemons of versions before this one, which keep what was left there until it ends. None
/// is started. A line to one stays only while a shell of it is held, or the daemon would not
/// end with its last shell.
pub struct Older {
    socket: PathBuf,
    held: Mutex<BTreeMap<u32, Daemon>>,
    /// Those that did not answer and have no shell here. They are not asked again, as each time
    /// would hold everybody up.
    passed: Mutex<BTreeSet<u32>>,
}

/// What is asked of a daemon at first: its shells, and what windows kept.
type Kept = (Vec<Listed>, Vec<String>);

impl Older {
    /// Those beside the daemon with this socket.
    pub fn new(socket: &Path) -> Self {
        Self { socket: socket.into(), held: Mutex::default(), passed: Mutex::default() }
    }

    /// All that run now and answer.
    pub fn all(&self) -> Vec<Daemon> {
        let (mut all, new): (Vec<_>, Vec<_>) = (OLDEST..PROTOCOL).filter_map(|n| self.reach(n)).partition(|(_, is_held)| *is_held);
        let new: Vec<_> = new.into_iter().map(|n| n.0).collect();
        let greetings = self.ask_all(&new, |d| hello(d.0.protocol, None));
        all.extend(new.into_iter().zip(greetings).filter_map(|(daemon, answer)| Some((daemon.greeted(answer?).ok()?, false))));
        all.sort_by_key(|(daemon, _)| daemon.0.protocol);
        all.into_iter().map(|(daemon, _)| daemon).collect()
    }

    /// The shells of all, and what windows kept that are gone.
    pub fn lists(&self) -> Vec<Kept> {
        self.listed().into_iter().map(|(_, kept)| kept).collect()
    }

    fn listed(&self) -> Vec<(Daemon, Kept)> {
        let all = self.all();
        let lists = self.ask_all(&all, |_| Ask::List);
        all.into_iter().zip(lists).filter_map(|(daemon, answer)| Some((daemon, listed(answer?).ok()?))).collect()
    }

    /// Asks each something, and only then waits for the answers, so that several that hang cost the
    /// time of one.
    fn ask_all(&self, all: &[Daemon], what: impl Fn(&Daemon) -> Ask) -> Vec<Option<Answer>> {
        let questions: Vec<_> = all.iter().map(|d| d.0.question(&what(d), &[])).collect();
        let until = Instant::now() + all.iter().map(|d| d.0.patience()).max().unwrap_or_default();
        let heard = |(daemon, question): (&Daemon, Result<Question>)| match question.and_then(|q| q.answer(until)) {
            Err(why) if why.is::<Silent>() => {
                let number = daemon.0.protocol;
                if !self.held().contains_key(&number) {
                    lock(&self.passed).insert(number);
                }
                None
            }
            answer => answer.ok(),
        };
        all.iter().zip(questions).map(heard).collect()
    }

    /// Whether one that may have shells did not answer.
    pub fn is_silent(&self) -> bool {
        !lock(&self.passed).is_empty() || self.held().values().any(Daemon::is_silent)
    }

    /// The one that has a shell, which is about to be taken up.
    pub fn with(&self, shell: u64) -> Option<Daemon> {
        let (daemon, _) = self.listed().into_iter().find(|(_, l)| l.0.iter().any(|s| s.shell.0 == shell))?;
        self.held().insert(daemon.0.protocol, Daemon(daemon.0.clone()));
        Some(daemon)
    }

    /// Tells those with shells that are held here how the windows are, and lets go of others.
    pub fn keep(&self, windows: &str) {
        self.let_go();
        self.held().values().for_each(|d| d.keep(windows));
    }

    /// Lets go of those that have died, and of those without a shell that is held here. They end
    /// if nobody else needs them.
    pub fn let_go(&self) {
        self.held().retain(|_, d| Arc::strong_count(&d.0) > 1 && !d.0.gone.load(Ordering::Acquire));
    }

    /// Tells them of windows whose shells were just left. It goes the same way as the shells
    /// did, so that it comes after them.
    pub fn set_down(&self, windows: &str, programs: &[u64]) {
        self.held().values().for_each(|d| d.set_down(windows, programs));
    }

    fn held(&self) -> MutexGuard<'_, BTreeMap<u32, Daemon>> {
        lock(&self.held)
    }

    /// One that is held here, or a line to one that is still to be greeted. Says which it is.
    fn reach(&self, protocol: u32) -> Option<(Daemon, bool)> {
        if let Some(daemon) = self.held().get(&protocol).filter(|d| !d.0.gone.load(Ordering::Acquire)) {
            return Some((Daemon(daemon.0.clone()), true));
        }
        if lock(&self.passed).contains(&protocol) {
            return None;
        }
        private(&self.socket).ok()?;
        let socket = self.socket.with_file_name(name(protocol));
        let line = system::connect(&socket).ok()?;
        Some((Daemon::over(&socket, line, None, protocol).ok()?, false))
    }
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn listed(answer: Answer) -> Result<Kept> {
    match answer.tell {
        Tell::Listed { shells, kept } => Ok((shells, kept)),
        other => bail!("the daemon said {other:?}"),
    }
}

/// Who hears that another asks for a shell.
type Wanted = Arc<Mutex<Option<Box<dyn Fn(u64) + Send>>>>;

struct Answer {
    tell: Tell,
    state: Vec<u8>,
    /// If it speaks of a shell.
    handed: Option<(Terminal, Note)>,
    /// What the shell it speaks of ends with, once it does.
    code: Option<Receiver<u32>>,
}

/// Whether an answer is still to come that nobody waits for any more. Until then nothing is
/// asked, so that it is not taken for the answer to something else.
type Owed = Arc<Mutex<bool>>;

/// Something that was asked and is not answered yet. Nobody else asks meanwhile.
struct Question<'a> {
    link: &'a Link,
    answers: MutexGuard<'a, Receiver<Answer>>,
}

impl Question<'_> {
    fn answer(self, until: Instant) -> Result<Answer> {
        const DIED: &str = "background session service has stopped";
        let answer = match self.answers.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Disconnected) => bail!(DIED),
            Err(RecvTimeoutError::Timeout) => {
                let mut owed = lock(&self.link.owed);
                // It may have come just now.
                match self.answers.try_recv() {
                    Ok(answer) => answer,
                    Err(TryRecvError::Disconnected) => bail!(DIED),
                    Err(TryRecvError::Empty) => {
                        *owed = true;
                        self.link.quiet.store(true, Ordering::Release);
                        return Err(Silent.into());
                    }
                }
            }
        };
        self.link.quiet.store(false, Ordering::Release);
        self.link.unread.store(0, Ordering::Relaxed);
        match answer.tell {
            Tell::Refused { why } => bail!(why),
            _ => Ok(answer),
        }
    }
}

/// The gate once it is ours. Whoever has it may hang.
fn shut_gate(socket: &Path) -> Result<File> {
    let gate = gate(socket)?;
    match gate.try_lock() {
        Ok(()) => return Ok(gate),
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(why)) => return Err(why.into()),
    }
    // No system waits for a lock with a limit, so a thread does. If nobody hears it any more, it
    // lets go of the gate at once.
    let (tell, told) = channel();
    thread::Builder::new().name("gate".into()).stack_size(128 << 10).spawn(move || {
        let locked = gate.lock().map(|()| gate);
        let _ = tell.send(locked);
    })?;
    Ok(told.recv_timeout(PATIENCE).map_err(|_| Silent)??)
}

impl Daemon {
    /// The socket in a folder. A daemon of another protocol has another, and keeps the
    /// shells it has.
    pub fn socket(folder: &Path) -> PathBuf {
        folder.join(name(PROTOCOL))
    }

    /// The number of one that runs beside that of `socket` and is not understood here.
    pub fn stranger(socket: &Path) -> Option<u32> {
        private(socket).ok()?;
        let mut others = (1..=PROTOCOL + AHEAD).filter(|n| !(OLDEST..=PROTOCOL).contains(n));
        others.find(|n| system::connect(&socket.with_file_name(name(*n))).is_ok())
    }

    /// Finds it, or has `start` begin it, which must run [`crate::run`] on that socket. If one is
    /// there that hangs, the error is [`Silent`]: another would take its place, and its shells would
    /// be found by nobody.
    pub fn connect(socket: &Path, start: impl FnOnce() -> Command) -> Result<Self> {
        private(socket)?;
        // The gate stays shut until the daemon has counted this one in.
        let _gate = shut_gate(socket)?;
        match system::connect(socket).and_then(|stream| Self::greet(socket, stream, None, PROTOCOL)) {
            Ok(daemon) => return Ok(daemon),
            // On Windows one that hangs has no place for a second line.
            Err(why) if why.is::<Silent>() || is_late(&why) => return Err(Silent.into()),
            // There is none, or it was just about to die.
            Err(_) => {}
        }
        let child = launch(start())?;
        Self::greet(socket, system::connect(socket)?, Some(child), PROTOCOL)
    }

    /// `protocol` is its number, which may be an older one.
    fn greet(socket: &Path, stream: Line, child: Option<Child>, protocol: u32) -> Result<Self> {
        let daemon = Self::over(socket, stream, child, protocol)?;
        let answer = daemon.0.ask(&hello(protocol, None), &[])?;
        daemon.greeted(answer)
    }

    /// One that is still to be greeted.
    #[cfg_attr(windows, allow(unused_variables))]
    fn over(socket: &Path, stream: Line, child: Option<Child>, protocol: u32) -> Result<Self> {
        stream.set_write_timeout(Some(PATIENCE))?;
        let (told, answers) = channel();
        let (reading, wanted) = (stream.try_clone()?, Wanted::default());
        let began = child.as_ref().map(Child::id);
        let (hears, gone) = (wanted.clone(), Arc::new(AtomicBool::new(false)));
        let ends = gone.clone();
        let way = Arc::new(Speaks { line: Mutex::new(stream), torn: AtomicBool::new(false) });
        let (owed, quiet) = (Owed::default(), Arc::new(AtomicBool::new(false)));
        let late = Returns { way: way.clone(), owed: owed.clone(), quiet: quiet.clone() };
        #[cfg(unix)]
        let bodies = Arc::new(Bodies::new(socket, quiet.clone()));
        #[cfg(unix)]
        let shares = bodies.clone();
        #[cfg(target_os = "macos")]
        let (shuts, shut) = Line::pair()?;
        let reading = Comes { line: reading, #[cfg(target_os = "macos")] shut };
        thread::Builder::new().name("daemon".into()).stack_size(256 << 10).spawn(move || {
            listen(&reading, &told, &late, &hears, #[cfg(unix)] &shares);
            ends.store(true, Ordering::Release);
            // A Mac does not always wake a daemon whose line is only shut. It ends once the line is
            // closed, so none of it may be open here while its end is waited for.
            drop((told, reading, late));
            // One that this process started leaves its number behind until it is asked for.
            child.map(|mut c| c.wait())
        })?;
        Ok(Self(Arc::new(Link { #[cfg(target_os = "macos")] shuts, way, answers: Mutex::new(answers), owed, quiet, unread: AtomicU64::new(0), wanted, gone, protocol, began, holds: AtomicBool::new(false), shares: AtomicBool::new(false), #[cfg(unix)] bodies })))
    }

    /// The same once it has answered the greeting.
    fn greeted(self, answer: Answer) -> Result<Self> {
        match answer.tell {
            Tell::Hello { protocol: theirs, line: _line, clears: _clears, holds, shares, .. } if theirs == self.0.protocol => {
                self.0.holds.store(holds, Ordering::Relaxed);
                self.0.shares.store(shares, Ordering::Relaxed);
                #[cfg(unix)]
                self.0.bodies.window(_line, _clears);
                Ok(self)
            }
            other => bail!("background session service is a different app version and replied {other:?}"),
        }
    }

    /// The pipe at which the daemon of these settings listens.
    #[cfg(windows)]
    pub fn address(socket: &Path) -> Result<String> {
        system::name(socket)
    }

    /// The other daemons of this person that let this program in: of another desktop, or with
    /// fewer rights. None is started.
    #[cfg(windows)]
    pub fn others(socket: &Path) -> Vec<Self> {
        system::others(socket).unwrap_or_default().into_iter().filter_map(|line| Self::greet(socket, line, None, PROTOCOL).ok()).collect()
    }

    /// Ends the connection as it ends when this process dies: what it holds runs on.
    pub fn cut(&self) {
        #[cfg(unix)]
        self.0.bodies.cut();
        self.0.close();
    }

    /// Whose size a shell has that several windows show, from here on.
    #[cfg(unix)]
    pub fn count(&self, counts: Counts) {
        self.0.bodies.count(counts);
    }

    /// Its process, if this one started it.
    pub fn began(&self) -> Option<u32> {
        self.0.began
    }

    /// Whether nothing can be asked of it any more. It is asked for that, as its end may not
    /// have been heard of yet.
    pub fn is_gone(&self) -> bool {
        self.list().is_err() && !self.is_silent()
    }

    /// Whether it lives and did not answer in time. If it does later, all is as before.
    pub fn is_silent(&self) -> bool {
        self.0.is_silent()
    }

    /// All shells there are, and what windows kept that are gone and left some.
    pub fn list(&self) -> Result<(Vec<Listed>, Vec<String>)> {
        listed(self.0.ask(&Ask::List, &[])?)
    }

    #[cfg_attr(windows, allow(unused_variables))]
    fn shell(&self, id: ShellId, pid: Option<u32>, size: Size, handed: Option<(Terminal, Note)>, code: Option<Receiver<u32>>, hear: impl FnOnce(Writer) -> Box<dyn Sink>) -> Result<Box<dyn Source>> {
        let (terminal, note) = handed.context("the shell came without its terminal")?;
        if FETCHES {
            self.0.send(&Ask::Got { shell: id }, &[])?;
        }
        let code = code.context("it is not a shell")?;
        let session = Session::over(terminal, pid, code, hear)?;
        #[cfg(unix)]
        return Ok(Box::new(Shell { id, input: session.writer(), body: self.0.bodies.held(id, session, note, size), link: self.0.clone(), left: false }));
        #[cfg(windows)]
        Ok(Box::new(Shell { id, input: session.writer(), session: Some(session), note, link: self.0.clone(), left: false }))
    }
}

impl Host for Daemon {
    fn start(&self, spec: &Spec, size: Size, hear: Hear) -> Result<Box<dyn Source>> {
        let answer = self.0.ask(&Ask::Start { spec: spec.clone(), size }, &spec.inherited().map_or_else(|| pack(&system::variables()), pack))?;
        let Tell::Started { shell, pid, .. } = answer.tell else { bail!("the daemon said {:?}", answer.tell) };
        self.shell(shell, pid, size, answer.handed, answer.code, hear)
    }

    fn left(&self) -> Vec<u64> {
        let shells = self.list().map(|l| l.0).unwrap_or_default();
        shells.into_iter().filter(|s| !s.held).map(|s| s.shell.0).collect()
    }

    fn take(&self, number: u64, hear: HearOn) -> Result<Box<dyn Source>> {
        let shell = ShellId(number);
        // Its state may take long to write down. So that one that hangs is not waited for as long, it
        // is asked something short first.
        self.list()?;
        let answer = self.0.question(&Ask::Take { shell }, &[])?.answer(Instant::now() + LONG_PATIENCE)?;
        let Tell::Taken { pid, size, blank, redraws, .. } = answer.tell else { bail!("the daemon said {:?}", answer.tell) };
        self.shell(shell, pid, size, answer.handed, answer.code, |writer| hear(State { bytes: &answer.state, size, blank, redraws }, writer))
    }

    #[cfg(unix)]
    fn join(&self, number: u64, size: Size, watches: bool, hear: HearOn) -> Result<Box<dyn Source>> {
        if !may_share(self.0.shares.load(Ordering::Relaxed), cfg!(target_os = "macos")) {
            bail!(OLD);
        }
        if self.is_silent() {
            // It may have woken since.
            self.list()?;
        }
        let id = ShellId(number);
        let (body, input) = self.0.bodies.join(id, size, watches, hear)?;
        Ok(Box::new(Shell { id, input, body, link: self.0.clone(), left: false }))
    }

    fn yields(&self, wanted: Box<dyn Fn(u64) + Send>) {
        *self.0.wanted.lock().unwrap_or_else(PoisonError::into_inner) = Some(wanted);
        let _ = self.0.send(&Ask::Yields, &[]);
    }

    fn keep(&self, windows: &str) {
        // Without it, what is left comes back as one tab each.
        let _ = match self.0.protocol {
            3 => self.0.send(&json!({ "keep": { "windows": windows } }), &[]),
            _ => self.0.send(&Ask::Keep, windows.as_bytes()),
        };
    }

    fn set_down(&self, windows: &str, programs: &[u64]) {
        // Without it they come back as one tab each.
        let _ = match self.0.protocol {
            3 => self.0.send(&json!({ "set_down": { "windows": windows, "shells": programs } }), &[]),
            _ => self.0.send(&Ask::SetDown { shells: programs.iter().copied().map(ShellId).collect() }, windows.as_bytes()),
        };
    }

    fn kept(&self) -> Vec<String> {
        self.list().map(|l| l.1).unwrap_or_default()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // Shells that are still held keep the connection.
        if Arc::strong_count(&self.0) == 1 {
            self.0.close();
        }
    }
}

/// The way to the daemon, on which one speaks at a time.
struct Speaks {
    line: Mutex<Line>,
    /// A message went only in part, and what follows would be taken for the rest of it. The line
    /// stays, as the daemon would read the shells that are held here once it has ended.
    torn: AtomicBool,
}

impl Speaks {
    /// One that hangs hears it once it wakes, if there is room on the line.
    fn send(&self, ask: &impl Serialize, rest: &[u8]) -> Result<()> {
        let line = lock(&self.line);
        if self.torn.load(Ordering::Acquire) {
            return Err(Silent.into());
        }
        send(&line, ask, With { rest, handed: None }).map_err(|why| {
            if !is_late(&why) {
                return why;
            }
            self.torn.store(true, Ordering::Release);
            Silent.into()
        })
    }
}

impl Link {
    fn send(&self, ask: &impl Serialize, rest: &[u8]) -> Result<()> {
        self.unread.fetch_add(rest.len() as u64, Ordering::Relaxed);
        self.way.send(ask, rest)
    }

    fn ask(&self, ask: &Ask, rest: &[u8]) -> Result<Answer> {
        self.question(ask, rest)?.answer(Instant::now() + self.patience())
    }

    fn patience(&self) -> Duration {
        PATIENCE + Duration::from_secs(self.unread.load(Ordering::Relaxed) / PACE)
    }

    fn question(&self, ask: &Ask, rest: &[u8]) -> Result<Question<'_>> {
        let answers = lock(&self.answers);
        if *lock(&self.owed) {
            return Err(Silent.into());
        }
        self.send(ask, rest)?;
        Ok(Question { link: self, answers })
    }

    fn is_silent(&self) -> bool {
        // Somebody may have ended it because it hung, and then another can begin.
        !self.gone.load(Ordering::Acquire) && (self.quiet.load(Ordering::Acquire) || self.way.torn.load(Ordering::Acquire) || *lock(&self.owed))
    }

    fn leave(&self, shell: ShellId, state: &[u8]) -> bool {
        // Much of it does not fit on the line of one that hangs, and would be the last that this one
        // is told. The shell is worth more than its text.
        let fits = state.len() <= LITTLE || self.ask(&Ask::List, &[]).is_ok();
        self.send(&Ask::Leave { shell }, if fits { state } else { &[] }).is_ok()
    }

    fn hold(&self, shell: ShellId, lines: usize) {
        if self.holds.load(Ordering::Relaxed) {
            // If it is gone, so are its copies.
            let _ = self.send(&Ask::Hold { shell, lines }, &[]);
        }
    }

    fn close(&self) {
        let _ = lock(&self.way.line).shutdown(Shutdown::Both);
        #[cfg(target_os = "macos")]
        let _ = std::io::Write::write(&mut &self.shuts, &[0]);
    }
}

/// What the daemon says.
struct Comes {
    line: Line,
    /// Something comes here once the line is shut on this side.
    #[cfg(target_os = "macos")]
    shut: Line,
}

impl Comes {
    /// None once either side has left.
    fn next(&self) -> Result<Option<Received<Tell>>> {
        // A Mac does not always wake one who begins to read a line just as it is shut. What is
        // written is never missed.
        #[cfg(target_os = "macos")]
        {
            use rustix::event::{PollFd, PollFlags, poll};
            let mut both = [PollFd::new(&self.line, PollFlags::IN), PollFd::new(&self.shut, PollFlags::IN)];
            rustix::io::retry_on_intr(|| poll(&mut both, None))?;
            if !both[1].revents().is_empty() {
                return Ok(None);
            }
        }
        receive(&self.line)
    }
}

/// So much always fits on a line where nobody reads.
const LITTLE: usize = 16 << 10;

/// For answers that nobody waits for any more.
struct Returns {
    way: Arc<Speaks>,
    owed: Owed,
    quiet: Arc<AtomicBool>,
}

impl Returns {
    /// Gives back what came with one. The daemon takes the shell for held here: one that was
    /// begun has been replaced by now, and one that was taken up runs on.
    fn give_back(&self, answer: Answer) {
        let (shell, ask) = match answer.tell {
            Tell::Started { shell, .. } => (shell, Ask::End { shell }),
            Tell::Taken { shell, .. } => (shell, Ask::Leave { shell }),
            _ => return,
        };
        drop(answer.handed);
        if FETCHES {
            self.send(&Ask::Got { shell }, &[]);
        }
        self.send(&ask, &answer.state);
    }

    fn send(&self, ask: &Ask, rest: &[u8]) {
        // If the daemon is gone, so is what it had. If it hangs again it has the shell until this
        // process ends, and keeps it then.
        let _ = self.way.send(ask, rest);
    }
}

/// `beside` is the line that the same window has already.
pub fn hello(protocol: u32, beside: Option<u64>) -> Ask {
    Ask::Hello { protocol, version: env!("CARGO_PKG_VERSION").into(), shares: cfg!(unix), beside, parts: true }
}

/// Runs the daemon and waits for its word that it is there. One that is silent but keeps its
/// output open is waited for however long it takes, as a busy machine may start it slowly.
fn launch(mut command: Command) -> Result<Child> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = system::spawn(command).map_err(|why| anyhow::anyhow!("Could not start the background session service: {why}"))?;
    let said = BufReader::new(child.stdout.take().context("the daemon has no output")?);
    if !said.lines().map_while(Result::ok).any(|line| line == "ready") {
        // One that says no more may live on, and would be waited for without end.
        let _ = child.kill();
        let done = child.wait_with_output()?;
        let why = String::from_utf8_lossy(&done.stderr);
        let why = if why.trim().is_empty() { "it stopped before it was ready and gave no reason" } else { why.trim() };
        bail!("Could not start the background session service: {why}");
    }
    child.stderr = None;
    Ok(child)
}

/// Passes on what the daemon says until it is gone. Whoever waits for the end of a shell
/// then hears that nobody will tell.
fn listen(from: &Comes, told: &Sender<Answer>, late: &Returns, wanted: &Wanted, #[cfg(unix)] bodies: &Arc<Bodies>) {
    let mut shells: HashMap<ShellId, Sender<u32>> = HashMap::new();
    // One may end while it is on its way here, and that is heard of first.
    let mut ended: HashMap<ShellId, u32> = HashMap::new();
    while let Ok(Some(received)) = from.next() {
        // One that is not known here answers nothing that was asked.
        let Ok(tell) = received.message else { continue };
        let code = match &tell {
            Tell::Exited { shell, code } => {
                match shells.remove(shell) {
                    Some(waiting) => drop(waiting.send(*code)),
                    None => drop(ended.insert(*shell, *code)),
                }
                continue;
            }
            Tell::Wanted { shell } => {
                if let Some(hear) = &*wanted.lock().unwrap_or_else(PoisonError::into_inner) {
                    hear(shell.0);
                }
                continue;
            }
            #[cfg(unix)]
            Tell::Share { shell } => {
                // It is awake, and the shell needs a line of its own.
                late.quiet.store(false, Ordering::Release);
                if !bodies.share(*shell) {
                    late.send(&Ask::Keeps { shell: *shell }, &[]);
                }
                continue;
            }
            Tell::Started { shell, .. } | Tell::Taken { shell, .. } => {
                let (sender, code) = channel();
                match ended.remove(shell) {
                    Some(code) => drop(sender.send(code)),
                    None => drop(shells.insert(*shell, sender)),
                }
                Some(code)
            }
            _ => None,
        };
        let handed = received.handed;
        #[cfg(windows)]
        let handed = match tell {
            // Only who has the console knows which one it is.
            Tell::Started { redraws, clears, .. } | Tell::Taken { redraws, clears, .. } => handed.map(|(terminal, note)| (terminal.that_redraws(redraws).that_clears(clears), note)),
            _ => handed,
        };
        let answer = Answer { tell, state: received.rest, handed, code };
        let mut owed = lock(&late.owed);
        if *owed {
            if let Tell::Started { shell, .. } | Tell::Taken { shell, .. } = &answer.tell {
                shells.remove(shell);
            }
            late.give_back(answer);
            // Only now may something be asked, so that it finds what was given back.
            *owed = false;
            late.quiet.store(false, Ordering::Release);
        } else if told.send(answer).is_err() {
            return;
        }
    }
}

/// One that belongs to the daemon. Letting go of it ends it; if this process dies instead,
/// it runs on.
struct Shell {
    id: ShellId,
    input: Writer,
    #[cfg(unix)]
    body: Arc<Body>,
    /// Until it is left.
    #[cfg(windows)]
    session: Option<Session>,
    #[cfg(windows)]
    note: Note,
    link: Arc<Link>,
    left: bool,
}

#[cfg(unix)]
impl Source for Shell {
    fn writer(&self) -> Writer {
        self.input.clone()
    }

    fn pid(&self) -> Option<u32> {
        self.body.ask(Source::pid)?
    }

    fn resize(&self, size: Size) -> Result<()> {
        self.body.resize(size)
    }

    fn running(&self) -> Option<String> {
        self.body.ask(Source::running)?
    }

    fn running_within(&self, question: &ori_pty::Question) -> Result<Option<String>, Late> {
        self.body.ask(|s| s.running_within(question)).unwrap_or(Ok(None))
    }

    fn command_within(&self, question: &ori_pty::Question) -> Result<Option<Running>, Late> {
        self.body.ask(|s| s.command_within(question)).unwrap_or(Ok(None))
    }

    fn hides(&self) -> Option<bool> {
        self.body.ask(Source::hides)?
    }

    fn directory(&self) -> Option<PathBuf> {
        self.body.ask(Source::directory)?
    }

    /// None once it can no longer go on without its window.
    fn number(&self) -> Option<u64> {
        self.body.is_known().unwrap_or(!self.link.gone.load(Ordering::Acquire)).then_some(self.id.0)
    }

    fn redraws(&self) -> bool {
        self.body.ask(Source::redraws).unwrap_or(false)
    }

    fn note(&self, manner: &[u8]) {
        self.body.note(manner);
    }

    fn watch(&self, on: bool) {
        self.body.watch(on);
    }

    fn hold(&self, lines: usize) {
        if self.takes_parts() && !self.body.hold(lines) {
            self.link.hold(self.id, lines);
        }
    }

    fn takes_parts(&self) -> bool {
        self.link.holds.load(Ordering::Relaxed)
    }

    fn choose(&self) {
        self.body.say(&Ask::Choose);
    }

    fn clear(&self, screen_too: bool) -> bool {
        self.body.clear(screen_too)
    }

    fn leave(mut self: Box<Self>, state: &mut dyn FnMut() -> Vec<u8>) -> bool {
        let left = self.body.leave(state).unwrap_or_else(|| self.link.leave(self.id, &state()));
        // One that hangs has it until this process ends, and keeps it then. Nobody meant to end it.
        self.left = left || self.link.is_silent();
        left
    }
}

#[cfg(unix)]
impl Drop for Shell {
    fn drop(&mut self) {
        // One without a daemon ends with its terminal.
        if !self.left && !self.body.end() {
            let _ = self.link.send(&Ask::End { shell: self.id }, &[]);
        }
        // This and the daemon's own hold it.
        if Arc::strong_count(&self.link) == 1 {
            self.link.close();
        }
    }
}

#[cfg(windows)]
impl Source for Shell {
    fn writer(&self) -> Writer {
        self.input.clone()
    }

    fn pid(&self) -> Option<u32> {
        self.session.as_ref()?.pid()
    }

    fn resize(&self, size: Size) -> Result<()> {
        self.session.as_ref().map_or(Ok(()), |s| s.resize(size))?;
        if FETCHES {
            self.link.send(&Ask::Resize { shell: self.id, size }, &[])?;
        }
        Ok(())
    }

    fn running(&self) -> Option<String> {
        self.session.as_ref()?.running()
    }

    fn running_within(&self, question: &ori_pty::Question) -> Result<Option<String>, Late> {
        self.session.as_ref().map_or(Ok(None), |s| s.running_within(question))
    }

    fn command_within(&self, question: &ori_pty::Question) -> Result<Option<Running>, Late> {
        self.session.as_ref().map_or(Ok(None), |s| s.command_within(question))
    }

    fn hides(&self) -> Option<bool> {
        self.session.as_ref()?.hides()
    }

    fn directory(&self) -> Option<PathBuf> {
        self.session.as_ref()?.directory()
    }

    fn redraws(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.redraws())
    }

    fn clears(&self) -> Clears {
        self.session.as_ref().map_or(Clears::Nothing, |s| s.clears())
    }

    fn clear(&self, screen_too: bool) -> bool {
        !screen_too || self.clears() == Clears::Around && self.link.send(&Ask::ClearAround { shell: self.id }, &[]).is_ok()
    }

    /// None once it can no longer go on without its window.
    fn number(&self) -> Option<u64> {
        (!self.link.gone.load(Ordering::Acquire)).then_some(self.id.0)
    }

    fn note(&self, manner: &[u8]) {
        // Without it a shell is only less at home after its window died.
        let _ = self.note.write(manner);
    }

    fn hold(&self, lines: usize) {
        self.link.hold(self.id, lines);
    }

    fn takes_parts(&self) -> bool {
        self.link.holds.load(Ordering::Relaxed)
    }

    fn leave(mut self: Box<Self>, state: &mut dyn FnMut() -> Vec<u8>) -> bool {
        if let Some(session) = self.session.take() {
            session.stop();
        }
        let left = self.link.leave(self.id, &state());
        // One that hangs has it until this process ends, and keeps it then. Nobody meant to end it.
        self.left = left || self.link.is_silent();
        left
    }
}

#[cfg(windows)]
impl Drop for Shell {
    fn drop(&mut self) {
        // One without a daemon ends with its terminal.
        if !self.left {
            let _ = self.link.send(&Ask::End { shell: self.id }, &[]);
        }
        // This and the daemon's own hold it.
        if Arc::strong_count(&self.link) == 1 {
            self.link.close();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::wire::ShellId;
    use serde_json::Value;
    use std::os::unix::net::UnixListener;

    /// Answers as a daemon of an older number with one shell, for so many lines one after the
    /// other, and gives all it was asked.
    fn old(folder: &Path, protocol: u32, shell: u64, kept: &'static str, lines: usize) -> thread::JoinHandle<Vec<Value>> {
        let socket = &folder.join(name(protocol));
        private(socket).unwrap();
        let listener = UnixListener::bind(socket).unwrap();
        thread::spawn(move || {
            let mut asked = Vec::new();
            for line in listener.incoming().take(lines).map(Result::unwrap) {
                while let Some(received) = receive::<Value>(&line).unwrap() {
                    let ask = received.message.unwrap();
                    if ask.get("hello").is_some() {
                        send(&line, &Tell::Hello { protocol, version: "old".into(), line: None, clears: false, shares: false, holds: false }, With::default()).unwrap();
                    } else if ask == "list" {
                        let shells = vec![Listed { shell: ShellId(shell), pid: None, held: false }];
                        send(&line, &Tell::Listed { shells, kept: vec![kept.into()] }, With::default()).unwrap();
                    }
                    asked.push(ask);
                    if !received.rest.is_empty() {
                        asked.push(String::from_utf8(received.rest).unwrap().into());
                    }
                }
            }
            asked
        })
    }

    /// Not by its real path, which can be longer, and that of a socket has to be short.
    fn place() -> PathBuf {
        let place = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().join(".local/test");
        std::fs::create_dir_all(&place).unwrap();
        place
    }

    #[test]
    fn what_each_older_version_left_is_reached_beside_that_of_the_others() {
        let folder = place().join(format!("both-{}", std::process::id()));
        let older = Older::new(&Daemon::socket(&folder));
        // The first is looked at three times, the other twice, and a shell of it is taken then.
        let (three, four) = (old(&folder, 3, 7, "of 3", 3), old(&folder, 4, 8, "of 4", 2));
        let all = older.all();
        assert_eq!(all.iter().map(|d| (d.left(), d.kept())).collect::<Vec<_>>(), [(vec![7], vec!["of 3".to_string()]), (vec![8], vec!["of 4".into()])]);
        drop(all);
        let holds = older.with(8).unwrap();
        assert_eq!((holds.0.protocol, holds.left()), (4, vec![8]));
        // The one that is held is not reached anew, or it would have two lines of one window.
        assert_eq!(older.all().iter().map(|d| d.left()).collect::<Vec<_>>(), [[7], [8]]);
        older.keep("w");
        drop(holds);
        older.set_down("w", &[8]);
        older.keep("later");
        assert!(older.held().is_empty(), "it would keep the daemon from ending");
        let (three, four) = (three.join().unwrap(), four.join().unwrap());
        assert_eq!(four[four.len() - 4..], [json!("keep"), json!("w"), json!({ "set_down": { "shells": [8] } }), json!("w")]);
        // It has no shell of this window, and is not asked to begin one.
        assert!(three.iter().all(|a| a == "list" || a.get("hello").is_some()), "{three:?}");
        assert!([three, four].concat().iter().all(|a| a.get("start").is_none()));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn an_older_daemon_is_let_go_once_its_last_shell_is_gone() {
        let folder = place().join(format!("gone-{}", std::process::id()));
        let older = Older::new(&Daemon::socket(&folder));
        let asked = old(&folder, 4, 8, "of 4", 1);
        // What a shell has of its daemon.
        let shell = older.with(8).unwrap();
        older.keep("w");
        older.let_go();
        assert_eq!(older.held().len(), 1);
        drop(shell);
        // It hears nothing more of the windows, which are as they were.
        older.let_go();
        assert!(older.held().is_empty());
        // That ends only once the line is closed.
        let asked = asked.join().unwrap();
        assert_eq!(asked[asked.len() - 2..], [json!("keep"), json!("w")]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_daemon_of_the_version_before_is_spoken_to_in_its_own_words() {
        let folder = place().join(format!("old-{}", std::process::id()));
        let own = Daemon::socket(&folder);
        let older = Older::new(&own);
        assert!(older.all().is_empty());
        // Two look and leave, and one takes a shell.
        let asked = old(&folder, 3, 7, "windows", 3);
        let all = older.all();
        assert_eq!((all.len(), all[0].left(), all[0].kept()), (1, vec![7], vec!["windows".to_string()]));
        drop(all);
        assert!(older.with(8).is_none());
        let holds = older.with(7).unwrap();
        // It would answer that with a refusal, which would be taken for its next answer.
        holds.0.hold(ShellId(7), 50_000);
        assert_eq!(holds.left(), [7]);
        older.keep("w");
        // As if its shell was left.
        drop(holds);
        older.set_down("w", &[7]);
        older.keep("later");
        assert!(older.held().is_empty(), "it would keep the daemon from ending");
        let asked = asked.join().unwrap();
        assert!(asked.iter().all(|a| a.get("hold").is_none()), "{asked:?}");
        assert_eq!(asked[0]["hello"]["protocol"], 3);
        assert_eq!(asked[asked.len() - 2..], [json!({ "keep": { "windows": "w" } }), json!({ "set_down": { "windows": "w", "shells": [7] } })]);
        // One of a later number is known to be there, and is told nothing.
        assert_eq!(Daemon::stranger(&own), None);
        let _later = UnixListener::bind(folder.join(name(PROTOCOL + 1))).unwrap();
        assert_eq!(Daemon::stranger(&own), Some(PROTOCOL + 1));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_shell_that_comes_when_nobody_waits_any_more_is_given_back() {
        let (here, daemon) = Line::pair().unwrap();
        let link = Daemon::over(Path::new("nobody listens here"), here, None, PROTOCOL).unwrap();
        let hears = || receive::<Ask>(&daemon).unwrap().unwrap();
        let shell = ShellId(7);
        let size = Size { rows: 24, columns: 80, width: 640, height: 384 };
        let taken = Tell::Taken { shell, pid: None, size, blank: false, redraws: false, clears: false };
        let started = Tell::Started { shell, pid: None, redraws: false, clears: false };
        for (tell, back) in [(taken, Ask::Leave { shell }), (started, Ask::End { shell })] {
            let late = link.0.question(&Ask::Take { shell }, &[]).unwrap().answer(Instant::now());
            assert!(late.err().unwrap().is::<Silent>() && link.is_silent());
            assert!(link.list().unwrap_err().is::<Silent>(), "it is asked before it has answered");
            assert_eq!(hears().message.unwrap(), Ask::Take { shell });
            send(&daemon, &tell, With { rest: b"its state", handed: None }).unwrap();
            let given = hears();
            assert_eq!((given.message.unwrap(), &given.rest[..]), (back, &b"its state"[..]));
            while link.is_silent() {
                thread::yield_now();
            }
        }
        // One that is ended while it hangs is gone, and another can begin.
        assert!(link.0.question(&Ask::List, &[]).unwrap().answer(Instant::now()).is_err() && link.is_silent() && !link.is_gone());
        drop(daemon);
        while link.is_silent() {
            thread::yield_now();
        }
        assert!(link.is_gone());
    }

    /// A Mac does not always wake a daemon that begins to read just as the line is shut, but does so
    /// once it is closed. One that is waited for with the line still open would never end.
    #[test]
    fn a_daemon_that_was_started_here_is_waited_for_with_its_line_closed() {
        use std::os::unix::fs::MetadataExt;
        let (here, there) = Line::pair().unwrap();
        let known = |path: &Path| std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()));
        let line = known(&Path::new("/dev/fd").join(std::os::fd::AsRawFd::as_raw_fd(&here).to_string())).unwrap();
        let open = || std::fs::read_dir("/dev/fd").unwrap().flatten().filter(|f| known(&f.path()) == Some(line)).count();
        assert_eq!(open(), 1);
        // It lives for as long as the test wants.
        let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).spawn().unwrap();
        let lives = child.stdin.take().unwrap();
        let daemon = Daemon::over(Path::new("nobody listens here"), here, Some(child), PROTOCOL).unwrap();
        drop(daemon);
        // A bound on a broken test, not a wait.
        let until = Instant::now() + Duration::from_secs(60);
        while open() > 0 {
            assert!(Instant::now() < until, "the line is still open {} times", open());
            thread::yield_now();
        }
        drop((lives, there));
    }

    /// As if the thread that reads was not woken by the line.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_line_that_is_shut_here_is_read_no_more_though_it_wakes_nobody() {
        let (here, _there) = Line::pair().unwrap();
        let daemon = Daemon::over(Path::new("nobody listens here"), here, None, PROTOCOL).unwrap();
        std::io::Write::write_all(&mut &daemon.0.shuts, &[0]).unwrap();
        // A bound on a broken test, not a wait.
        let until = Instant::now() + Duration::from_secs(60);
        while !daemon.0.gone.load(Ordering::Acquire) {
            assert!(Instant::now() < until, "it is still read");
            thread::yield_now();
        }
    }

    struct Quiet;

    impl Sink for Quiet {
        fn output(&mut self, _: &[u8]) {}
        fn exited(&mut self, _: u32) {}
        fn state(&mut self) -> Option<Vec<u8>> {
            Some(Vec::new())
        }
    }

    /// What is said on another line than the leaving may be read after it, and would then count as
    /// the word of whoever still shows the shell.
    #[test]
    fn how_much_is_held_is_said_on_the_line_on_which_a_shell_is_left() {
        let folder = place().join(format!("hold-{}", std::process::id()));
        let socket = Daemon::socket(&folder);
        private(&socket).unwrap();
        // The test is the daemon.
        let listener = UnixListener::bind(&socket).unwrap();
        // A bound on a broken test, not a wait: all that is waited for is said. A Mac takes none for a
        // line that the other side has closed, so each has it from its beginning.
        let bound = |line: &Line| line.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let hear = |line: &Line| receive::<Ask>(line).expect("nothing was said on this line").unwrap().message.unwrap();
        let joins = || {
            let (line, _) = listener.accept().unwrap();
            bound(&line);
            assert!(matches!(hear(&line), Ask::Hello { beside: Some(1), .. }));
            send(&line, &Tell::Hello { protocol: PROTOCOL, version: "new".into(), line: Some(2), clears: true, shares: true, holds: true }, With::default()).unwrap();
            line
        };
        let shell = ShellId(7);
        let size = Size { rows: 24, columns: 80, width: 640, height: 384 };
        let holds = |lines| Ask::Hold { shell, lines };
        for given in [true, false] {
            let (here, first) = Line::pair().unwrap();
            bound(&first);
            let daemon = Daemon::over(&socket, here, None, PROTOCOL).unwrap();
            daemon.0.holds.store(true, Ordering::Relaxed);
            daemon.0.bodies.window(Some(1), true);
            let (program, terminal) = ori_pty::Program::start(&Spec { command: vec!["/bin/cat".into()], ..Spec::default() }, size, None).unwrap();
            let note = || Note::from(std::os::fd::OwnedFd::from(File::open("/dev/null").unwrap()));
            let (again, (_ends, code)) = (terminal.copy().unwrap(), channel());
            let shown = daemon.shell(shell, program.pid(), size, Some((terminal, note())), Some(code), |_| Box::new(Quiet)).unwrap();
            shown.hold(1);
            assert_eq!(hear(&first), holds(1));

            send(&first, &Tell::Share { shell }, With::default()).unwrap();
            let line = joins();
            assert!(matches!(hear(&line), Ask::Give { .. }));
            // It is neither alone nor beside others now.
            shown.hold(2);
            if given {
                send(&line, &Tell::Joined { shell, pid: None }, With::default()).unwrap();
                assert_eq!(hear(&line), holds(2));
                shown.hold(3);
                assert_eq!(hear(&line), holds(3));
                // It is alone again, and leaves on this line still.
                send(&line, &Tell::Alone { shell }, With { rest: &[], handed: Some(&(again, note())) }).unwrap();
                assert_eq!(hear(&line), Ask::Got { shell });
                send(&line, &Tell::Yours, With::default()).unwrap();
                shown.hold(4);
                assert_eq!(hear(&line), holds(4));
                let leaves = thread::spawn(move || hear(&line));
                assert!(shown.leave(&mut Vec::new));
                assert_eq!(leaves.join().unwrap(), Ask::Leave { shell });
            } else {
                send(&line, &Tell::Refused { why: "no".into() }, With::default()).unwrap();
                let line = joins();
                assert_eq!((hear(&line), hear(&line)), (holds(2), Ask::Keeps { shell }));
                drop(shown);
                assert_eq!(hear(&first), Ask::End { shell });
            }
            drop(daemon);
            assert!(receive::<Ask>(&first).unwrap().is_none(), "something was said on the line of the window");
            drop(program);
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn nothing_is_told_after_a_message_that_went_only_in_part() {
        let (here, daemon) = Line::pair().unwrap();
        let link = Daemon::over(Path::new("nobody listens here"), here, None, PROTOCOL).unwrap();
        let shell = ShellId(7);
        assert!(link.0.question(&Ask::Take { shell }, &[]).unwrap().answer(Instant::now()).is_err());
        receive::<Ask>(&daemon).unwrap().unwrap();
        // It comes late, and is given back to one that reads nothing more.
        let size = Size { rows: 24, columns: 80, width: 640, height: 384 };
        let state = vec![b'x'; 8 << 20];
        send(&daemon, &Tell::Taken { shell, pid: None, size, blank: false, redraws: false, clears: false }, With { rest: &state, handed: None }).unwrap();
        while *lock(&link.0.owed) {
            thread::yield_now();
        }
        assert!(link.is_silent());
        assert!(link.0.send(&Ask::List, &[]).unwrap_err().is::<Silent>());
        link.0.close();
        let mut got = Vec::new();
        let _ = std::io::Read::read_to_end(&mut &daemon, &mut got);
        assert!(got.len() < state.len() && got.ends_with(b"xxxx"), "{} bytes, and at the end {:?}", got.len(), String::from_utf8_lossy(&got[got.len().saturating_sub(80)..]));
    }

    #[test]
    fn a_daemon_that_does_not_say_that_it_is_ready_is_not_waited_for() {
        let why = |script: &str| {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", script]);
            launch(command).unwrap_err().to_string()
        };
        // It lives on, and does nothing more.
        let silent = why("echo not ready; exec >&- 2>&-; kill -STOP $$");
        assert!(silent.ends_with("service: it stopped before it was ready and gave no reason"), "{silent}");
        let ended = why("echo no room >&2; exit 1");
        assert!(ended.ends_with("service: no room"), "{ended}");
    }

    #[test]
    fn a_daemon_that_does_not_say_that_it_shares_well_is_not_asked_to_on_a_mac() {
        // As the first with this protocol greets.
        let old = json!({ "hello": { "protocol": 4, "version": "0.9.1", "line": 1, "clears": true } });
        let Tell::Hello { shares, .. } = serde_json::from_value(old).unwrap() else { panic!("it is no greeting") };
        assert!(!may_share(shares, true) && may_share(shares, false) && may_share(true, true));
    }

    #[test]
    fn a_daemon_and_a_window_of_before_know_nothing_of_a_console_that_clears() {
        // As one of 0.9.1 tells of a shell: it is not asked for what it does not know.
        let old = json!({ "started": { "shell": 7, "pid": 8 } });
        let Tell::Started { clears, .. } = serde_json::from_value(old).unwrap() else { panic!("no shell was started") };
        assert!(!clears);
        // As a window of 0.9.1 reads it.
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Old {
            Started { shell: ShellId, pid: Option<u32> },
        }
        let new = serde_json::to_value(Tell::Started { shell: ShellId(7), pid: Some(8), redraws: false, clears: true }).unwrap();
        let Old::Started { shell, pid } = serde_json::from_value(new).unwrap();
        assert_eq!((shell, pid), (ShellId(7), Some(8)));
    }

    #[test]
    fn a_daemon_does_not_run_at_the_socket_of_another_version() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/number-{}", std::process::id()));
        let why = crate::run(&folder.join("shells-3")).unwrap_err().to_string();
        assert!(why.contains("another version uses it"), "{why}");
        assert!(!folder.exists());
    }
}
