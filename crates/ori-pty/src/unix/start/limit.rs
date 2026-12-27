//! How many files this process may have open, and how many the programs that it starts.

use std::ffi::OsStr;
use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

/// How many files a program may have open that we start, if we raised that for ourselves.
static BEFORE: AtomicU64 = AtomicU64::new(0);

/// The most that a Mac's own headers name, as `OPEN_MAX`. It may call the limit endless, but
/// does not give a program endless files. It is enough for some thousand terminals elsewhere too.
const MOST: u64 = 10240;

pub(super) fn limit() -> Option<libc::rlimit> {
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: it writes the two numbers.
    (unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == 0).then_some(limit)
}

/// Lets this process have as many files open as the system allows. What is started from the
/// desktop may have 256 on a Mac and 1024 on Linux. A terminal takes up to five in a window
/// and three in the daemon.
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
pub(super) fn as_we_were() -> io::Result<()> {
    let before = BEFORE.load(Ordering::Relaxed);
    if before != 0 && let Some(limit) = limit() {
        // SAFETY: it reads the two numbers.
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &libc::rlimit { rlim_cur: before, ..limit }) };
    }
    Ok(())
}

/// How far to look for files that are open, where the system can't close them all at once.
#[cfg(not(target_os = "macos"))]
pub(super) fn most() -> i32 {
    limit().map_or(MOST, |limit| limit.rlim_cur.min(MOST)) as i32
}

/// A program that is to be started, with the limit that we were started with. One of our own
/// raises it itself, and could not tell else what the programs that it starts should have.
pub fn program(name: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(name);
    if BEFORE.load(Ordering::Relaxed) != 0 {
        // SAFETY: it makes two system calls, and needs neither memory nor a lock.
        unsafe { command.pre_exec(as_we_were) };
    }
    command
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::super::{Command, keep_each_ours};
    use super::*;
    use std::io::Read;
    use std::os::fd::AsRawFd;

    const ASKS: [&str; 2] = ["-c", "ulimit -Sn; if [ -e /dev/fd/1100 ]; then echo open; else echo closed; fi"];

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
        // As a library may leave one: it goes along to what is started, and has a high number.
        let file = std::fs::File::open("/dev/null").unwrap();
        // SAFETY: it takes numbers and gives one.
        assert_eq!(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD, 1100) }, 1100);
        let said = |command: &mut std::process::Command| String::from_utf8(command.args(ASKS).output().unwrap().stdout).unwrap();
        assert_eq!(said(&mut program("/bin/sh")), "300\nopen\n");

        // What older systems need, whether this one does or not.
        let (mut older, most) = (program("/bin/sh"), most());
        // SAFETY: it only makes system calls.
        unsafe {
            older.pre_exec(move || {
                keep_each_ours(most);
                Ok(())
            });
        }
        assert_eq!(said(&mut older), "300\nclosed\n");

        let mut shell = Command::new("/bin/sh");
        shell.args(ASKS);
        let (mut first, ours) = shell.start(crate::Size { rows: 24, columns: 80, width: 640, height: 384 }).unwrap();
        let (mut ours, mut told) = (std::fs::File::from(ours), Vec::new());
        // It ends with an error once nobody has the terminal any more.
        let _ = ours.read_to_end(&mut told);
        assert_eq!((first.wait(), String::from_utf8(told).unwrap().as_str()), (0, "300\r\nclosed\r\n"));
    }
}
