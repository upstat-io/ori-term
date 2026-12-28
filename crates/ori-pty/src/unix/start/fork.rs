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
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use super::limit::as_we_were;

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

/// What a child and its parent both read and write.
struct Words {
    /// Why the child did not become the program.
    error: AtomicI32,
    /// Whether the parent listens, so that the child may begin.
    listens: AtomicBool,
}

struct Shared(*mut Words);

impl Shared {
    fn new() -> io::Result<Self> {
        // SAFETY: it is a new piece of memory, zeroed and large enough.
        let at = unsafe { libc::mmap(std::ptr::null_mut(), size_of::<Words>(), libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED | libc::MAP_ANON, -1, 0) };
        if at == libc::MAP_FAILED { Err(io::Error::last_os_error()) } else { Ok(Self(at.cast())) }
    }
}

impl std::ops::Deref for Shared {
    type Target = Words;

    fn deref(&self) -> &Words {
        // SAFETY: it is mapped for as long as this lives, and zeros are valid.
        unsafe { &*self.0 }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: it was mapped with this size, and nobody has it any more.
        unsafe { libc::munmap(self.0.cast(), size_of::<Words>()) };
    }
}

/// Where the system tells of processes and signals. No child is ever handed one of these.
fn queue() -> io::Result<OwnedFd> {
    // SAFETY: it is new and nobody else's.
    match unsafe { libc::kqueue() } {
        -1 => Err(io::Error::last_os_error()),
        // SAFETY: as above.
        new => Ok(unsafe { OwnedFd::from_raw_fd(new) }),
    }
}

/// Listens for this from now on.
fn listen(events: &OwnedFd, ident: c_int, filter: i16, fflags: u32) -> io::Result<()> {
    let wanted = libc::kevent { ident: ident as usize, filter, flags: libc::EV_ADD | libc::EV_CLEAR, fflags, data: 0, udata: std::ptr::null_mut() };
    // SAFETY: it reads one and writes none.
    match unsafe { libc::kevent(events.as_raw_fd(), &wanted, 1, std::ptr::null_mut(), 0, std::ptr::null()) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// Waits for the next of what is listened for.
fn next(events: &OwnedFd) -> io::Result<libc::kevent> {
    loop {
        // SAFETY: plain numbers, for which zeros are valid.
        let mut news: libc::kevent = unsafe { std::mem::zeroed() };
        // SAFETY: it writes at most one.
        if unsafe { libc::kevent(events.as_raw_fd(), std::ptr::null(), 0, &mut news, 1, std::ptr::null()) } != -1 {
            return Ok(news);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Runs in the child, and comes back once the parent listens. It fails if that has ended.
///
/// The child does not stop itself for this: a Mac tells of that before it is so, and one that is
/// told to go on in between stops after that for good.
fn wait_for_parent(parent: c_int, words: &Words) -> io::Result<()> {
    let events = queue()?;
    listen(&events, parent, libc::EVFILT_PROC, libc::NOTE_EXIT)?;
    listen(&events, libc::SIGCONT, libc::EVFILT_SIGNAL, 0)?;
    // It says so first and sends the signal then, so one of the two is always seen.
    while !words.listens.load(Ordering::Acquire) {
        // SAFETY: it only asks for a number, which is another one once the parent has ended.
        if unsafe { libc::getppid() } != parent || next(&events)?.filter == libc::EVFILT_PROC {
            return Err(io::Error::from_raw_os_error(libc::ESRCH));
        }
    }
    Ok(())
}

/// A child of ours that nobody has waited for yet.
pub struct Child(c_int);

impl Child {
    pub fn id(&self) -> u32 {
        self.0 as u32
    }

    pub fn wait(&self) -> io::Result<ExitStatus> {
        let mut status = 0;
        loop {
            // SAFETY: it writes one number.
            if unsafe { libc::waitpid(self.0, &mut status, 0) } == self.0 {
                return Ok(ExitStatus::from_raw(status));
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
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
    let (shared, most, terminal) = (Shared::new()?, most(), theirs.as_raw_fd());
    // SAFETY: it only asks for a number.
    let parent = unsafe { libc::getpid() };
    // SAFETY: the child makes system calls only, with what was made before it.
    let child = match unsafe { libc::fork() } {
        -1 => return Err(io::Error::last_os_error()),
        0 => {
            let failed = match wait_for_parent(parent, &shared) {
                Ok(()) => become_program(&file, &place, &argv, &envp, terminal, || begin(most)),
                Err(error) => error,
            };
            shared.error.store(failed.raw_os_error().unwrap_or(libc::EIO), Ordering::Release);
            // SAFETY: it ends the child, and nothing of ours runs in it any more.
            unsafe { libc::_exit(127) }
        }
        pid => Child(pid),
    };
    match began(&child, &shared) {
        Ok(true) => Ok(child),
        // It wrote the error before it ended.
        Ok(false) => match shared.error.load(Ordering::Acquire) {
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
fn began(child: &Child, words: &Words) -> io::Result<bool> {
    let events = queue()?;
    match listen(&events, child.0, libc::EVFILT_PROC, libc::NOTE_EXEC | libc::NOTE_EXIT) {
        // It was ended before that.
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => return child.wait().map(|_| false),
        listens => listens?,
    }
    words.listens.store(true, Ordering::Release);
    // Nobody ends by this one, whenever it comes.
    // SAFETY: it was not waited for, so the number is still its own.
    unsafe { libc::kill(child.0, libc::SIGCONT) };
    // Both may come at once, if the program was a short one.
    if next(&events)?.fflags & libc::NOTE_EXEC != 0 { Ok(true) } else { child.wait().map(|_| false) }
}

/// Runs in the child. It comes back only if it failed.
fn become_program(file: &CStr, place: &CStr, argv: &[*const c_char], envp: &[*const c_char], terminal: c_int, begin: impl FnOnce() -> io::Result<()>) -> io::Error {
    // SAFETY: these are system calls with numbers, and with names that live here.
    unsafe {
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
    use super::super::limit::{limit, open_more, program};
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
        assert_eq!(said(program("/bin/sh")), "300\n");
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

    /// One after the other, from the call to the moment that the program has begun.
    #[test]
    #[ignore = "a measurement"]
    fn how_long_a_start_takes() {
        let (_, theirs) = std::io::pipe().unwrap();
        let theirs: OwnedFd = theirs.into();
        let mut all: Vec<_> = (0..1000)
            .map(|_| {
                let plan = Plan { file: "/usr/bin/true".into(), words: vec!["true".into()], variables: Vec::new(), place: "/".into() };
                let begun = std::time::Instant::now();
                let child = start(plan, &theirs, |_| Ok(())).unwrap();
                let took = begun.elapsed();
                child.wait().unwrap();
                took
            })
            .collect();
        all.sort();
        println!("a start takes {:?}, the slowest of a hundred {:?}", all[500], all[990]);
    }

    /// Waits for its parent and ends then, with 0 if it was told to begin.
    fn waiting(words: &Words) -> Child {
        // SAFETY: it only asks for a number.
        let parent = unsafe { libc::getpid() };
        // SAFETY: the child makes system calls only.
        match unsafe { libc::fork() } {
            // SAFETY: as above, and it ends there.
            0 => unsafe { libc::_exit(wait_for_parent(parent, words).is_err().into()) },
            pid => Child(pid),
        }
    }

    #[test]
    fn one_that_is_ended_before_it_begins_keeps_nobody_waiting() {
        for _ in 0..200 {
            let words = Shared::new().unwrap();
            let child = waiting(&words);
            // SAFETY: it is a child of this test.
            unsafe { libc::kill(child.0, libc::SIGKILL) };
            assert!(!began(&child, &words).unwrap());
        }
        // One that is ended by itself is no program either.
        let words = Shared::new().unwrap();
        assert!(!began(&waiting(&words), &words).unwrap());
    }

    /// Whether the parent speaks before the child listens or after that.
    #[test]
    fn a_child_begins_whichever_of_the_two_is_first() {
        for _ in 0..200 {
            let words = Shared::new().unwrap();
            let child = waiting(&words);
            words.listens.store(true, Ordering::Release);
            // SAFETY: it is a child of this test.
            unsafe { libc::kill(child.0, libc::SIGCONT) };
            assert_eq!(child.wait().unwrap().code(), Some(0));
        }
        let words = Shared::new().unwrap();
        words.listens.store(true, Ordering::Release);
        assert_eq!(waiting(&words).wait().unwrap().code(), Some(0));
    }

    #[test]
    fn a_child_whose_parent_ends_before_it_speaks_ends_too() {
        for _ in 0..50 {
            let words = Shared::new().unwrap();
            // SAFETY: the one between makes system calls only, and ends there.
            let between = match unsafe { libc::fork() } {
                0 => {
                    words.error.store(waiting(&words).0, Ordering::Release);
                    // SAFETY: as above.
                    unsafe { libc::_exit(0) }
                }
                pid => Child(pid),
            };
            assert_eq!(between.wait().unwrap().code(), Some(0));
            let left = words.error.load(Ordering::Acquire);
            let events = queue().unwrap();
            match listen(&events, left, libc::EVFILT_PROC, libc::NOTE_EXIT) {
                Ok(()) => assert_ne!(next(&events).unwrap().fflags & libc::NOTE_EXIT, 0),
                Err(error) => assert_eq!(error.raw_os_error(), Some(libc::ESRCH), "it has ended already"),
            }
        }
    }

    /// Ctrl+C, the jobs of a shell and somebody's own traps go by these.
    #[test]
    fn no_signal_is_held_back_from_a_program() {
        // SAFETY: only this thread holds them back, and a program is started from it.
        unsafe {
            let mut some = std::mem::zeroed();
            libc::sigemptyset(&mut some);
            for signal in [libc::SIGINT, libc::SIGCONT, libc::SIGTSTP, libc::SIGCHLD] {
                libc::sigaddset(&mut some, signal);
            }
            libc::pthread_sigmask(libc::SIG_BLOCK, &some, std::ptr::null_mut());
        }
        // A shell cannot trap what was ignored when it began, as it is for all that somebody runs
        // in the background. So this goes the whole way that programs here do.
        let (ours, theirs) = super::super::open(crate::Size { rows: 24, columns: 80, width: 0, height: 0 }).unwrap();
        let script = "ps -o sigmask= -o pending= -p $$; for s in INT CONT TSTP; do trap \"echo $s\" $s; kill -$s $$; done; echo end";
        let plan = Plan { file: "/bin/bash".into(), words: ["bash", "-c", script].map(OsString::from).into(), variables: vec![("PATH".into(), "/bin:/usr/bin".into())], place: "/".into() };
        let child = start(plan, &theirs, super::super::begin).unwrap();
        let lines = std::io::BufRead::lines(std::io::BufReader::new(std::fs::File::from(ours)));
        let all: Vec<_> = lines.map(|line| line.unwrap().trim().to_owned()).take_while(|line| line != "end").collect();
        assert!(child.wait().unwrap().success());
        assert_eq!(all[0].split_whitespace().collect::<Vec<_>>(), ["0", "0"], "{all:?}");
        assert_eq!(all[1..], ["INT", "CONT", "TSTP"]);
    }
}
