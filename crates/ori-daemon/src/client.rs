//! A window's side: finding the daemon or starting it, and shells that belong to it.

use crate::system::{self, FETCHES, Line, Note, private};
use crate::wire::{Ask, Listed, PROTOCOL, ShellId, Tell, With, pack, receive, send};
use crate::gate;
#[cfg(unix)]
use crate::view::{Bodies, Body};
#[cfg(unix)]
use crate::views::Counts;
use anyhow::{Context, Result, bail};
#[cfg(windows)]
use ori_pty::Clears;
use ori_pty::{Hear, HearOn, Host, Late, Session, Sink, Size, Source, Spec, State, Terminal, Writer};
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::net::Shutdown;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

/// The daemon, for as long as a window is connected to it.
pub struct Daemon(Arc<Link>);

struct Link {
    /// One message at a time.
    sending: Mutex<Line>,
    /// Answers come in the order of the questions, so one is asked at a time.
    answers: Mutex<Receiver<Answer>>,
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
}

impl Older {
    /// Those beside the daemon with this socket.
    pub fn new(socket: &Path) -> Self {
        Self { socket: socket.into(), held: Mutex::default() }
    }

    /// All that run now.
    pub fn all(&self) -> Vec<Daemon> {
        (OLDEST..PROTOCOL).filter_map(|n| self.reach(n)).collect()
    }

    /// The one that has a shell, which is about to be taken up.
    pub fn with(&self, shell: u64) -> Option<Daemon> {
        let daemon = self.all().into_iter().find(|d| d.list().is_ok_and(|l| l.0.iter().any(|s| s.shell.0 == shell)))?;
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
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn reach(&self, protocol: u32) -> Option<Daemon> {
        if let Some(daemon) = self.held().get(&protocol).filter(|d| !d.0.gone.load(Ordering::Acquire)) {
            return Some(Daemon(daemon.0.clone()));
        }
        private(&self.socket).ok()?;
        let line = system::connect(&self.socket.with_file_name(name(protocol))).ok()?;
        Daemon::greet(&self.socket.with_file_name(name(protocol)), line, None, protocol).ok()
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

    /// Finds it, or has `start` begin it, which must run [`crate::run`] on that socket.
    pub fn connect(socket: &Path, start: impl FnOnce() -> Command) -> Result<Self> {
        private(socket)?;
        let gate = gate(socket)?;
        gate.lock()?;
        // The gate stays shut until the daemon has counted this one in.
        if let Ok(stream) = system::connect(socket)
            && let Ok(daemon) = Self::greet(socket, stream, None, PROTOCOL)
        {
            return Ok(daemon);
        }
        // There is none, or it was just about to die.
        let child = launch(start())?;
        Self::greet(socket, system::connect(socket)?, Some(child), PROTOCOL)
    }

    /// `protocol` is its number, which may be an older one.
    #[cfg_attr(windows, allow(unused_variables))]
    fn greet(socket: &Path, stream: Line, child: Option<Child>, protocol: u32) -> Result<Self> {
        let (told, answers) = channel();
        let (reading, wanted) = (stream.try_clone()?, Wanted::default());
        let began = child.as_ref().map(Child::id);
        let (hears, gone) = (wanted.clone(), Arc::new(AtomicBool::new(false)));
        let ends = gone.clone();
        #[cfg(unix)]
        let bodies = Arc::new(Bodies::new(socket));
        #[cfg(unix)]
        let shares = bodies.clone();
        thread::Builder::new().name("daemon".into()).stack_size(256 << 10).spawn(move || {
            listen(&reading, &told, &hears, #[cfg(unix)] &shares);
            ends.store(true, Ordering::Release);
            drop(told);
            // One that this process started leaves its number behind until it is asked for.
            child.map(|mut c| c.wait())
        })?;
        let daemon = Self(Arc::new(Link { sending: Mutex::new(stream), answers: Mutex::new(answers), wanted, gone, protocol, began, holds: AtomicBool::new(false), shares: AtomicBool::new(false), #[cfg(unix)] bodies }));
        match daemon.0.ask(&hello(protocol, None), &[])?.tell {
            Tell::Hello { protocol: theirs, line: _line, clears: _clears, holds, shares, .. } if theirs == protocol => {
                daemon.0.holds.store(holds, Ordering::Relaxed);
                daemon.0.shares.store(shares, Ordering::Relaxed);
                #[cfg(unix)]
                daemon.0.bodies.window(_line, _clears);
                Ok(daemon)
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
        self.list().is_err()
    }

    /// All shells there are, and what windows kept that are gone and left some.
    pub fn list(&self) -> Result<(Vec<Listed>, Vec<String>)> {
        match self.0.ask(&Ask::List, &[])?.tell {
            Tell::Listed { shells, kept } => Ok((shells, kept)),
            other => bail!("the daemon said {other:?}"),
        }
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
        let answer = self.0.ask(&Ask::Start { spec: spec.clone(), size }, &pack(&system::variables()))?;
        let Tell::Started { shell, pid, .. } = answer.tell else { bail!("the daemon said {:?}", answer.tell) };
        self.shell(shell, pid, size, answer.handed, answer.code, hear)
    }

    fn left(&self) -> Vec<u64> {
        let shells = self.list().map(|l| l.0).unwrap_or_default();
        shells.into_iter().filter(|s| !s.held).map(|s| s.shell.0).collect()
    }

    fn take(&self, number: u64, hear: HearOn) -> Result<Box<dyn Source>> {
        let shell = ShellId(number);
        let answer = self.0.ask(&Ask::Take { shell }, &[])?;
        let Tell::Taken { pid, size, blank, redraws, .. } = answer.tell else { bail!("the daemon said {:?}", answer.tell) };
        self.shell(shell, pid, size, answer.handed, answer.code, |writer| hear(State { bytes: &answer.state, size, blank, redraws }, writer))
    }

    #[cfg(unix)]
    fn join(&self, number: u64, size: Size, watches: bool, hear: HearOn) -> Result<Box<dyn Source>> {
        if !may_share(self.0.shares.load(Ordering::Relaxed), cfg!(target_os = "macos")) {
            bail!(OLD);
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

impl Link {
    fn send(&self, ask: &impl Serialize, rest: &[u8]) -> Result<()> {
        send(&self.sending.lock().unwrap_or_else(PoisonError::into_inner), ask, With { rest, handed: None })
    }

    fn ask(&self, ask: &Ask, rest: &[u8]) -> Result<Answer> {
        let answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        self.send(ask, rest)?;
        let answer = answers.recv().context("background session service has stopped")?;
        match answer.tell {
            Tell::Refused { why } => bail!(why),
            _ => Ok(answer),
        }
    }

    fn hold(&self, shell: ShellId, lines: usize) {
        if self.holds.load(Ordering::Relaxed) {
            // If it is gone, so are its copies.
            let _ = self.send(&Ask::Hold { shell, lines }, &[]);
        }
    }

    fn close(&self) {
        let _ = self.sending.lock().unwrap_or_else(PoisonError::into_inner).shutdown(Shutdown::Both);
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
fn listen(stream: &Line, told: &Sender<Answer>, wanted: &Wanted, #[cfg(unix)] bodies: &Arc<Bodies>) {
    let mut shells: HashMap<ShellId, Sender<u32>> = HashMap::new();
    // One may end while it is on its way here, and that is heard of first.
    let mut ended: HashMap<ShellId, u32> = HashMap::new();
    while let Ok(Some(received)) = receive::<Tell>(stream) {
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
                if !bodies.share(*shell) {
                    let _ = send(stream, &Ask::Keeps { shell: *shell }, With::default());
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
        if told.send(Answer { tell, state: received.rest, handed, code }).is_err() {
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

    fn running_within(&self, limit: Duration) -> Result<Option<String>, Late> {
        self.body.ask(|s| s.running_within(limit)).unwrap_or(Ok(None))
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
        self.link.hold(self.id, lines);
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
        self.left = match self.body.leave(state) {
            Some(left) => left,
            None => self.link.send(&Ask::Leave { shell: self.id }, &state()).is_ok(),
        };
        self.left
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

    fn running_within(&self, limit: Duration) -> Result<Option<String>, Late> {
        self.session.as_ref().map_or(Ok(None), |s| s.running_within(limit))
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
        self.left = self.link.send(&Ask::Leave { shell: self.id }, &state()).is_ok();
        self.left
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

    #[test]
    fn what_each_older_version_left_is_reached_beside_that_of_the_others() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test");
        std::fs::create_dir_all(&folder).unwrap();
        let folder = folder.canonicalize().unwrap().join(format!("both-{}", std::process::id()));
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
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test");
        std::fs::create_dir_all(&folder).unwrap();
        let folder = folder.canonicalize().unwrap().join(format!("gone-{}", std::process::id()));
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
        // The path of a socket has to be short.
        let place = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test");
        std::fs::create_dir_all(&place).unwrap();
        let folder = place.canonicalize().unwrap().join(format!("old-{}", std::process::id()));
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
