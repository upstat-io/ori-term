//! Starts a program on a Mac with nothing open meanwhile that another one could be handed.
//!
//! The usual way learns from a pipe whether a program began, and a Mac cannot make one that
//! is closed to others from its first moment. A program that another thread starts just then
//! holds its end, and whoever waits on it waits for as long as that one runs. Here the
//! system tells of the program itself, and the error lies in memory that both share.

use std::ffi::{CStr, CString, OsString, c_char, c_int};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};

/// How many files a program may have open that we start, if we raised that for ourselves.
static BEFORE: AtomicU64 = AtomicU64::new(0);

/// The most that the system's own headers name, as `OPEN_MAX`. It may call the limit endless,
/// but does not give a program endless files.
const MOST: u64 = 10240;

fn limit() -> Option<libc::rlimit> {
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: it writes the two numbers.
    (unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == 0).then_some(limit)
}

/// Lets this process have as many files open as the system allows. What is started from the
/// desktop may have 256, which some 120 terminals use up in the daemon, at two each.
pub fn open_more() {
    let Some(limit) = limit() else { return };
    let more = limit.rlim_max.min(MOST);
    // SAFETY: it reads the two numbers.
    if limit.rlim_cur < more && unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &libc::rlimit { rlim_cur: more, ..limit }) } == 0 {
        BEFORE.store(limit.rlim_cur, Ordering::Relaxed);
    }
}

/// Runs in a child: some programs go through every file they may have open, and take long
/// over many.
fn as_we_were() -> io::Result<()> {
    let before = BEFORE.load(Ordering::Relaxed);
    if before != 0 && let Some(limit) = limit() {
        // SAFETY: it reads the two numbers.
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &libc::rlimit { rlim_cur: before, ..limit }) };
    }
    Ok(())
}

/// Starts another of our own with the limit that we were started with, which it raises itself.
/// It could not tell else what the programs that it starts should have.
pub fn as_before(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: it makes two system calls, and needs neither memory nor a lock.
    unsafe { command.pre_exec(as_we_were) };
}

/// What the child has to know, all of it settled before there is one.
pub struct Plan {
    pub file: PathBuf,
    pub words: Vec<OsString>,
    pub variables: Vec<(OsString, OsString)>,
    pub place: PathBuf,
}

/// The numbers of files that may be open here, with room for those that come meanwhile. The
/// lowest free one is always taken, so they hardly get higher.
fn most() -> c_int {
    let open = std::fs::read_dir("/dev/fd").into_iter().flatten().flatten();
    let highest = open.filter_map(|f| f.file_name().to_str()?.parse::<c_int>().ok()).max();
    highest.unwrap_or(1024) + 64
}

fn text(given: OsString) -> io::Result<CString> {
    CString::new(given.into_vec()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

/// Pointers to them with a null at the end, as the system takes them.
fn list(all: &[CString]) -> Vec<*const c_char> {
    all.iter().map(|s| s.as_ptr()).chain([std::ptr::null()]).collect()
}

/// A number that a child can write and its parent read.
struct Shared(*mut AtomicI32);

impl Shared {
    fn new() -> io::Result<Self> {
        // SAFETY: it is a new piece of memory, zeroed and large enough.
        let at = unsafe { libc::mmap(std::ptr::null_mut(), size_of::<AtomicI32>(), libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED | libc::MAP_ANON, -1, 0) };
        if at == libc::MAP_FAILED { Err(io::Error::last_os_error()) } else { Ok(Self(at.cast())) }
    }

    fn number(&self) -> &AtomicI32 {
        // SAFETY: it is mapped for as long as this lives.
        unsafe { &*self.0 }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: it was mapped with this size, and nobody has it any more.
        unsafe { libc::munmap(self.0.cast(), size_of::<AtomicI32>()) };
    }
}

/// A child of ours that nobody has waited for yet.
pub struct Child(c_int);

impl Child {
    /// Its end, or that it stopped if that is asked for.
    fn wait_for(&self, options: c_int) -> io::Result<ExitStatus> {
        let mut status = 0;
        loop {
            // SAFETY: it writes one number.
            if unsafe { libc::waitpid(self.0, &mut status, options) } == self.0 {
                return Ok(ExitStatus::from_raw(status));
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    pub fn id(&self) -> u32 {
        self.0 as u32
    }

    pub fn wait(&self) -> io::Result<ExitStatus> {
        self.wait_for(0)
    }
}

/// Starts it with the terminal as what it reads and writes. `begin` runs in the child and may
/// use no memory. It is given how far the numbers of open files go.
pub fn start(plan: Plan, theirs: &OwnedFd, begin: fn(c_int) -> io::Result<()>) -> io::Result<Child> {
    let (file, place) = (text(plan.file.into())?, text(plan.place.into())?);
    let words = plan.words.into_iter().map(text).collect::<io::Result<Vec<_>>>()?;
    let variables = plan.variables.into_iter().map(|(mut name, value)| {
        name.push("=");
        name.push(value);
        text(name)
    });
    let variables = variables.collect::<io::Result<Vec<_>>>()?;
    let (argv, envp) = (list(&words), list(&variables));
    let (error, most, terminal) = (Shared::new()?, most(), theirs.as_raw_fd());
    // SAFETY: the child makes system calls only, with what was made before it.
    let child = match unsafe { libc::fork() } {
        -1 => return Err(io::Error::last_os_error()),
        0 => {
            let failed = become_program(&file, &place, &argv, &envp, terminal, || begin(most));
            error.number().store(failed.raw_os_error().unwrap_or(libc::EIO), Ordering::Release);
            // SAFETY: it ends the child, and nothing of ours runs in it any more.
            unsafe { libc::_exit(127) }
        }
        pid => Child(pid),
    };
    match began(&child) {
        Ok(true) => Ok(child),
        // It wrote the error before it ended.
        Ok(false) => match error.number().load(Ordering::Acquire) {
            0 => Err(io::Error::other("something ended it before it began")),
            code => Err(io::Error::from_raw_os_error(code)),
        },
        Err(error) => {
            // SAFETY: it was not waited for, so the number is still its own.
            unsafe { libc::kill(child.0, libc::SIGKILL) };
            let _ = child.wait();
            Err(error)
        }
    }
}

/// Whether the child became the program. If not, it is gone and was waited for.
fn began(child: &Child) -> io::Result<bool> {
    // It stops by itself first, so that it cannot begin before we listen. Whoever else had it
    // go on before we saw that would keep us here until the program ends, but nobody does.
    if child.wait_for(libc::WUNTRACED)?.stopped_signal().is_none() {
        return Ok(false);
    }
    // No child is ever handed one of these.
    // SAFETY: it is new and nobody else's.
    let events = match unsafe { libc::kqueue() } {
        -1 => return Err(io::Error::last_os_error()),
        // SAFETY: as above.
        new => unsafe { OwnedFd::from_raw_fd(new) },
    };
    let wanted = libc::kevent { ident: child.0 as usize, filter: libc::EVFILT_PROC, flags: libc::EV_ADD | libc::EV_CLEAR, fflags: libc::NOTE_EXEC | libc::NOTE_EXIT, data: 0, udata: std::ptr::null_mut() };
    // SAFETY: it reads one and writes none.
    if unsafe { libc::kevent(events.as_raw_fd(), &wanted, 1, std::ptr::null_mut(), 0, std::ptr::null()) } == -1 {
        let error = io::Error::last_os_error();
        // It was ended while it was stopped.
        return if error.raw_os_error() == Some(libc::ESRCH) { child.wait().map(|_| false) } else { Err(error) };
    }
    // SAFETY: it was not waited for, so the number is still its own.
    unsafe { libc::kill(child.0, libc::SIGCONT) };
    loop {
        let mut news = wanted;
        // SAFETY: it writes at most one.
        match unsafe { libc::kevent(events.as_raw_fd(), std::ptr::null(), 0, &mut news, 1, std::ptr::null()) } {
            -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
            -1 => return Err(io::Error::last_os_error()),
            // Both may come at once, if the program was a short one.
            _ if news.fflags & libc::NOTE_EXEC != 0 => return Ok(true),
            _ => return child.wait().map(|_| false),
        }
    }
}

/// Runs in the child. It comes back only if it failed.
fn become_program(file: &CStr, place: &CStr, argv: &[*const c_char], envp: &[*const c_char], terminal: c_int, begin: impl FnOnce() -> io::Result<()>) -> io::Error {
    // SAFETY: these are system calls with numbers, and with names that live here.
    unsafe {
        libc::kill(libc::getpid(), libc::SIGSTOP);
        for file in 0..3 {
            if libc::dup2(terminal, file) == -1 {
                return io::Error::last_os_error();
            }
        }
        if libc::chdir(place.as_ptr()) == -1 {
            return io::Error::last_os_error();
        }
        // The runtime ignores the first for us, and no program expects that. A thread may
        // hold back others.
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        let mut none = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
        if let Err(error) = as_we_were().and_then(|()| begin()) {
            return error;
        }
        libc::execve(file.as_ptr(), argv.as_ptr(), envp.as_ptr());
    }
    io::Error::last_os_error()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In a process of its own, as the limit is that of all tests here.
    #[test]
    fn programs_get_the_limit_that_we_were_started_with() {
        if std::env::var_os("RAISES").is_none() {
            let mut own = std::process::Command::new("/bin/sh");
            own.args(["-c", "ulimit -Sn 300; exec \"$0\" --exact \"$1\" --nocapture"]).arg(std::env::current_exe().unwrap());
            own.arg(std::thread::current().name().unwrap()).env("RAISES", "1");
            let said = own.output().unwrap();
            return assert!(said.status.success(), "{}", String::from_utf8_lossy(&said.stderr));
        }
        open_more();
        assert!(limit().unwrap().rlim_cur > 300);
        let said = |mut c: std::process::Command| String::from_utf8(c.args(["-c", "ulimit -Sn"]).output().unwrap().stdout).unwrap();
        let mut own = std::process::Command::new("/bin/sh");
        as_before(&mut own);
        assert_eq!(said(own), "300\n");
        // More files than we could have had, and one more start.
        let held: Vec<_> = (0..400).map(|_| std::fs::File::open("/dev/null").unwrap()).collect();
        let (mut ends, theirs) = std::io::pipe().unwrap();
        let words = ["sh", "-c", "ulimit -Sn; exec ls /dev/fd"].map(OsString::from).into();
        let plan = Plan { file: "/bin/sh".into(), words, variables: vec![("PATH".into(), "/bin:/usr/bin".into())], place: "/".into() };
        let keep = |most: c_int| {
            for file in 3..most {
                // SAFETY: it fails for what is not open.
                unsafe { libc::fcntl(file, libc::F_SETFD, libc::FD_CLOEXEC) };
            }
            Ok(())
        };
        let child = start(plan, &theirs.into(), keep).unwrap();
        let mut all = String::new();
        std::io::Read::read_to_string(&mut ends, &mut all).unwrap();
        assert!(child.wait().unwrap().success());
        let mut lines = all.lines();
        assert_eq!(lines.next(), Some("300"));
        // The three, and what ls opens to look at them.
        assert!(lines.count() <= 5, "{all}");
        drop(held);
    }

    fn stopped() -> Child {
        // SAFETY: the child makes two system calls.
        match unsafe { libc::fork() } {
            // SAFETY: as above, and it ends there.
            0 => unsafe {
                libc::kill(libc::getpid(), libc::SIGSTOP);
                libc::_exit(0)
            },
            pid => Child(pid),
        }
    }

    #[test]
    fn one_that_is_ended_before_it_begins_keeps_nobody_waiting() {
        for _ in 0..200 {
            let child = stopped();
            // SAFETY: it is a child of this test.
            unsafe { libc::kill(child.0, libc::SIGKILL) };
            assert!(!began(&child).unwrap());
        }
        // One that is ended by itself is no program either.
        assert!(!began(&stopped()).unwrap());
    }
}
