//! Who owns the programs in the panes: the daemon, so that they outlive a crash of the app, or
//! the app itself where there is none.
//!
//! The daemon is this program too, begun anew with a word of its own that is looked for before
//! anything else: it loads no settings, fonts or drivers.

use crate::system;
use anyhow::Result;
use ori_daemon::{Daemon, Older, Silent};
use ori_pty::{Hear, HearOn, Host, Own, Size, Source, Spec};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

/// What the app is started with to be the daemon, before the path of its socket.
pub const WORD: &str = "keep-shells";

/// How another program can start this one again for as long as it runs. On Linux an update takes
/// the file away or puts another in its place, and this leads to the one that runs all the same.
/// Elsewhere there is only the path: a Mac changes the whole bundle and Windows has the running
/// file renamed, so that it leads to the new program after an update. That one says so itself if
/// it keeps programs in another way.
pub fn ourselves() -> std::io::Result<PathBuf> {
    if cfg!(target_os = "linux") { Ok(format!("/proc/{}/exe", std::process::id()).into()) } else { std::env::current_exe() }
}

/// This program, begun again under the name it has.
fn again() -> Command {
    let command = ori_pty::program(ourselves().unwrap_or_default());
    #[cfg(target_os = "linux")]
    let command = named(command);
    command
}

/// Lists of processes show the first word, and that would be the way to the file.
#[cfg(target_os = "linux")]
fn named(mut command: Command) -> Command {
    use std::os::unix::ffi::OsStrExt;
    if let Ok(path) = std::env::current_exe() {
        // What the system says of a file that is gone.
        let path = path.as_os_str().as_bytes();
        let name = path.strip_suffix(b" (deleted)").unwrap_or(path);
        std::os::unix::process::CommandExt::arg0(&mut command, std::ffi::OsStr::from_bytes(name));
    }
    command
}

pub fn run(socket: &str) -> Result<()> {
    // Short lists would call it `exe`, by the path it was begun with.
    if cfg!(target_os = "linux")
        && let Some(name) = std::env::args_os().next().as_deref().and_then(|n| Path::new(n).file_name())
    {
        let _ = std::fs::write("/proc/self/comm", name.as_encoded_bytes());
    }
    ori_daemon::run(Path::new(socket))
}

/// Looks for the daemon in a thread, which takes no longer than opening the first window.
/// `problem` is told if there is none in the end, or if it dies.
pub fn begin(settings: &Path, wanted: bool, problem: impl Fn(String) + Send + 'static) -> Box<dyn Host> {
    if !wanted {
        return Box::new(Mine);
    }
    let socket = Daemon::socket(&folder(settings).join(crate::settings::beside(settings, "shells")));
    let start = |socket: &Path| {
        let mut command = again();
        command.arg(WORD).arg(socket);
        command
    };
    Box::new(Owner::new(Seat::new(socket, start, problem)))
}

/// On Windows a socket is a name and no file. What keeps two windows from starting a daemon at
/// once is one, and needs a folder.
fn folder(settings: &Path) -> PathBuf {
    if cfg!(unix) {
        return crate::control::home();
    }
    let own = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute());
    own.map_or_else(|| settings.with_file_name("state"), |o| o.join("ori-term"))
}

/// What the person is told if the daemon of this version lives and does not answer.
const HANGS: &str = "The background session service is not responding. Nothing is lost; your programs still run, but new ones stop when the app closes.";
/// The same for one of an earlier version, which holds only what ran before.
const OLDER_HANGS: &str = "An older background session service is not responding. Programs in it still run but cannot be opened now. New tabs are unaffected.";

/// Where the daemon is, and how to begin it.
struct Seat {
    socket: PathBuf,
    start: fn(&Path) -> Command,
    problem: Mutex<Box<dyn Fn(String) + Send>>,
    /// The person knows that it hangs.
    told: AtomicBool,
}

impl Seat {
    fn new(socket: PathBuf, start: fn(&Path) -> Command, problem: impl Fn(String) + Send + 'static) -> Self {
        Self { socket, start, problem: Mutex::new(Box::new(problem)), told: AtomicBool::new(false) }
    }

    fn find(&self) -> Found {
        match Daemon::connect(&self.socket, || (self.start)(&self.socket)) {
            Ok(daemon) => {
                // Or it would be in the group of the app, and end where that does.
                if let Some(pid) = daemon.began() {
                    system::set_apart(pid, "What keeps programs running", false);
                }
                Found::Daemon(Arc::new(daemon))
            }
            Err(why) if why.is::<Silent>() => {
                self.hangs();
                Found::Hung
            }
            Err(why) => {
                self.say(format!("Background sessions are unavailable: {why:#}. Programs will stop when this window closes."));
                Found::Own
            }
        }
    }

    /// Whether the app was removed while it ran. On Windows the folder is the one where it keeps
    /// all else, which another daemon would bring back.
    fn is_taken_away(&self) -> bool {
        cfg!(windows) && !self.socket.parent().is_some_and(Path::is_dir)
    }

    fn say(&self, what: String) {
        lock(&self.problem)(what);
    }

    /// The daemon of this version lives and does not answer. That is told once, until a program has
    /// begun there again.
    fn hangs(&self) {
        if !self.told.swap(true, Ordering::Relaxed) {
            self.say(HANGS.into());
        }
    }
}

/// Whoever it is.
#[derive(Clone)]
enum Found {
    Daemon(Arc<Daemon>),
    Own,
    /// The app, as the daemon hangs. No other is begun beside that one, whose shells nobody would
    /// find again.
    Hung,
}

impl std::ops::Deref for Found {
    type Target = dyn Host;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Daemon(daemon) => &**daemon,
            Self::Own | Self::Hung => &Own,
        }
    }
}

enum Now {
    Looking(JoinHandle<Found>),
    Found(Found),
}

/// Those of the app itself.
struct Mine;

impl Host for Mine {
    fn start(&self, spec: &Spec, size: Size, hear: Hear) -> Result<Box<dyn Source>> {
        Own.start(spec, size, hear).inspect(|started| set_apart(spec, &**started))
    }
}

/// Has a program that was just started be apart from all others.
fn set_apart(spec: &Spec, started: &dyn Source) {
    if let Some(pid) = started.pid() {
        let program = spec.command.first().map_or_else(ori_pty::shell, Into::into);
        system::set_apart(pid, &Path::new(&program).file_name().unwrap_or_default().to_string_lossy(), true);
    }
}

type Wanted = Box<dyn Fn(u64) + Send>;

struct Owner {
    seat: Arc<Seat>,
    now: Mutex<Now>,
    /// Who hears that another asks for a program, from a later daemon as well.
    wanted: Arc<Mutex<Option<Wanted>>>,
    /// What a version before this one left runs on in a daemon of its own.
    older: Older,
    /// The person knows that one of those hangs.
    told: AtomicBool,
}

impl Owner {
    fn new(seat: Seat) -> Self {
        let seat = Arc::new(seat);
        let (looks, older) = (seat.clone(), Older::new(&seat.socket));
        let looking = std::thread::Builder::new().name("owner".into()).spawn(move || {
            if Daemon::stranger(&looks.socket).is_some() {
                looks.say("Background sessions from another version are still running but cannot be shown here. Open that version anytime to see them.".into());
            }
            looks.find()
        });
        Self { seat, now: Mutex::new(looking.map_or(Now::Found(Found::Own), Now::Looking)), wanted: Arc::default(), older, told: AtomicBool::new(false) }
    }

    /// Tells the person if somebody did not answer. An older one is not worth a word of its own
    /// beside that of this version.
    fn heed(&self, found: &Found) {
        match found {
            Found::Hung => {}
            Found::Daemon(daemon) if daemon.is_silent() => self.seat.hangs(),
            _ if self.older.is_silent() && !self.told.swap(true, Ordering::Relaxed) => {
                self.seat.say(OLDER_HANGS.into());
            }
            _ => {}
        }
    }

    fn found(&self) -> Found {
        let mut now = lock(&self.now);
        let found = match std::mem::replace(&mut *now, Now::Found(Found::Own)) {
            Now::Looking(looking) => looking.join().unwrap_or(Found::Own),
            Now::Found(found) => found,
        };
        *now = Now::Found(found.clone());
        found
    }

    /// Another one in place of a daemon that has died, unless there is one already.
    fn after(&self, dead: &Arc<Daemon>) -> Found {
        let mut now = lock(&self.now);
        if let Now::Found(found) = &*now
            && !matches!(found, Found::Daemon(d) if Arc::ptr_eq(d, dead))
        {
            return found.clone();
        }
        let found = if self.seat.is_taken_away() { Found::Own } else { self.seat.find() };
        if let Found::Daemon(daemon) = &found {
            self.seat.say("Background sessions stopped unexpectedly. Programs in open panes still run, but they will stop when their window closes.".into());
            if lock(&self.wanted).is_some() {
                daemon.yields(self.asked());
            }
        }
        *now = Now::Found(found.clone());
        found
    }

    /// A daemon that has died keeps nobody from working: the next program begins another. If it
    /// hangs, the program belongs to the app.
    fn begin(&self, spec: &Spec, size: Size, hear: Hear) -> Result<Box<dyn Source>> {
        let Found::Daemon(daemon) = self.found() else { return Own.start(spec, size, hear) };
        // Whoever hears it is made only once it runs.
        let hear = Rc::new(Cell::new(Some(hear)));
        let first = hear.clone();
        let hears = move |writer| {
            let hear = first.take().expect("a program begins once");
            hear(writer)
        };
        // What it was told it does once it wakes. A shell more is ended then and has done nothing, but
        // a command would have run twice. So whether it answers is found out before it is told one.
        let runs = !spec.command.is_empty();
        let hung = runs && daemon.list().is_err() && daemon.is_silent();
        if !hung {
            let started = daemon.start(spec, size, Box::new(hears));
            if started.is_ok() {
                self.seat.told.store(false, Ordering::Relaxed);
                return started;
            }
            let hangs = daemon.is_silent();
            if hangs {
                self.seat.hangs();
            }
            if hangs && runs || !hangs && !daemon.is_gone() {
                return started;
            }
            let Some(hear) = hear.take() else { return started };
            return if hangs { Own.start(spec, size, hear) } else { self.after(&daemon).start(spec, size, hear) };
        }
        self.seat.hangs();
        Own.start(spec, size, hear.take().expect("nobody took it"))
    }

    fn asked(&self) -> Wanted {
        let wanted = self.wanted.clone();
        Box::new(move |number| {
            if let Some(hear) = &*lock(&wanted) {
                hear(number);
            }
        })
    }
}

fn lock<T: ?Sized>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Host for Owner {
    fn start(&self, spec: &Spec, size: Size, hear: Hear) -> Result<Box<dyn Source>> {
        self.begin(spec, size, hear).inspect(|started| set_apart(spec, &**started))
    }

    fn left(&self) -> Vec<u64> {
        // They are asked while the other is still looked for.
        let older = self.older.lists().into_iter().flat_map(|l| l.0).filter(|s| !s.held).map(|s| s.shell.0);
        let found = self.found();
        let left = found.left().into_iter().chain(older).collect();
        self.heed(&found);
        left
    }

    fn is_silent(&self) -> bool {
        let own = match self.found() {
            Found::Daemon(daemon) => daemon.is_silent(),
            Found::Hung => true,
            Found::Own => false,
        };
        own || self.older.is_silent()
    }

    fn take(&self, number: u64, hear: HearOn) -> Result<Box<dyn Source>> {
        if let Some(daemon) = self.older.with(number) {
            if lock(&self.wanted).is_some() {
                daemon.yields(self.asked());
            }
            return daemon.take(number, hear);
        }
        self.found().take(number, hear)
    }

    fn join(&self, number: u64, size: Size, watches: bool, hear: HearOn) -> Result<Box<dyn Source>> {
        if let Some(daemon) = self.older.with(number) {
            return daemon.join(number, size, watches, hear);
        }
        self.found().join(number, size, watches, hear)
    }

    fn yields(&self, wanted: Box<dyn Fn(u64) + Send>) {
        *lock(&self.wanted) = Some(wanted);
        self.found().yields(self.asked());
    }

    fn keep(&self, windows: &str) {
        self.found().keep(windows);
        self.older.keep(windows);
    }

    fn set_down(&self, windows: &str, programs: &[u64]) {
        // Each takes no notice of those it does not have.
        self.found().set_down(windows, programs);
        self.older.set_down(windows, programs);
    }

    fn let_go(&self) {
        // Its own daemon stays, as the next program begins there.
        self.older.let_go();
    }

    fn kept(&self) -> Vec<String> {
        let mut all = self.found().kept();
        // A window with shells of both told both the same.
        for kept in self.older.lists().into_iter().flat_map(|l| l.1) {
            if !all.contains(&kept) {
                all.push(kept);
            }
        }
        all
    }
}

#[cfg(test)]
mod tests {
    /// The tests of the daemon give it a folder of their own, so they cannot tell.
    #[test]
    fn the_daemon_is_looked_for_in_a_folder_that_there_can_be() {
        let folder = super::folder(&crate::settings::usual_path());
        assert!(folder.is_absolute() && !folder.starts_with(r"\\.\pipe"), "{}", folder.display());
    }

    #[cfg(unix)]
    mod dying {
        use super::super::*;
        use ori_pty::Sink;
        use std::sync::mpsc::{Receiver, Sender, channel};
        use std::time::Duration;

        const SOCKET: &str = "ORI_TERM_TEST_DAEMON";
        #[cfg(target_os = "linux")]
        const GOES: &str = "ORI_TERM_TEST_FILE";
        const LIMIT: Duration = Duration::from_secs(60);

        /// No test by itself: those below start this program again to be the daemon.
        #[test]
        fn another_process() {
            if let Some(socket) = std::env::var_os(SOCKET) {
                // What runs one test at a time has begun a line with its name, and the word needs its own.
                println!();
                ori_daemon::run(Path::new(&socket)).unwrap();
            }
        }

        fn begun(socket: &Path) -> Command {
            let mut command = again();
            command.args(["--exact", "owner::tests::dying::another_process", "--nocapture"]).env(SOCKET, socket);
            command
        }

        /// The name is short: the system takes no socket whose path has more than about 100 bytes,
        /// and the sources may lie deep.
        fn place(name: &str) -> PathBuf {
            let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test");
            std::fs::create_dir_all(&all).unwrap();
            all.canonicalize().unwrap().join(format!("{name}-{}", std::process::id()))
        }

        struct Forward(Sender<Vec<u8>>);

        impl Sink for Forward {
            fn output(&mut self, bytes: &[u8]) {
                let _ = self.0.send(bytes.into());
            }
            fn exited(&mut self, _: u32) {}
        }

        fn started(owner: &Owner, script: &str) -> (Box<dyn Source>, Receiver<Vec<u8>>) {
            let spec = Spec { command: ["/bin/sh", "-c", script].map(String::from).into(), ..Spec::default() };
            let (sender, heard) = channel();
            let size = Size { rows: 24, columns: 80, width: 640, height: 384 };
            (owner.start(&spec, size, Box::new(|_| Box::new(Forward(sender)))).unwrap(), heard)
        }

        fn line(heard: &Receiver<Vec<u8>>) -> String {
            let mut seen = String::new();
            while !seen.contains('\n') {
                seen.push_str(&String::from_utf8_lossy(&heard.recv_timeout(LIMIT).unwrap()));
            }
            seen.trim().into()
        }

        /// No test by itself: the one below runs it from a file of its own.
        #[cfg(target_os = "linux")]
        #[test]
        fn one_whose_file_goes() {
            let Some(how) = std::env::var_os(GOES) else { return };
            let (own, folder) = (std::env::current_exe().unwrap(), place("g"));
            if how == "replaced" {
                let new = own.with_extension("new");
                std::fs::write(&new, "another program").unwrap();
                std::fs::rename(new, &own).unwrap();
            } else {
                std::fs::remove_file(&own).unwrap();
            }
            let owner = Owner::new(Seat::new(Daemon::socket(&folder), begun, |what| panic!("{what}")));
            let (kept, heard) = started(&owner, "tr '\\0' '\\n' < /proc/$PPID/cmdline | head -n 1; exec cat");
            assert_eq!(line(&heard), own.to_str().unwrap());
            assert!(kept.number().is_some(), "the daemon does not keep it");
            drop(kept);
            let _ = std::fs::remove_dir_all(&folder);
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn the_daemon_begins_though_an_update_took_the_file_of_the_app() {
            let folder = place("update");
            std::fs::create_dir_all(&folder).unwrap();
            for how in ["replaced", "deleted"] {
                let (own, copy) = (std::env::current_exe().unwrap(), folder.join(how));
                // Where no link can be made, another program copies it. A program that another test
                // starts meanwhile would inherit our open file, and what is open for writing cannot run.
                assert!(std::fs::hard_link(&own, &copy).is_ok() || Command::new("cp").args([&own, &copy]).status().unwrap().success());
                let done = Command::new(&copy).args(["--exact", "owner::tests::dying::one_whose_file_goes", "--nocapture"]).env(GOES, how).output().unwrap();
                assert!(done.status.success(), "{how}: {}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
            }
            let _ = std::fs::remove_dir_all(&folder);
        }

        /// A daemon that the system has stopped, until this goes.
        struct Stopped(String);

        impl Stopped {
            fn new(daemon: String) -> Self {
                assert!(Command::new("kill").args(["-STOP", &daemon]).status().unwrap().success());
                Self(daemon)
            }
        }

        impl Drop for Stopped {
            fn drop(&mut self) {
                let how = if std::thread::panicking() { "-KILL" } else { "-CONT" };
                let _ = Command::new("kill").args([how, &self.0]).status();
            }
        }

        #[test]
        fn programs_begin_in_the_app_while_the_daemon_hangs_and_that_is_told_once() {
            const ASKS: &str = "echo $PPID; read a; echo still $a; exec cat";
            let folder = place("h");
            let new = || {
                let (tell, told) = channel();
                (Owner::new(Seat::new(Daemon::socket(&folder), begun, move |what| tell.send(what).unwrap())), told)
            };
            let (owner, told) = new();
            let (before, heard) = started(&owner, ASKS);
            let daemon = line(&heard);
            assert!(!owner.is_silent());
            let own = std::process::id().to_string();
            let stopped = Stopped::new(daemon.clone());
            // One that ran before, and one that starts now.
            let (next, told_next) = new();
            assert!(next.left().is_empty() && next.is_silent(), "nobody can say what was left");
            for (owner, told) in [(&owner, &told), (&next, &told_next)] {
                for _ in 0..2 {
                    let (_kept, heard) = started(owner, ASKS);
                    assert_eq!(line(&heard), own);
                }
                assert_eq!(told.recv_timeout(LIMIT).unwrap(), HANGS);
                assert!(told.try_recv().is_err(), "it is told twice");
            }
            assert!(before.number().is_some(), "it would end with its window");
            before.writer().write(b"here\n".to_vec());
            while !line(&heard).contains("still here") {}
            drop(stopped);
            while owner.is_silent() {
                std::thread::yield_now();
            }
            let (after, heard) = started(&owner, ASKS);
            assert_eq!(line(&heard), daemon, "it is awake and keeps no new one");
            assert!(owner.left().is_empty());
            assert!(told.try_recv().is_err());
            drop((before, after));
            let _ = std::fs::remove_dir_all(&folder);
        }

        #[test]
        fn a_program_begins_after_the_daemon_has_died_and_what_ran_goes_on() {
            let folder = place("o");
            let (tell, told) = channel();
            let owner = Owner::new(Seat::new(Daemon::socket(&folder), begun, move |what| tell.send(what).unwrap()));
            let (before, heard) = started(&owner, "echo $PPID; read a; echo still $a; exec cat");
            let daemon = line(&heard);
            assert!(before.number().is_some(), "the daemon does not keep it: {:?}", told.try_recv());
            assert!(Command::new("kill").args(["-9", &daemon]).status().unwrap().success());
            // It may still begin a program for a moment after that. The bound is one on a broken test.
            let until = std::time::Instant::now() + LIMIT;
            while Command::new("kill").args(["-0", &daemon]).stderr(std::process::Stdio::null()).status().unwrap().success() {
                assert!(std::time::Instant::now() < until, "it does not end");
                std::thread::yield_now();
            }
            let (after, hears) = started(&owner, "echo $PPID; exec cat");
            assert_ne!(line(&hears), daemon);
            assert!(told.recv_timeout(LIMIT).unwrap().contains("stopped unexpectedly"));
            // The new one keeps the second program, and nobody the first, which runs all the same.
            assert_eq!((before.number(), after.number().is_some()), (None, true));
            before.writer().write(b"here\n".to_vec());
            while !line(&heard).contains("still here") {}
            let (_third, hears) = started(&owner, "echo third; exec cat");
            assert_eq!(line(&hears), "third");
            assert!(told.try_recv().is_err(), "it is told twice");
            drop((before, after));
            let _ = std::fs::remove_dir_all(&folder);
        }
    }
}
