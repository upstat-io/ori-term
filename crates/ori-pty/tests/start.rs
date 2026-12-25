//! How programs come up while other threads are at work, and what is said if one does not.
#![cfg(unix)]

use ori_pty::{Session, Sink, Size, Spec};
use std::alloc::{GlobalAlloc, Layout, System};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// Between the fork and the program, memory may be locked by a thread that is not there.
struct OnlyHere;

static HERE: AtomicU32 = AtomicU32::new(0);

impl OnlyHere {
    fn check() {
        let here = HERE.load(Ordering::Relaxed);
        if here != 0 && here != std::process::id() {
            // SAFETY: it ends the child at once.
            unsafe { libc::_exit(99) };
        }
    }
}

// SAFETY: all is passed on as it is.
unsafe impl GlobalAlloc for OnlyHere {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::check();
        // SAFETY: as the caller says.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        Self::check();
        // SAFETY: as the caller says.
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static MEMORY: OnlyHere = OnlyHere;

const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };
/// A bound on a broken test, not a wait: every receive is woken by an event.
const LIMIT: Duration = Duration::from_secs(60);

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

fn start(spec: &Spec) -> anyhow::Result<(Session, Receiver<Got>)> {
    HERE.store(std::process::id(), Ordering::Relaxed);
    let (sender, receiver) = channel();
    Ok((Session::spawn(spec, SIZE, |_| Forward(sender))?, receiver))
}

fn command(words: &[&str]) -> Spec {
    Spec { command: words.iter().map(|w| w.to_string()).collect(), ..Spec::default() }
}

fn all(receiver: &Receiver<Got>) -> (String, u32) {
    let mut seen = Vec::new();
    loop {
        match receiver.recv_timeout(LIMIT).expect("its end is heard of") {
            Got::Output(bytes) => seen.extend(bytes),
            Got::Exited(code) => return (String::from_utf8_lossy(&seen).into_owned(), code),
        }
    }
}

/// Whoever holds a terminal that is not theirs keeps it from ending, and the others here go on
/// for as long as the test does.
#[test]
fn a_terminal_ends_with_its_program_whatever_starts_beside_it() {
    let over = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let mut others = Vec::new();
                while !over.load(Ordering::Relaxed) && others.len() < 25 {
                    others.push(Command::new("cat").stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap());
                }
                while !over.load(Ordering::Relaxed) {
                    std::thread::yield_now();
                }
                for mut other in others {
                    drop(other.stdin.take());
                    other.wait().unwrap();
                }
            });
        }
        let ends: Vec<_> = (0..150).map(|_| start(&command(&["true"])).map(|(_open, news)| (news.recv_timeout(Duration::from_secs(20)), _open).0)).collect();
        over.store(true, Ordering::Relaxed);
        assert!(ends.iter().all(|end| matches!(end, Ok(Ok(Got::Exited(0))))), "{ends:?}");
    });
}

#[test]
fn what_a_short_program_prints_is_never_lost() {
    for _ in 0..200 {
        let (_open, news) = start(&command(&["/bin/echo", "all of it"])).unwrap();
        assert_eq!(all(&news), ("all of it\r\n".into(), 0));
    }
}

#[test]
fn what_keeps_a_program_from_starting_is_said_in_plain_words() {
    let folder = std::env::current_exe().unwrap().with_file_name(format!("start-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = |name: &str, text: &str, rights: u32| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(folder.join(name), text).unwrap();
        std::fs::set_permissions(folder.join(name), PermissionsExt::from_mode(rights)).unwrap();
        folder.join(name).to_string_lossy().into_owned()
    };
    let (closed, lost) = (file("closed", "", 0o644), file("lost", "#!/no/such/shell\n", 0o755));
    let path = Some(folder.to_string_lossy().into_owned());
    let why = |word: &str, path: &Option<String>| {
        let spec = Spec { environment: [("PATH".into(), path.clone())].into(), ..command(&[word]) };
        format!("{:#}", start(&spec).map(drop).unwrap_err())
    };
    assert_eq!(why("/no/such/thing", &path), "Could not start /no/such/thing: file not found");
    assert_eq!(why("/", &path), "Could not start /: a folder, not a program");
    assert_eq!(why("nothing", &path), "Could not start nothing: not found in any folder listed in PATH");
    assert_eq!(why("true", &None), "Could not start true: cannot find it by name because PATH is not set; use the full path instead");
    assert_eq!(why("closed", &path), format!("Could not start closed: {closed}: no permission to run this file"));
    assert!(why(&lost, &path).starts_with(&format!("Could not start {lost}: missing the interpreter named on a script's first line, or the system loader for a compiled program")));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_shell_comes_up_as_at_a_login_and_in_a_folder_that_is_there() {
    let folder = std::env::current_exe().unwrap().with_file_name(format!("login-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(".profile"), "echo login $0 in $PWD; exit 3\n").unwrap();
    let home = folder.canonicalize().unwrap().to_string_lossy().into_owned();
    let environment = [("HOME".into(), Some(home.clone())), ("SHELL".into(), Some("/bin/sh".into()))].into();
    let (_open, news) = start(&Spec { environment, directory: Some("/no/such/folder".into()), ..Spec::default() }).unwrap();
    assert_eq!(all(&news), (format!("login -sh in {home}\r\n"), 3));
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_letter_of_two_bytes_is_taken_back_whole() {
    let (open, news) = start(&command(&["/bin/sh", "-c", "stty -echo; echo ready; read line; printf %s \"$line\" | od -An -tx1"])).unwrap();
    assert_eq!(news.recv_timeout(LIMIT), Ok(Got::Output(b"ready\r\n".into())));
    open.write("a\u{fc}\u{7f}b\n");
    assert_eq!(all(&news).0.split_whitespace().collect::<Vec<_>>(), ["61", "62"]);
}

/// A signal that we were started with to be ignored does not stay so, and one that ends a
/// program is told as shells do.
#[test]
fn signals_mean_to_a_program_what_they_usually_do() {
    // SAFETY: nothing in these tests goes by it.
    unsafe { libc::signal(libc::SIGALRM, libc::SIG_IGN) };
    let (_open, news) = start(&command(&["/bin/sh", "-c", "kill -ALRM $$; echo still here"])).unwrap();
    assert_eq!(all(&news), (String::new(), 128 + libc::SIGALRM as u32));
}
