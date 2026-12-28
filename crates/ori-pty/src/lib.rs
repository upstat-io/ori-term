//! Child processes on a pseudo-terminal: Unix PTYs and Windows ConPTY.
//!
//! Reading and waiting each have a thread, and so has what is written and not taken at once,
//! so nothing here blocks the caller. Output and exit are delivered to a [`Sink`] that the caller supplies.

mod directory;
mod home;
#[cfg(unix)]
mod line;
mod marks;
mod running;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
pub mod windows;

pub use home::host;
pub use running::{Question, Running, family};
pub use system::{Terminal, shell};
#[cfg(unix)]
pub use unix::{open_more, peer, program};
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
use windows as system;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

/// A program that is to be started. Nothing has to be taken back for it here.
#[cfg(windows)]
pub fn program(name: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    std::process::Command::new(name)
}

/// Receives what the process produces, on background threads.
pub trait Sink: Send + 'static {
    fn output(&mut self, bytes: &[u8]);
    /// Called once, after the last output, unless the session was closed before.
    fn exited(&mut self, code: u32);
    /// The same if nobody can say any more what became of it.
    fn lost(&mut self) {
        self.exited(255);
    }

    /// What the terminal is after all that was output, as bytes that bring another one there.
    /// None if it cannot be shown elsewhere as well.
    fn state(&mut self) -> Option<Vec<u8>> {
        None
    }

    /// It could not keep up while others show the same, and goes on from here instead.
    fn again(&mut self, _state: State) {}

    /// What comes from now on was made for this size, which another window has.
    fn resized(&mut self, _size: Size) {}

    /// Whether it is the one of several that programs ask and tell what they want.
    fn answers(&mut self, _on: bool) {}

    /// Nobody else shows it any more, and its size is its own again.
    fn alone(&mut self) {}

    fn boxed(self) -> Box<dyn Sink>
    where
        Self: Sized,
    {
        Box::new(self)
    }
}

/// Whatever feeds a terminal and takes what is typed there. Letting go of it ends what runs
/// there, or leaves it to whoever owns it.
pub trait Source: Send {
    fn writer(&self) -> Writer;
    fn resize(&self, size: Size) -> Result<()>;
    /// The name of what runs, unless it is a shell that waits for a command.
    fn running(&self) -> Option<String>;
    /// The same for those that cannot wait: the system may take long to say it, as of a
    /// program that is stuck on a network folder.
    fn running_within(&self, _: &Question) -> Result<Option<String>, Late> {
        Ok(self.running())
    }
    /// The same with its arguments, from one look, so that both are of one program. None also where
    /// nobody can say them. They can hold secrets, and are for nothing that others read.
    fn command_within(&self, _: &Question) -> Result<Option<Running>, Late> {
        Ok(None)
    }
    /// Where the process in the foreground is.
    fn directory(&self) -> Option<PathBuf>;

    /// Whether a line is read there that does not show while it is typed, as for a password.
    /// None where that cannot be known.
    fn hides(&self) -> Option<bool> {
        None
    }

    /// Whether it draws the screen again from its top when that grew, and knows nothing of what
    /// left it before.
    fn redraws(&self) -> bool {
        false
    }

    /// Its first process, where that is known and on this machine.
    fn pid(&self) -> Option<u32> {
        None
    }

    /// By what it can be taken up again if this process dies, where it can.
    fn number(&self) -> Option<u64> {
        None
    }

    /// How the terminal is set, as bytes that set another one so. Whoever owns the program
    /// needs it if this process dies.
    fn note(&self, _manner: &[u8]) {}

    /// Whether it only watches, while others show the same.
    fn watch(&self, _on: bool) {}

    /// How many lines above the screen a copy of what it shows is to hold, if anybody has one.
    fn hold(&self, _lines: usize) {}

    /// Whether whoever keeps it when it is left takes a state of any length. Others take what one
    /// message holds.
    fn takes_parts(&self) -> bool {
        false
    }

    /// Has the program have the size of this one, where a size is chosen.
    fn choose(&self) {}

    /// How much of the screen can be cleared for the person.
    fn clears(&self) -> Clears {
        Clears::Above
    }

    /// The person has cleared the terminal here, `screen_too` as [`Source::clears`] says. Whoever
    /// has a copy of what it showed is to clear that too, or the lines would come back with it.
    /// False if a copy may keep them. To be called without a lock on the terminal.
    fn clear(&self, _screen_too: bool) -> bool {
        true
    }

    /// Lets go of a program that is to run on, and says whether it does. `state` gives what
    /// its terminal is once no more is read, and must not be kept from it by a lock.
    fn leave(self: Box<Self>, _state: &mut dyn FnMut() -> Vec<u8>) -> bool {
        false
    }
}

/// How much of a screen can be cleared, as somebody else may have a copy that programs draw by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clears {
    /// Everything above the prompt.
    Above,
    /// Everything but the row with the cursor.
    Around,
    /// Nothing of it, only the scrollback.
    Nothing,
}

/// There was no answer in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Late;

/// Asks on a thread of its own, which is left behind if the answer does not come.
fn within<T: Send + 'static>(limit: Duration, ask: impl FnOnce() -> T + Send + 'static) -> Result<T, Late> {
    static ASKING: AtomicUsize = AtomicUsize::new(0);
    within_of(&ASKING, limit, ask)
}

/// The same, with the count of those that ask at the moment.
fn within_of<T: Send + 'static>(asking: &'static AtomicUsize, limit: Duration, ask: impl FnOnce() -> T + Send + 'static) -> Result<T, Late> {
    /// Those that are stuck are not joined by more and more.
    const MOST: usize = 4;
    struct Done(&'static AtomicUsize);
    impl Drop for Done {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::Relaxed);
        }
    }
    let before = asking.fetch_add(1, Ordering::Relaxed);
    let done = Done(asking);
    if before >= MOST {
        return Err(Late);
    }
    let (sender, answer) = channel();
    let asking = move || {
        let said = ask();
        drop(done);
        let _ = sender.send(said);
    };
    thread::Builder::new().name("ask".into()).stack_size(128 << 10).spawn(asking).map_err(|_| Late)?;
    answer.recv_timeout(limit).map_err(|_| Late)
}

/// Makes who hears the output. It gets the writer first, so that it can answer what it reads.
pub type Hear = Box<dyn FnOnce(Writer) -> Box<dyn Sink>>;

/// Starts programs, and says who owns them.
pub trait Host {
    fn start(&self, spec: &Spec, size: Size, hear: Hear) -> Result<Box<dyn Source>>;

    /// Programs that run and have no window, by their numbers.
    /// Shows a program that a window has, beside that one, or one that nobody has. One that only
    /// `watches` types nothing into it and has no say in its size.
    fn join(&self, _number: u64, _size: Size, _watches: bool, _hear: HearOn) -> Result<Box<dyn Source>> {
        bail!("this cannot be shown in several windows")
    }

    fn left(&self) -> Vec<u64> {
        Vec::new()
    }

    /// Takes up one of those.
    fn take(&self, number: u64, _hear: HearOn) -> Result<Box<dyn Source>> {
        bail!("there is no program {number}")
    }

    /// Gives up its programs to whoever else asks for them: `wanted` is told of which, and is
    /// to leave it.
    fn yields(&self, _wanted: Box<dyn Fn(u64) + Send>) {}

    /// Remembers how the windows are, for whoever takes up what they leave.
    fn keep(&self, _windows: &str) {}

    /// Remembers how windows were whose programs were just left, for whoever takes those up.
    fn set_down(&self, _windows: &str, _programs: &[u64]) {}

    /// Lets go of whoever has none of the programs here any more, and only runs on for them. To be
    /// called after programs are gone, and what was left is set down.
    fn let_go(&self) {}

    /// What those kept that are gone and left programs.
    fn kept(&self) -> Vec<String> {
        Vec::new()
    }

    /// Whether somebody who may have programs does not answer. Then `left` and `kept` do not tell of
    /// all there are.
    fn is_silent(&self) -> bool {
        false
    }
}

/// Returns freed memory to the system. glibc keeps the pages of many small pieces, such as
/// lines, for whatever may come.
pub fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: it takes no pointers, and may be called from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// The state of a terminal that somebody else had.
pub struct State<'a> {
    /// Bytes that bring another one there.
    pub bytes: &'a [u8],
    pub size: Size,
    /// How it is set is all that is known, as whoever showed it died.
    pub blank: bool,
    /// As [`Source::redraws`] of what it comes from.
    pub redraws: bool,
}

/// Makes who hears the output of a program that ran before.
pub type HearOn = Box<dyn FnOnce(State, Writer) -> Box<dyn Sink> + Send>;

/// Programs that belong to this process and end with it.
pub struct Own;

impl Host for Own {
    fn start(&self, spec: &Spec, size: Size, hear: Hear) -> Result<Box<dyn Source>> {
        Ok(Box::new(Session::spawn(spec, size, hear)?))
    }
}

impl Sink for Box<dyn Sink> {
    fn output(&mut self, bytes: &[u8]) {
        (**self).output(bytes);
    }

    fn exited(&mut self, code: u32) {
        (**self).exited(code);
    }

    fn lost(&mut self) {
        (**self).lost();
    }

    fn state(&mut self) -> Option<Vec<u8>> {
        (**self).state()
    }

    fn again(&mut self, state: State) {
        (**self).again(state);
    }

    fn resized(&mut self, size: Size) {
        (**self).resized(size);
    }

    fn answers(&mut self, on: bool) {
        (**self).answers(on);
    }

    fn alone(&mut self) {
        (**self).alone();
    }

    fn boxed(self) -> Box<dyn Sink> {
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    /// Empty runs the user's shell.
    pub command: Vec<String>,
    #[serde(with = "any_path")]
    pub directory: Option<PathBuf>,
    /// Added to the inherited environment; `None` removes a variable.
    pub environment: BTreeMap<String, Option<String>>,
    /// The machine it runs on, unless it is this one. Only who chooses the [`Host`] looks at it.
    #[serde(skip)]
    pub host: Option<String>,
    /// Another machine is to have the shell mark its prompts, as nobody here can.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub marks: bool,
    /// Windows has it run in the console of the system, though a newer one comes along. To other
    /// systems it means nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub systems_console: bool,
    /// What the program inherits instead of the variables of whoever starts it. It goes to another
    /// process beside this and not in it, as it need not be text.
    #[serde(skip)]
    pub inherited: Option<Arc<Inherited>>,
}

/// Variables of another program. They may hold secrets, so nothing prints them or writes them down.
#[derive(Clone, PartialEq)]
pub struct Inherited(pub Variables);

impl std::fmt::Debug for Inherited {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(out, "{} variables", self.0.len())
    }
}

impl Spec {
    /// What a variable will be there, unless what tells a program its terminal changes it.
    pub fn variable(&self, name: &str) -> Option<String> {
        let own = |(known, value): &(OsString, OsString)| (if cfg!(windows) { known.eq_ignore_ascii_case(name) } else { known == name }).then(|| value.to_str().map(String::from));
        match (self.environment.get(name), self.inherited()) {
            (Some(value), _) => value.clone(),
            (None, Some(all)) => all.iter().find_map(own).flatten(),
            (None, None) => std::env::var(name).ok(),
        }
    }

    pub fn inherited(&self) -> Option<&Variables> {
        self.inherited.as_ref().map(|i| &i.0)
    }
}

/// A path as it is, though it may be no text.
mod any_path {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::ffi::OsString;
    use std::path::PathBuf;

    pub fn serialize<S: Serializer>(path: &Option<PathBuf>, to: S) -> Result<S::Ok, S::Error> {
        path.as_ref().map(|p| p.as_os_str().to_os_string()).serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<PathBuf>, D::Error> {
        Ok(Option::<OsString>::deserialize(from)?.map(PathBuf::from))
    }
}

/// `width` and `height` are of all cells together, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub rows: u16,
    pub columns: u16,
    pub width: u16,
    pub height: u16,
}

/// Queues input for a process, from any thread. Input to a process that has
/// exited is dropped.
#[derive(Clone)]
pub struct Writer(To);

#[derive(Clone)]
enum To {
    Queue { queue: Sender<Queued>, counts: Arc<Counts> },
    #[cfg(unix)]
    Line(Arc<line::Typing>),
    Function(Arc<dyn Fn(Vec<u8>, Input) + Send + Sync>),
}

/// Bytes that were not written yet.
#[derive(Default)]
struct Counts {
    waiting: AtomicUsize,
    answers: AtomicUsize,
}

/// Where what is written comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// The person, or whoever types for them.
    Typed,
    /// The terminal, which a program asked for something.
    Answer,
}

struct Queued {
    bytes: Vec<u8>,
    answer: bool,
    /// Hears when they are written.
    written: Option<Sender<()>>,
}

/// A program that asks and never reads must not fill the memory with answers.
const MOST_ANSWERS: usize = 1 << 20;
/// Nor must one that types into a program that reads nothing.
const MOST_OFFERED: usize = 1 << 20;

/// A program does not read what is written to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Full {
    /// Bytes that wait for it.
    pub waiting: usize,
}

impl std::fmt::Display for Full {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the program in the pane is not accepting input, with {} bytes waiting", self.waiting)
    }
}

impl std::error::Error for Full {}

impl Writer {
    /// One whose input a thread passes on, for as long as there is a copy of it.
    pub fn to(target: impl Write + Send + 'static) -> Result<Self> {
        let (queue, queued) = channel();
        let counts = Arc::<Counts>::default();
        let input = Self(To::Queue { queue, counts: counts.clone() });
        thread::Builder::new().name("pty-write".into()).spawn(move || write_all(target, queued, &counts))?;
        Ok(input)
    }

    /// One that hands all of it to `take` at once, on the thread that writes, and so needs none
    /// of its own. `take` must not wait there.
    pub fn through(take: impl Fn(Vec<u8>, Input) + Send + Sync + 'static) -> Self {
        Self(To::Function(Arc::new(take)))
    }

    /// Writes what the person typed or pasted, which is never refused.
    pub fn write(&self, bytes: impl Into<Vec<u8>>) {
        self.put(Queued { bytes: bytes.into(), answer: false, written: None });
    }

    /// Writes what a program asked for, unless it has too many answers waiting.
    pub fn answer(&self, bytes: Vec<u8>) {
        self.put(Queued { bytes, answer: true, written: None });
    }

    /// Writes for a program that types here, and refuses if too much waits already.
    pub fn offer(&self, bytes: impl Into<Vec<u8>>) -> Result<(), Full> {
        let waiting = match &self.0 {
            To::Queue { counts, .. } => counts.waiting.load(Ordering::Relaxed),
            #[cfg(unix)]
            To::Line(typing) => typing.waiting(),
            To::Function(_) => 0,
        };
        if waiting >= MOST_OFFERED {
            return Err(Full { waiting });
        }
        self.write(bytes);
        Ok(())
    }

    /// Writes and waits until the terminal has taken it, for more than may be held in
    /// memory. False if the program is gone.
    pub fn write_through(&self, bytes: Vec<u8>) -> bool {
        if let To::Function(take) = &self.0 {
            take(bytes, Input::Typed);
            return true;
        }
        let (written, heard) = channel();
        self.put(Queued { bytes, answer: false, written: Some(written) });
        heard.recv().is_ok()
    }

    /// From now on it goes to `to`, from every copy of this, beginning with what the terminal has
    /// not taken yet. `to` must not write here. Only for the terminal of a [`Session`] on Unix.
    #[cfg(unix)]
    pub fn turn(&self, to: impl Fn(Vec<u8>, Input) + Send + Sync + 'static) {
        if let To::Line(typing) = &self.0 {
            typing.turn(Arc::new(to));
        }
    }

    fn put(&self, queued: Queued) {
        match &self.0 {
            To::Queue { queue, counts } => {
                if queued.answer && counts.answers.load(Ordering::Relaxed) >= MOST_ANSWERS {
                    return;
                }
                counts.waiting.fetch_add(queued.bytes.len(), Ordering::Relaxed);
                if queued.answer {
                    counts.answers.fetch_add(queued.bytes.len(), Ordering::Relaxed);
                }
                let _ = queue.send(queued);
            }
            #[cfg(unix)]
            To::Line(typing) => typing.put(queued),
            To::Function(take) => take(queued.bytes, if queued.answer { Input::Answer } else { Input::Typed }),
        }
    }
}

#[cfg(unix)]
impl Terminal {
    /// Nothing stands between a program and whoever draws it.
    pub fn redraws(&self) -> bool {
        false
    }
}

/// The terminal itself, until it is closed. Held by nobody else on Unix, where
/// closing it is what ends the programs in it.
type Master = Arc<Mutex<Option<Terminal>>>;

/// The variables that a program begins with.
pub type Variables = Vec<(OsString, OsString)>;

/// A program that runs on a terminal. It goes on when this is dropped.
pub struct Program(system::First);

impl Program {
    /// Starts it, and gives our end of its terminal, which nobody reads yet. `inherited`
    /// takes the place of the variables that this process has.
    pub fn start(spec: &Spec, size: Size, inherited: Option<&Variables>) -> Result<(Self, Terminal)> {
        let command = command(spec, inherited);
        #[cfg(unix)]
        let started = system::start(command, size);
        #[cfg(windows)]
        let started = system::start(command, size, spec.systems_console);
        let (child, terminal) = started.with_context(|| format!("Could not start {}", describe(spec)))?;
        Ok((Self(child), terminal))
    }

    pub fn pid(&self) -> Option<u32> {
        self.0.pid()
    }

    /// Waits for its end, and says what it ended with.
    pub fn wait(mut self) -> u32 {
        self.0.wait()
    }
}

/// Who heard a session that was stopped, and who tells what its program ends with.
pub type Stopped = (Box<dyn Sink>, Receiver<u32>);

/// Closing it ends its processes, unless they asked to outlive their terminal.
pub struct Session {
    master: Master,
    input: Writer,
    hold: system::Hold,
    pid: Option<u32>,
    /// None can be waited for on Windows, where a read ends only with its program.
    #[cfg(unix)]
    reading: Option<thread::JoinHandle<Option<Stopped>>>,
}

impl Session {
    /// `sink` gets the writer first, so that it can answer what it reads.
    pub fn spawn<S: Sink>(spec: &Spec, size: Size, sink: impl FnOnce(Writer) -> S) -> Result<Self> {
        let (program, terminal) = Program::start(spec, size, spec.inherited())?;
        let ends = system::open(&terminal, &program.0)?;
        let (told, code) = channel();
        let session = Self::with(terminal, ends, program.pid(), code, sink)?;
        let ended = system::Ended::of(&session.master);
        thread::Builder::new().name("pty-wait".into()).spawn(move || {
            // The receiver is gone only when the session is being torn down.
            let _ = told.send(program.wait());
            ended.told();
        })?;
        Ok(session)
    }

    /// Reads and writes a terminal whose program belongs to somebody else, who sends what
    /// it ended with. It ends once nobody has its terminal any more.
    #[cfg(unix)]
    pub fn over<S: Sink>(terminal: Terminal, pid: Option<u32>, code: Receiver<u32>, sink: impl FnOnce(Writer) -> S) -> Result<Self> {
        let ends = system::ends(&terminal)?;
        Self::with(terminal, ends, pid, code, sink)
    }

    fn with<S: Sink>(terminal: Terminal, (hold, reader, input): system::Ends, pid: Option<u32>, code: Receiver<u32>, sink: impl FnOnce(Writer) -> S) -> Result<Self> {
        let sink = sink(input.clone());
        let _reading = thread::Builder::new().name("pty-read".into()).spawn(move || read_all(reader, code, sink).map(|(sink, code)| (sink.boxed(), code)))?;
        Ok(Self { master: Arc::new(Mutex::new(Some(terminal))), input, hold, pid, #[cfg(unix)] reading: Some(_reading) })
    }

    /// Reads no more. All that was read has gone to the sink when this returns, and what
    /// comes after that is for whoever reads next.
    #[cfg(unix)]
    pub fn stop(self) {
        drop(self.stop_for());
    }

    /// The same, and gives back who heard it, unless the program has ended.
    #[cfg(unix)]
    pub fn stop_for(mut self) -> Option<Stopped> {
        let reading = self.reading.take();
        drop(self);
        // One that failed reads no more either.
        reading?.join().ok()?
    }

    /// One that reads nothing, as somebody else does.
    #[cfg(unix)]
    pub fn beside(terminal: Terminal, pid: Option<u32>) -> Result<Self> {
        let (hold, _, input) = system::ends(&terminal)?;
        Ok(Self { master: Arc::new(Mutex::new(Some(terminal))), input, hold, pid, reading: None })
    }

    /// Another copy of its terminal, as long as that is open.
    #[cfg(unix)]
    pub fn terminal(&self) -> Option<Terminal> {
        self.master.lock().unwrap_or_else(PoisonError::into_inner).as_ref()?.copy().ok()
    }

    pub fn write(&self, bytes: impl Into<Vec<u8>>) {
        self.input.write(bytes);
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// The process in the foreground, which differs from the shell while a
    /// command runs.
    pub fn foreground_pid(&self) -> Option<u32> {
        self.master.lock().unwrap_or_else(PoisonError::into_inner).as_ref()?.foreground(self.pid)
    }

    /// Has `look` see what is in the foreground, for no longer than the question has time.
    fn look<T: Send + 'static>(&self, question: &Question, look: fn(Option<u32>, u32, &Question) -> Option<T>) -> Result<Option<T>, Late> {
        let Some(foreground) = self.foreground_pid() else { return Ok(None) };
        let (first, asked) = (self.pid, question.clone());
        within(question.left(), move || look(first, foreground, &asked))
    }
}

impl Source for Session {
    fn writer(&self) -> Writer {
        self.input.clone()
    }

    fn pid(&self) -> Option<u32> {
        self.pid
    }

    fn resize(&self, size: Size) -> Result<()> {
        // One whose program has ended keeps its last size.
        self.master.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map_or(Ok(()), |t| t.resize(size))
    }

    fn running(&self) -> Option<String> {
        // It waits for as long as the system takes, so the question has no time of its own.
        running::on(self.pid, self.foreground_pid()?, &Question::within(Duration::ZERO))
    }

    fn running_within(&self, question: &Question) -> Result<Option<String>, Late> {
        self.look(question, running::on)
    }

    fn command_within(&self, question: &Question) -> Result<Option<Running>, Late> {
        self.look(question, running::with_arguments)
    }

    fn directory(&self) -> Option<PathBuf> {
        directory::of(self.foreground_pid()?)
    }

    /// The console of the system does on Windows, whatever runs in it.
    fn redraws(&self) -> bool {
        self.master.lock().unwrap_or_else(PoisonError::into_inner).as_ref().is_some_and(Terminal::redraws)
    }

    #[cfg(windows)]
    fn clears(&self) -> Clears {
        let clears = self.master.lock().unwrap_or_else(PoisonError::into_inner).as_ref().is_some_and(Terminal::clears);
        if clears && self.pid.is_some_and(windows::has_only_cmd) { Clears::Around } else { Clears::Nothing }
    }

    #[cfg(windows)]
    fn clear(&self, screen_too: bool) -> bool {
        let master = self.master.lock().unwrap_or_else(PoisonError::into_inner);
        !screen_too || master.as_ref().is_none_or(|t| t.clear().is_ok())
    }

    /// A program that reads keys and not lines shows what it likes of them itself. One of those is
    /// ssh, behind which another machine may well ask for a password.
    #[cfg(unix)]
    fn hides(&self) -> Option<bool> {
        use rustix::termios::{LocalModes, tcgetattr};
        let master = self.master.lock().unwrap_or_else(PoisonError::into_inner);
        let modes = tcgetattr(master.as_ref()?).ok()?.local_modes;
        modes.contains(LocalModes::ICANON).then(|| !modes.contains(LocalModes::ECHO))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.hold.let_go();
    }
}

/// Gives back who heard it if it was stopped before the end.
fn read_all<S: Sink>(mut reader: impl Read, code: Receiver<u32>, mut sink: S) -> Option<(S, Receiver<u32>)> {
    let mut buffer = vec![0; 64 << 10];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => sink.output(&buffer[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => return Some((sink, code)),
            // Linux reports EIO when the last process on the terminal exits.
            Err(_) => break,
        }
    }
    sink.exited(code.recv().unwrap_or(1));
    None
}

fn write_all(mut writer: impl Write, queued: Receiver<Queued>, counts: &Counts) {
    for Queued { bytes, answer, written } in queued {
        if writer.write_all(&bytes).and_then(|()| writer.flush()).is_err() {
            break;
        }
        counts.waiting.fetch_sub(bytes.len(), Ordering::Relaxed);
        if answer {
            counts.answers.fetch_sub(bytes.len(), Ordering::Relaxed);
        }
        if let Some(written) = written {
            let _ = written.send(());
        }
    }
}

fn command(spec: &Spec, inherited: Option<&Variables>) -> system::Command {
    let mut builder = match spec.command.split_first() {
        Some((program, arguments)) => {
            let mut b = system::Command::new(program);
            b.args(arguments);
            b
        }
        None => system::usual(),
    };
    if let Some(inherited) = inherited {
        builder.env_clear();
        inherited.iter().for_each(|(name, value)| builder.env(name, value));
    }
    if let Some(directory) = spec.directory.as_ref().filter(|d| d.is_dir()) {
        builder.cwd(directory);
    }
    marks::put(&mut builder);
    if let Some((name, value)) = home::language() {
        builder.env(name, value);
    }
    for (name, value) in &spec.environment {
        match value {
            Some(value) => builder.env(name, value),
            None => builder.env_remove(name),
        }
    }
    builder
}

fn describe(spec: &Spec) -> &str {
    spec.command.first().map_or("the default shell", String::as_str)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn answers_that_nobody_reads_are_dropped_but_never_what_was_typed() {
        let (queue, queued) = channel();
        let writer = Writer(To::Queue { queue, counts: Arc::default() });
        (0..100).for_each(|_| writer.answer(vec![b'a'; 100_000]));
        writer.write("typed");
        drop(writer);
        let queued: Vec<_> = queued.iter().collect();
        assert!(queued.iter().filter(|q| q.answer).map(|q| q.bytes.len()).sum::<usize>() < 2 * MOST_ANSWERS);
        assert_eq!(queued.last().map(|q| q.bytes.as_slice()), Some(&b"typed"[..]));
    }

    const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };
    /// A bound on a broken test, not a wait: every receive is woken by an event.
    const LIMIT: Duration = Duration::from_secs(20);

    #[derive(Debug, PartialEq)]
    enum Got {
        Output(Vec<u8>),
        Exited(u32),
    }

    struct Forward(Sender<Got>);

    impl Sink for Forward {
        fn output(&mut self, bytes: &[u8]) {
            let _ = self.0.send(Got::Output(bytes.into()));
        }
        fn exited(&mut self, code: u32) {
            let _ = self.0.send(Got::Exited(code));
        }
    }

    fn shell(script: &str) -> Spec {
        Spec { command: ["/bin/sh", "-c", script].map(String::from).into(), ..Spec::default() }
    }

    fn start(spec: &Spec) -> (Session, Receiver<Got>) {
        let (sender, receiver) = channel();
        (Session::spawn(spec, SIZE, |_| Forward(sender)).unwrap(), receiver)
    }

    #[test]
    fn who_cannot_wait_is_not_held_up_and_the_stuck_do_not_pile_up() {
        // Other tests ask at the same time, and would take places of one count for all.
        static ASKING: AtomicUsize = AtomicUsize::new(0);
        assert_eq!(within_of(&ASKING, LIMIT, || 7), Ok(7));
        let gates: Vec<Sender<()>> = (0..10)
            .map(|_| {
                let (gate, opened) = channel::<()>();
                assert_eq!(within_of(&ASKING, Duration::ZERO, move || opened.recv().is_ok()), Err(Late));
                gate
            })
            .collect();
        // Those past the most were never begun, so nobody holds the other end.
        assert_eq!(gates.iter().filter(|g| g.send(()).is_ok()).count(), 4);
        // Their places are free again once they are done.
        while within_of(&ASKING, LIMIT, || 7) != Ok(7) {}
        let (session, receiver) = start(&shell("echo up; read a; exec cat"));
        until(&receiver, &mut String::new(), "up");
        while session.running_within(&Question::within(LIMIT)) == Err(Late) {}
        session.writer().write("\n");
        while session.running_within(&Question::within(LIMIT)) != Ok(Some("cat".into())) {}
    }

    #[test]
    fn what_runs_is_told_with_its_arguments_each_by_itself() {
        // As plain text, or the grep of a Mac refuses the last one and ends.
        let (session, receiver) = start(&shell(r#"echo up; read a; exec grep -F -e "a b" -e "" -e 'c"d\' -"#));
        until(&receiver, &mut String::new(), "up");
        session.writer().write("\n");
        let ask = || {
            let ended = receiver.try_iter().find(|got| matches!(got, Got::Exited(_)));
            assert!(ended.is_none(), "it ended before it was seen");
            session.command_within(&Question::within(LIMIT))
        };
        // A Mac says the name first, and what it was started with a moment later.
        let running = std::iter::repeat_with(ask).find_map(|r| r.ok().flatten().filter(|r| r.name == "grep" && r.arguments.is_some())).unwrap();
        assert_eq!(running.arguments.unwrap(), ["-F", "-e", "a b", "-e", "", "-e", "c\"d\\", "-"]);
        assert_eq!(session.running_within(&Question::within(LIMIT)), Ok(Some("grep".into())));
        // A shell that waits is nothing at work here either.
        let (session, receiver) = start(&Spec { command: vec!["/bin/sh".into()], ..Spec::default() });
        session.writer().write("echo re''ady\n");
        until(&receiver, &mut String::new(), "ready");
        assert_eq!(session.command_within(&Question::within(LIMIT)), Ok(None));
    }

    /// Waits for what comes by itself. The limit is for a broken test.
    fn soon(what: &str, mut is_so: impl FnMut() -> bool) {
        let begun = std::time::Instant::now();
        while !is_so() {
            assert!(begun.elapsed() < LIMIT, "it never came to this: {what}");
            thread::yield_now();
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_last_of_a_pipe_is_at_work_after_the_first_has_ended() {
        let (session, _receiver) = start(&Spec { command: ["bash", "--norc", "--noprofile", "-i"].map(String::from).into(), ..Spec::default() });
        let is_gone = |pid: u32| rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid as i32).unwrap()).is_err();
        session.writer().write("true | sleep 1000\r");
        // The shell has heard of its end then, and the others go by its number still.
        soon("the first of the pipe is gone", || session.foreground_pid().is_some_and(is_gone));
        soon("the last has begun", || session.running().as_deref() == Some("sleep"));
        assert_eq!(session.command_within(&Question::within(LIMIT)), Ok(Some(Running { name: "sleep".into(), arguments: Some(vec!["1000".into()]) })));
        session.writer().write("\x03");
        soon("the shell is in front", || session.foreground_pid() == session.pid());
        assert_eq!(session.running(), None);
    }

    /// `top` belongs to the system there, which tells nobody else what it was started with.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_program_of_another_user_is_at_work_though_its_arguments_are_refused() {
        let (session, _receiver) = start(&Spec { command: ["bash", "--norc", "--noprofile", "-i"].map(String::from).into(), ..Spec::default() });
        session.writer().write("top\r");
        soon("top is in front", || session.running().as_deref() == Some("top"));
        assert_eq!(session.command_within(&Question::within(LIMIT)), Ok(Some(Running { name: "top".into(), arguments: None })));
        session.writer().write("q");
        soon("the shell is in front", || session.foreground_pid() == session.pid());
        assert_eq!(session.running(), None);
    }

    #[test]
    fn whether_a_line_shows_is_said_only_where_lines_are_read() {
        let (session, receiver) = start(&shell(
            "echo open; read a; stty -echo; echo password; read a; stty -icanon; echo keys; read a; stty icanon echo; echo again; read a",
        ));
        let mut seen = String::new();
        for (said, hidden) in [("open", Some(false)), ("password", Some(true)), ("keys", None), ("again", Some(false))] {
            until(&receiver, &mut seen, said);
            assert_eq!(session.hides(), hidden, "{said}");
            session.writer().write("\n");
        }
        assert_eq!(finish(&receiver).1, 0);
        assert_ne!(session.hides(), Some(true), "it has ended");
    }

    fn until(receiver: &Receiver<Got>, seen: &mut String, wanted: &str) {
        while !seen.contains(wanted) {
            match receiver.recv_timeout(LIMIT).unwrap() {
                Got::Output(bytes) => seen.push_str(&String::from_utf8_lossy(&bytes)),
                Got::Exited(code) => panic!("exited with {code} before {wanted:?}; saw {seen:?}"),
            }
        }
    }

    fn finish(receiver: &Receiver<Got>) -> (String, u32) {
        let mut seen = String::new();
        loop {
            match receiver.recv_timeout(LIMIT).unwrap() {
                Got::Output(bytes) => seen.push_str(&String::from_utf8_lossy(&bytes)),
                Got::Exited(code) => return (seen, code),
            }
        }
    }

    #[test]
    fn output_environment_directory_and_exit_code_arrive() {
        let mut spec = shell("echo $TERM $ADDED ${HOME-unset}; pwd; exit 7");
        spec.environment = [("ADDED".into(), Some("yes".into())), ("HOME".into(), None)].into();
        spec.directory = Some("/usr".into());
        let (_session, receiver) = start(&spec);
        assert_eq!(finish(&receiver), ("xterm-256color yes unset\r\n/usr\r\n".into(), 7));
    }

    #[test]
    fn what_a_program_inherits_from_another_start_names_no_other_terminal_and_is_not_told() {
        let given = [("KITTY_WINDOW_ID", "1"), ("TMUX", "/x,1,0"), ("TERM_PROGRAM", "WezTerm"), ("TERM", "dumb"), ("THEIRS", "hush")];
        let inherited = Inherited(given.map(|(name, value)| (name.into(), value.into())).into());
        let spec = Spec { inherited: Some(Arc::new(inherited)), ..shell("echo ${KITTY_WINDOW_ID-none} ${TMUX-none} $TERM_PROGRAM $TERM $THEIRS ${CARGO_PKG_NAME-none}") };
        let (_session, receiver) = start(&spec);
        assert_eq!(finish(&receiver).0, "none none ori-term xterm-256color hush none\r\n");
        assert_eq!((spec.variable("THEIRS").as_deref(), spec.variable("CARGO_PKG_NAME")), (Some("hush"), None));
        assert!(!format!("{:?}", spec.inherited).contains("hush") && !format!("{:?}", spec.inherited).contains("THEIRS"));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_shell_from_the_dock_has_a_language() {
        // SAFETY: the other tests here do not read these.
        ["LC_ALL", "LC_CTYPE", "LANG"].iter().for_each(|name| unsafe { std::env::remove_var(name) });
        let (_session, receiver) = start(&shell("locale charmap"));
        assert_eq!(finish(&receiver).0, "UTF-8\r\n");
    }

    #[test]
    fn input_and_resizes_reach_the_process() {
        let (session, receiver) = start(&shell("echo ready; read a; echo got $a; stty size"));
        let mut seen = String::new();
        until(&receiver, &mut seen, "ready");
        session.resize(Size { rows: 30, columns: 100, ..SIZE }).unwrap();
        session.write("hi\n");
        until(&receiver, &mut seen, "got hi");
        until(&receiver, &mut seen, "30 100");
    }

    /// Runs a script that holds the third descriptor until it ends, closes its
    /// terminal when it is ready, and gives what it wrote there by then.
    #[cfg(target_os = "linux")]
    fn closed(script: &str, before: impl FnOnce(&Session)) -> String {
        let (mut told, tells) = std::io::pipe().unwrap();
        let (sender, receiver) = channel();
        // The program gets it by its number here, as the only one that may.
        let path = format!("/proc/{}/fd/{}", std::process::id(), std::os::fd::AsRawFd::as_raw_fd(&tells));
        let session = Session::spawn(&shell(&format!("exec 3>{path}; {script}")), SIZE, |_| Forward(sender)).unwrap();
        until(&receiver, &mut String::new(), "ready");
        drop(tells);
        before(&session);
        drop(session);
        let mut said = String::new();
        // It ends when the last process that holds it does.
        told.read_to_string(&mut said).unwrap();
        while receiver.recv_timeout(LIMIT).is_ok() {}
        said
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn closing_a_session_ends_what_runs_in_it() {
        assert_eq!(closed("echo ready; exec cat", |_| ()), "");
        // One in the background, unless the shell made it a job of its own: those it
        // tells itself, or leaves running.
        assert_eq!(closed("tail -f /dev/null & echo ready; exec cat", |_| ()), "");
        // One that has far more to read than fits.
        assert_eq!(closed("stty raw; echo ready; exec tail -f /dev/null", |s| s.write(vec![b'x'; 1 << 20])), "");
    }

    #[test]
    fn who_types_for_another_hears_that_nothing_is_read_and_the_person_does_not() {
        let (session, receiver) = start(&shell("stty raw -echo; echo ready; exec tail -f /dev/null"));
        until(&receiver, &mut String::new(), "ready");
        let writer = session.writer();
        let full = (0..100).find_map(|_| writer.offer(vec![b'x'; 100 << 10]).err()).unwrap();
        assert!(full.waiting >= MOST_OFFERED && full.waiting < MOST_OFFERED + (100 << 10));
        // More than the system may still take meanwhile, which is 64 kB.
        writer.write(vec![b'y'; 100 << 10]);
        let fuller = writer.offer("z").unwrap_err().waiting;
        assert!(fuller > full.waiting && fuller <= full.waiting + (100 << 10), "{fuller} after {}", full.waiting);
        let waits = thread::spawn(move || writer.write_through(vec![b'z'; 10]));
        drop(session);
        assert!(!waits.join().unwrap());
    }

    #[test]
    fn nothing_waits_for_programs_that_are_gone() {
        let (session, receiver) = start(&shell("stty raw -echo; echo ready; exec cat"));
        until(&receiver, &mut String::new(), "ready");
        let writer = session.writer();
        let pid = session.pid().unwrap().to_string();
        assert!(std::process::Command::new("kill").args(["-9", &pid]).status().unwrap().success());
        while receiver.recv_timeout(LIMIT).unwrap() != Got::Exited(137) {}
        // It says so of all that is more than the system still takes, and does not wait for ever.
        while writer.write_through(vec![b'x'; 64 << 10]) {}
        assert_eq!(writer.offer("x"), Ok(()));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn one_that_outlives_its_terminal_finds_it_gone() {
        assert_eq!(closed("trap '' HUP; echo ready; while read line; do :; done; echo gone >&3", |_| ()), "gone\n");
    }

    #[test]
    fn a_missing_program_is_an_error() {
        let spec = Spec { command: vec!["/does/not/exist".into()], ..Spec::default() };
        assert!(Session::spawn(&spec, SIZE, |_| Forward(channel().0)).is_err());
    }
}
