//! Starts a program on a new terminal.
//!
//! Neither end of the terminal is ever open to what another thread starts meanwhile: whoever
//! held one that is not theirs would keep the terminal from ending. The child of a process
//! with several threads may only do what needs no memory until it becomes the program, so all
//! that can be known before is settled before.

#[cfg(target_os = "macos")]
mod fork;
mod limit;

use crate::Size;
use anyhow::{Context, Result, bail};
use rustix::fs::{Access, Mode, OFlags, access};
use rustix::io::Errno;
use rustix::termios::{InputModes, OptionalActions, tcgetattr, tcsetattr, tcsetwinsize};
use std::collections::BTreeMap;
use std::ffi::{CStr, OsStr, OsString};
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
#[cfg(not(target_os = "macos"))]
use std::os::unix::process::CommandExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "macos"))]
use std::process::Child;
#[cfg(target_os = "macos")]
use fork::Child;
pub use limit::{open_more, program};

/// A program with what it is told. Without words it is the person's shell, as at a login.
pub struct Command {
    words: Vec<OsString>,
    variables: BTreeMap<OsString, OsString>,
    directory: Option<PathBuf>,
}

impl Command {
    pub fn new(program: impl AsRef<OsStr>) -> Self {
        Self { words: vec![program.as_ref().into()], ..Self::shell() }
    }

    pub fn shell() -> Self {
        Self { words: Vec::new(), variables: std::env::vars_os().collect(), directory: None }
    }

    pub fn args(&mut self, words: impl IntoIterator<Item = impl AsRef<OsStr>>) {
        self.words.extend(words.into_iter().map(|w| w.as_ref().into()));
    }

    pub fn env_clear(&mut self) {
        self.variables.clear();
    }

    pub fn env(&mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) {
        self.variables.insert(name.as_ref().into(), value.as_ref().into());
    }

    pub fn env_remove(&mut self, name: impl AsRef<OsStr>) {
        self.variables.remove(name.as_ref());
    }

    pub fn get_env(&self, name: impl AsRef<OsStr>) -> Option<&OsStr> {
        self.variables.get(name.as_ref()).map(OsString::as_os_str)
    }

    pub fn cwd(&mut self, directory: impl AsRef<OsStr>) {
        self.directory = Some(PathBuf::from(directory.as_ref()));
    }

    /// The one that the variables name, or else the system, as long as it can be run.
    pub fn get_shell(&self) -> OsString {
        let runs = |shell: &OsString| shell.as_bytes().starts_with(b"/") && unfit(Path::new(shell)).is_none();
        let named = self.get_env("SHELL").map(OsString::from);
        named.filter(runs).or_else(|| account(|a| a.pw_shell).filter(runs)).unwrap_or_else(|| "/bin/sh".into())
    }

    /// Where it begins: a folder that is gone must not keep a shell from coming up.
    fn place(&self) -> PathBuf {
        let home = || self.get_env("HOME").map(OsString::from).or_else(|| account(|a| a.pw_dir)).map(PathBuf::from);
        self.directory.clone().filter(|d| d.is_dir()).or_else(|| home().filter(|d| d.is_dir())).unwrap_or_else(|| "/".into())
    }

    pub fn start(&self, size: Size) -> Result<(First, OwnedFd)> {
        let (place, shell) = (self.place(), self.get_shell());
        let (file, name, words) = match self.words.split_first() {
            Some((name, words)) => (found(name, self.get_env("PATH"), &place)?, name.clone(), words),
            None => {
                // The dash is how a shell knows that this is a login.
                let name = Path::new(&shell).file_name().unwrap_or(&shell);
                (PathBuf::from(&shell), [OsStr::new("-"), name].into_iter().collect(), &[][..])
            }
        };
        let (ours, theirs) = open(size).context("open a pseudo-terminal")?;
        let mut variables = self.variables.clone();
        variables.entry("SHELL".into()).or_insert(shell);
        let words = std::iter::once(name).chain(words.iter().cloned()).collect();
        let first = First::new(&file, words, variables, place, theirs).map_err(|error| refused(&file, error))?;
        Ok((first, ours))
    }
}

/// The first program on a terminal, which goes on when this is dropped.
pub struct First {
    child: Child,
    /// A Mac forgets what a short program printed if nobody has their end any more when we
    /// come to read it.
    #[cfg(target_os = "macos")]
    held: Option<OwnedFd>,
}

type Variables = BTreeMap<OsString, OsString>;

impl First {
    #[cfg(not(target_os = "macos"))]
    fn new(file: &Path, words: Vec<OsString>, variables: Variables, place: PathBuf, theirs: OwnedFd) -> io::Result<Self> {
        let mut program = std::process::Command::new(file);
        program.arg0(&words[0]).args(&words[1..]).current_dir(place).env_clear().envs(variables);
        program.stdin(theirs.try_clone()?).stdout(theirs.try_clone()?).stderr(theirs);
        let most = limit::most();
        // SAFETY: it only makes system calls, and none of them needs memory or a lock.
        unsafe { program.pre_exec(move || limit::as_we_were().and_then(|()| begin(most))) };
        Ok(Self { child: program.spawn()? })
    }

    #[cfg(target_os = "macos")]
    fn new(file: &Path, words: Vec<OsString>, variables: Variables, place: PathBuf, theirs: OwnedFd) -> io::Result<Self> {
        let plan = fork::Plan { file: file.into(), words, variables: variables.into_iter().collect(), place };
        Ok(Self { child: fork::start(plan, &theirs, begin)?, held: Some(theirs) })
    }

    pub fn pid(&self) -> Option<u32> {
        Some(self.child.id())
    }

    /// Waits for its end. One that a signal ended counts as shells tell of it.
    pub fn wait(&mut self) -> u32 {
        let status = self.child.wait();
        #[cfg(target_os = "macos")]
        drop(self.held.take());
        status.map_or(1, |status| status.code().or_else(|| Some(128 + status.signal()?)).map_or(1, |code| code as u32))
    }
}

/// Our end of a new terminal and that of its programs.
fn open(size: Size) -> Result<(OwnedFd, OwnedFd)> {
    let ours = rustix::fs::open("/dev/ptmx", HOW, Mode::empty())?;
    rustix::pty::grantpt(&ours)?;
    rustix::pty::unlockpt(&ours)?;
    let theirs = other_end(&ours)?;
    let mut modes = tcgetattr(&theirs)?;
    // Without it, taking back an ü where lines are read takes back half of it.
    modes.input_modes |= InputModes::IUTF8;
    tcsetattr(&theirs, OptionalActions::Now, &modes)?;
    tcsetwinsize(&theirs, super::told(size))?;
    Ok((ours, theirs))
}

const HOW: OFlags = OFlags::RDWR.union(OFlags::NOCTTY).union(OFlags::CLOEXEC);

/// The system is asked for it and not the folder of all terminals, which in a container may be
/// that of another system.
#[cfg(target_os = "linux")]
fn other_end(ours: &OwnedFd) -> Result<OwnedFd, Errno> {
    use rustix::pty::{OpenptFlags, ioctl_tiocgptpeer};
    ioctl_tiocgptpeer(ours, OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC).or_else(|_| by_name(ours))
}

#[cfg(not(target_os = "linux"))]
use by_name as other_end;

fn by_name(ours: &OwnedFd) -> Result<OwnedFd, Errno> {
    rustix::fs::open(rustix::pty::ptsname(ours, Vec::new())?, HOW, Mode::empty())
}

/// What the child does before it becomes the program. No file open here has a number as high
/// as `most`.
fn begin(most: i32) -> io::Result<()> {
    use libc::{SIG_DFL, SIGALRM, SIGCHLD, SIGHUP, SIGINT, SIGQUIT, SIGTERM, SIGTSTP, SIGTTIN, SIGTTOU};
    // What we were started with to be ignored would stay so.
    for signal in [SIGALRM, SIGCHLD, SIGHUP, SIGINT, SIGQUIT, SIGTERM, SIGTSTP, SIGTTIN, SIGTTOU] {
        // SAFETY: no handler of ours is set.
        unsafe { libc::signal(signal, SIG_DFL) };
    }
    rustix::process::setsid()?;
    // SAFETY: the terminal was just put there.
    rustix::process::ioctl_tiocsctty(unsafe { BorrowedFd::borrow_raw(0) })?;
    keep_ours(most);
    Ok(())
}

/// Leaves the program its terminal and nothing else, whatever libraries of the desktop have
/// open here. The files are closed as it begins, since one of them still tells of a failure.
fn keep_ours(most: i32) {
    #[cfg(target_os = "linux")]
    // SAFETY: it takes three numbers. Older systems do not know it and say so.
    if unsafe { libc::syscall(libc::SYS_close_range, FIRST, u32::MAX, libc::CLOSE_RANGE_CLOEXEC) } == 0 {
        return;
    }
    keep_each_ours(most);
}

const FIRST: i32 = 3;

fn keep_each_ours(most: i32) {
    for file in FIRST..most {
        // SAFETY: it fails for what is not open.
        unsafe { libc::fcntl(file, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
}

/// Why this cannot be run, if it cannot.
fn unfit(file: &Path) -> Option<&'static str> {
    if file.is_dir() {
        Some("a folder, not a program")
    } else if access(file, Access::EXISTS) == Err(Errno::NOENT) {
        Some(ABSENT)
    } else {
        access(file, Access::EXEC_OK).is_err().then_some("no permission to run this file")
    }
}

const ABSENT: &str = "file not found";

fn found(name: &OsStr, path: Option<&OsStr>, place: &Path) -> Result<PathBuf> {
    if name.as_bytes().contains(&b'/') {
        let file = place.join(name);
        return unfit(&file).map_or(Ok(file), |why| bail!(why));
    }
    let Some(path) = path else { bail!("cannot find it by name because PATH is not set; use the full path instead") };
    let mut refused = None;
    for folder in std::env::split_paths(path) {
        let file = place.join(folder).join(name);
        match unfit(&file) {
            None => return Ok(file),
            Some(ABSENT) => {}
            Some(why) => refused = refused.or(Some(format!("{}: {why}", file.display()))),
        }
    }
    bail!(refused.unwrap_or_else(|| "not found in any folder listed in PATH".into()))
}

/// In plain words where the system's own mislead.
fn refused(file: &Path, error: io::Error) -> anyhow::Error {
    let why = match Errno::from_io_error(&error) {
        Some(Errno::NOENT) if file.exists() => "missing the interpreter named on a script's first line, or the system loader for a compiled program",
        Some(Errno::TOOBIG) => "command and environment variables too long for the system",
        Some(Errno::AGAIN) => "system process limit reached for your account",
        _ => return error.into(),
    };
    anyhow::Error::new(error).context(why)
}

/// What the system knows of the person.
fn account(of: impl Fn(&libc::passwd) -> *mut libc::c_char) -> Option<OsString> {
    let mut buffer = vec![0; 16 << 10];
    let (mut entry, mut found) = (std::mem::MaybeUninit::uninit(), std::ptr::null_mut());
    // SAFETY: it writes within the buffer and sets `found` to the entry if there is one, whose
    // names end within the buffer.
    unsafe {
        let failed = libc::getpwuid_r(libc::getuid(), entry.as_mut_ptr(), buffer.as_mut_ptr(), buffer.len(), &mut found);
        let name = of(found.as_ref().filter(|_| failed == 0)?);
        (!name.is_null()).then(|| OsString::from_vec(CStr::from_ptr(name).to_bytes().into())).filter(|n| !n.is_empty())
    }
}
