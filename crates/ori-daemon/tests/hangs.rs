//! A daemon that lives and says nothing. Most are stand-ins, which do exactly one thing wrong. The
//! others are real ones that the system has stopped.

// Only real ones have to be ended.
#[cfg(unix)]
mod ends;

use ori_daemon::{Daemon, Older, PROTOCOL, Silent};
use ori_pty::Host;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
mod lines {
    use std::os::unix::net::UnixListener;
    use std::path::Path;

    pub type Line = std::os::unix::net::UnixStream;
    /// What stands before a message.
    pub const BEFORE: usize = 0;

    pub fn serve(socket: &Path, mut came: impl FnMut(Line) + Send + 'static) {
        let listener = UnixListener::bind(socket).unwrap();
        std::thread::spawn(move || listener.incoming().for_each(|line| came(line.unwrap())));
    }
}

#[cfg(windows)]
mod lines {
    use ori_pty::windows::{Event, pipe};
    use std::path::Path;

    pub type Line = pipe::Line;
    /// The numbers of what is handed over.
    pub const BEFORE: usize = 24;

    pub fn serve(socket: &Path, mut came: impl FnMut(Line) + Send + 'static) {
        let listener = pipe::Listener::bind(&ori_daemon::Daemon::address(socket).unwrap()).unwrap();
        std::thread::spawn(move || {
            let never = Event::new().unwrap();
            loop {
                listener.next(&never).unwrap().into_iter().for_each(&mut came);
            }
        });
    }
}

use lines::Line;

/// A bound on a test that hangs. What is tested has a shorter one of its own.
const LIMIT: Duration = Duration::from_secs(60);

/// A folder that goes with the test. Its path is short, as that of a socket has to be.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        // Not by its real path, which can be longer.
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
        let folder = checkout.join(".local/test").join(format!("h{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        Self(folder)
    }

    fn socket(&self) -> PathBuf {
        Daemon::socket(&self.0)
    }

    fn of(&self, protocol: u32) -> PathBuf {
        self.0.join(format!("shells-{protocol}"))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Does something in a thread, and fails if it does not come to an end. Also says how long it took.
fn in_time<T: Send + 'static>(what: &str, act: impl FnOnce() -> T + Send + 'static) -> (T, Duration) {
    let (tell, told) = channel();
    let began = Instant::now();
    thread::spawn(move || tell.send(act()));
    let done = told.recv_timeout(LIMIT).unwrap_or_else(|_| panic!("{what} waits without end"));
    (done, began.elapsed())
}

/// Where a stand-in cannot tell whether it was asked once more. Whoever waits does so for the whole
/// limit of 5 seconds, and a slow machine takes less than that for all else.
#[cfg(unix)]
fn at_once(what: &str, took: Duration) {
    assert!(took < Duration::from_secs(5), "{what} waited once more, for {took:?}");
}

/// The next that is asked, or none once the line has ended.
fn asked(mut line: &Line) -> Option<Value> {
    let mut head = [0; lines::BEFORE + 8];
    line.read_exact(&mut head).ok()?;
    let length = |at: usize| u32::from_le_bytes(head[lines::BEFORE + at..][..4].try_into().unwrap()) as usize;
    let mut body = vec![0; length(0) + length(4)];
    line.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body[..length(0)]).unwrap())
}

fn tell(mut line: &Line, what: &Value) {
    let body = serde_json::to_vec(what).unwrap();
    let frame = [&[0; lines::BEFORE][..], &(body.len() as u32).to_le_bytes(), &[0; 4], &body].concat();
    line.write_all(&frame).unwrap();
}

fn greet(line: &Line, protocol: u32) {
    assert!(asked(line).unwrap().get("hello").is_some());
    tell(line, &json!({ "hello": { "protocol": protocol, "version": "stand-in", "line": 1, "holds": true, "shares": true } }));
}

fn listed(shell: u64) -> Value {
    json!({ "listed": { "shells": [{ "shell": shell, "pid": null, "held": false }], "kept": [format!("windows of {shell}")] } })
}

/// Said once, and heard by all.
#[derive(Clone, Default)]
struct Word(Arc<(Mutex<bool>, Condvar)>);

impl Word {
    fn say(&self) {
        *self.0.0.lock().unwrap() = true;
        self.0.1.notify_all();
    }

    fn wait(&self) {
        drop(self.0.1.wait_while(self.0.0.lock().unwrap(), |said| !*said).unwrap());
    }
}

/// What is there answers no more than its greeting, if that.
fn stands(socket: &Path, protocol: Option<u32>) -> Arc<AtomicU32> {
    let came = Arc::new(AtomicU32::new(0));
    let counts = came.clone();
    lines::serve(socket, move |line| {
        counts.fetch_add(1, Ordering::Relaxed);
        thread::spawn(move || {
            protocol.into_iter().for_each(|p| greet(&line, p));
            while asked(&line).is_some() {}
        });
    });
    came
}

fn nobody() -> Command {
    panic!("another daemon is begun beside one that hangs")
}

#[test]
fn one_that_does_not_greet_is_given_up_and_no_other_takes_its_place() {
    let place = Place::new("mute");
    let socket = place.socket();
    let came = stands(&socket, None);
    let (found, _) = in_time("finding a daemon", move || Daemon::connect(&socket, nobody).map(drop));
    assert!(found.unwrap_err().is::<Silent>());
    assert_eq!(came.load(Ordering::Relaxed), 1);
    #[cfg(unix)]
    assert!(place.socket().exists(), "nobody reaches it any more");
}

#[test]
fn one_that_only_greets_is_waited_for_once() {
    let place = Place::new("greets");
    let socket = place.socket();
    let (tells, told) = channel();
    lines::serve(&socket, move |line| {
        greet(&line, PROTOCOL);
        let tells = tells.clone();
        thread::spawn(move || tells.send(std::iter::from_fn(|| asked(&line)).count()));
    });
    let daemon = Arc::new(Daemon::connect(&socket, nobody).unwrap());
    let asks = daemon.clone();
    assert!(in_time("asking for shells", move || asks.list().is_err()).0);
    let (none, _) = in_time("asking again", move || daemon.list().is_err() && daemon.left().is_empty() && daemon.kept().is_empty());
    assert!(none);
    // The line has ended with the last who had the daemon. Only what is asked is waited for.
    assert_eq!(told.recv_timeout(LIMIT).unwrap(), 1, "it was asked again");
}

#[test]
fn one_that_reads_nothing_more_holds_nobody_up_twice() {
    let place = Place::new("full");
    let socket = place.socket();
    let (lines, line) = channel();
    lines::serve(&socket, move |line| {
        greet(&line, PROTOCOL);
        lines.send(line).unwrap();
    });
    let daemon = Arc::new(Daemon::connect(&socket, nobody).unwrap());
    let line = line.recv_timeout(LIMIT).unwrap();
    let much = "w".repeat(4 << 20);
    let (says, again) = (daemon.clone(), much.clone());
    in_time("telling of windows", move || says.keep(&much));
    // From here on there is room on the line. A second message would go out, and stand where the rest
    // of the first is missing.
    let (tells, over) = channel();
    thread::spawn(move || {
        let ended = asked(&line).is_none();
        tells.send(ended)
    });
    let says = daemon.clone();
    in_time("telling once more", move || says.keep(&again));
    // The line is still there, as what it has would be read by both otherwise. It ends with the last
    // who has the daemon, in the middle of that message.
    assert!(over.try_recv().is_err(), "the line was closed, or more was said");
    drop(daemon);
    assert!(over.recv_timeout(LIMIT).unwrap());
}

#[test]
fn an_answer_that_comes_late_is_not_taken_for_that_to_another_question() {
    let place = Place::new("late");
    let socket = place.socket();
    let wakes = Word::default();
    let sleeps = wakes.clone();
    lines::serve(&socket, move |line| {
        let sleeps = sleeps.clone();
        thread::spawn(move || {
            greet(&line, PROTOCOL);
            let mut shell = 0;
            while asked(&line).is_some() {
                sleeps.wait();
                shell += 1;
                tell(&line, &listed(shell));
            }
        });
    });
    let daemon = Arc::new(Daemon::connect(&socket, nobody).unwrap());
    let asks = daemon.clone();
    assert!(in_time("asking for shells", move || asks.list().is_err()).0);
    wakes.say();
    let (list, _) = in_time("hearing of it again", move || loop {
        match daemon.list() {
            Ok(list) => break list,
            Err(_) => thread::yield_now(),
        }
    });
    assert_eq!((list.0[0].shell.0, list.1), (2, vec!["windows of 2".to_string()]));
}

#[test]
fn older_ones_that_hang_cost_the_time_of_one_and_hide_none_that_answers() {
    let look = |older: &Arc<Older>| {
        let older = older.clone();
        in_time("looking for older ones", move || older.lists().iter().map(|l| l.0[0].shell.0).collect::<Vec<_>>())
    };
    let place = Place::new("both");
    let came = [stands(&place.of(3), None), stands(&place.of(4), None)];
    let both = Arc::new(Older::new(&place.socket()));
    let (left, took) = look(&both);
    // The limit of one is 5 seconds.
    assert!(left.is_empty() && both.is_silent() && took < Duration::from_secs(9), "{left:?} after {took:?}");
    look(&both);
    // Whoever is waited for was gone to before.
    assert_eq!(came.map(|c| c.load(Ordering::Relaxed)), [1, 1], "the second look waited once more");

    // One that answers stands beside one that does not greet, and beside one that says no more than that.
    for greets in [None, Some(3)] {
        let place = Place::new(if greets.is_some() { "beside" } else { "mixed" });
        let came = stands(&place.of(3), greets);
        lines::serve(&place.of(4), |line| {
            thread::spawn(move || {
                greet(&line, 4);
                while asked(&line).is_some() {
                    tell(&line, &listed(8));
                }
            });
        });
        let older = Arc::new(Older::new(&place.socket()));
        assert_eq!(look(&older).0, [8]);
        assert!(older.is_silent());
        assert_eq!(look(&older).0, [8]);
        assert!(older.with(8).is_some());
        assert_eq!(came.load(Ordering::Relaxed), 1, "the second look waited once more");
    }
}

/// Somebody else stands in the gate and does not go on.
#[test]
fn a_gate_that_stays_shut_is_waited_for_no_longer_than_an_answer() {
    let place = Place::new("gate");
    let gate = std::fs::File::create(place.socket().with_extension("lock")).unwrap();
    gate.lock().unwrap();
    let socket = place.socket();
    let (found, _) = in_time("finding a daemon", move || Daemon::connect(&socket, nobody).map(drop));
    assert!(found.unwrap_err().is::<Silent>());
    // Whoever gave up does not keep it shut either.
    gate.unlock().unwrap();
    drop(gate);
    let again = std::fs::File::open(place.socket().with_extension("lock")).unwrap();
    in_time("the gate", move || again.lock().unwrap());
}

/// Real ones, stopped by the system.
#[cfg(unix)]
mod stopped {
    use super::*;
    use ori_pty::{HearOn, Sink, Size, Source, Spec};
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    use std::sync::mpsc::{Receiver, Sender};

    const SOCKET: &str = "HANGS_SOCKET";
    const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };

    /// Not a test by itself: the others start this program again, and this is what runs then.
    #[test]
    fn another_process() {
        let Some(socket) = std::env::var_os(SOCKET) else { return };
        // What runs one test at a time has begun a line with its name, and the word needs its own.
        println!();
        ori_daemon::run(Path::new(&socket)).unwrap();
    }

    fn begun(socket: &Path) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "stopped::another_process", "--nocapture"]).env(SOCKET, socket);
        command
    }

    /// A daemon that was started here, which goes on when the test ends however that is.
    struct Real {
        place: Place,
        daemon: Arc<Daemon>,
        pid: u32,
    }

    impl Real {
        fn new(name: &str) -> Self {
            let place = Place::new(name);
            let socket = place.socket();
            let daemon = Daemon::connect(&socket, || begun(&socket)).unwrap();
            let pid = daemon.began().unwrap();
            Self { place, daemon: Arc::new(daemon), pid }
        }

        fn signal(&self, name: &str) {
            assert!(Command::new("kill").args([name, &self.pid.to_string()]).status().unwrap().success());
        }

        /// Its threads stop one after the other, and until the last has, one of them may still answer.
        fn stop(&self) {
            self.signal("-STOP");
            let pid = Pid::from_raw(self.pid.try_into().unwrap()).unwrap();
            let seen = waitid(WaitId::Pid(pid), WaitIdOptions::STOPPED).unwrap().unwrap();
            assert!(seen.stopped(), "it ended");
        }

        /// Until it answers again, all of its shells.
        fn until_awake(&self) -> Vec<ori_daemon::Listed> {
            let daemon = self.daemon.clone();
            in_time("waking", move || loop {
                match daemon.list() {
                    Ok(list) => break list.0,
                    Err(_) => thread::yield_now(),
                }
            })
            .0
        }
    }

    impl Drop for Real {
        fn drop(&mut self) {
            // The number of one that has ended may be that of somebody else by now.
            if !self.daemon.is_gone() {
                self.signal("-CONT");
            }
            if thread::panicking() {
                ends::end_all(self.place.socket());
            }
        }
    }

    struct Forward(Sender<Vec<u8>>);

    impl Sink for Forward {
        fn output(&mut self, bytes: &[u8]) {
            let _ = self.0.send(bytes.into());
        }
        fn exited(&mut self, _: u32) {}
        fn state(&mut self) -> Option<Vec<u8>> {
            Some(Vec::new())
        }
    }

    /// What a shell prints, piece by piece.
    type Heard = Receiver<Vec<u8>>;

    fn start(daemon: &Daemon, script: &str) -> anyhow::Result<(Box<dyn Source>, Heard)> {
        let spec = Spec { command: ["/bin/sh", "-c", script].map(String::from).into(), ..Spec::default() };
        let (sender, heard) = channel();
        Ok((daemon.start(&spec, SIZE, Box::new(|_| Box::new(Forward(sender))))?, heard))
    }

    fn until(heard: &Heard, seen: &mut String, wanted: &str) {
        while !seen.contains(wanted) {
            seen.push_str(&String::from_utf8_lossy(&heard.recv_timeout(LIMIT).unwrap()));
        }
    }

    const REPEATS: &str = "stty -echo; echo ready; while read x; do echo got $x.; done";

    #[test]
    fn a_shell_goes_on_while_its_daemon_is_stopped_and_all_is_as_before_after_that() {
        let real = Real::new("real");
        let (shell, heard) = start(&real.daemon, REPEATS).unwrap();
        let mut seen = String::new();
        until(&heard, &mut seen, "ready");
        real.stop();
        let asks = real.daemon.clone();
        let (failed, _) = in_time("starting another", move || start(&asks, "exec cat").is_err());
        assert!(failed);
        shell.writer().write("meanwhile\n");
        until(&heard, &mut seen, "got meanwhile.");
        assert!(shell.number().is_some(), "it would end with its window");
        real.signal("-CONT");
        // The other was begun after all, and nobody has it.
        while real.until_awake().len() > 1 {}
        shell.writer().write("after\n");
        until(&heard, &mut seen, "got after.");
        assert_eq!(seen.matches("got").count(), 2, "{seen:?}");
        // It can be left and had back.
        let number = shell.number().unwrap();
        assert!(shell.leave(&mut || b"what it showed".to_vec()));
        assert_eq!(real.until_awake().iter().map(|s| (s.shell.0, s.held)).collect::<Vec<_>>(), [(number, false)]);
        let (sender, heard) = channel();
        let shell = real.daemon.take(number, Box::new(move |state, _| {
            sender.send(state.bytes.to_vec()).unwrap();
            Box::new(Forward(sender))
        })).unwrap();
        until(&heard, &mut String::new(), "what it showed");
        shell.writer().write("back\n");
        until(&heard, &mut String::new(), "got back.");
    }

    #[test]
    fn a_shell_that_is_closed_while_its_daemon_is_stopped_ends_once_that_wakes() {
        let real = Real::new("closed");
        let (stays, heard) = start(&real.daemon, REPEATS).unwrap();
        until(&heard, &mut String::new(), "ready");
        let (goes, _heard) = start(&real.daemon, "exec cat").unwrap();
        real.stop();
        let asks = real.daemon.clone();
        assert!(in_time("asking for shells", move || asks.list().is_err()).0);
        let (_, took) = in_time("closing one", move || drop(goes));
        at_once("closing", took);
        real.signal("-CONT");
        assert_eq!(real.until_awake().iter().map(|s| Some(s.shell.0)).collect::<Vec<_>>(), [stays.number()]);
    }

    #[test]
    fn a_shell_that_comes_too_late_is_left_again_as_it_was() {
        let real = Real::new("taken");
        let (shell, heard) = start(&real.daemon, REPEATS).unwrap();
        until(&heard, &mut String::new(), "ready");
        let number = shell.number().unwrap();
        assert!(shell.leave(&mut || b"what it showed".to_vec()));
        assert!(!real.until_awake()[0].held);
        real.stop();
        let asks = real.daemon.clone();
        let none: HearOn = Box::new(|_, _| panic!("it is shown"));
        assert!(in_time("taking it up", move || asks.take(number, none).is_err()).0);
        real.signal("-CONT");
        while real.until_awake()[0].held {}
        let (sender, heard) = channel();
        let shell = real.daemon.take(number, Box::new(move |state, _| {
            sender.send(state.bytes.to_vec()).unwrap();
            Box::new(Forward(sender))
        })).unwrap();
        until(&heard, &mut String::new(), "what it showed");
        shell.writer().write("back\n");
        until(&heard, &mut String::new(), "got back.");
    }

    #[test]
    fn one_that_is_stopped_is_not_replaced_and_keeps_its_shells_for_the_next_window() {
        let real = Real::new("next");
        let (shell, heard) = start(&real.daemon, REPEATS).unwrap();
        until(&heard, &mut String::new(), "ready");
        real.stop();
        let socket = real.place.socket();
        assert!(in_time("another window", move || Daemon::connect(&socket, nobody).is_err()).0);
        real.signal("-CONT");
        let next = Daemon::connect(&real.place.socket(), nobody).unwrap();
        assert_eq!(next.list().unwrap().0.iter().map(|s| Some(s.shell.0)).collect::<Vec<_>>(), [shell.number()]);
    }

    #[test]
    fn a_shell_that_two_windows_show_is_left_by_both_while_its_daemon_is_stopped() {
        let real = Real::new("two");
        let (shell, heard) = start(&real.daemon, REPEATS).unwrap();
        until(&heard, &mut String::new(), "ready");
        let number = shell.number().unwrap();
        let other = Arc::new(Daemon::connect(&real.place.socket(), nobody).unwrap());
        let (sender, seen) = channel();
        let beside = other.join(number, SIZE, false, Box::new(move |_, _| Box::new(Forward(sender)))).unwrap();
        shell.writer().write("both\n");
        until(&seen, &mut String::new(), "got both.");
        real.stop();
        let joins = other.clone();
        let none: HearOn = Box::new(|_, _| panic!("it is shown"));
        assert!(in_time("showing it once more", move || joins.join(number, SIZE, false, none).is_err()).0);
        in_time("leaving it", move || beside.leave(&mut Vec::new));
        in_time("leaving it for good", move || shell.leave(&mut Vec::new));
        real.signal("-CONT");
        while real.until_awake().iter().any(|s| s.held) {}
        let (sender, heard) = channel();
        let shell = real.daemon.take(number, Box::new(move |_, _| Box::new(Forward(sender)))).unwrap();
        shell.writer().write("back\n");
        until(&heard, &mut String::new(), "got back.");
    }

    #[test]
    fn a_shell_that_two_windows_show_is_read_on_if_its_daemon_is_ended_because_it_hung() {
        let real = Real::new("ended");
        let (shell, heard) = start(&real.daemon, REPEATS).unwrap();
        until(&heard, &mut String::new(), "ready");
        let number = shell.number().unwrap();
        let other = Arc::new(Daemon::connect(&real.place.socket(), nobody).unwrap());
        let (sender, seen) = channel();
        let beside = other.join(number, SIZE, false, Box::new(move |_, _| Box::new(Forward(sender)))).unwrap();
        real.stop();
        for daemon in [&real.daemon, &other] {
            let asks = daemon.clone();
            assert!(in_time("asking for shells", move || asks.list().is_err()).0 && daemon.is_silent());
            let joins = daemon.clone();
            let none: HearOn = Box::new(|_, _| panic!("it is shown"));
            assert!(in_time("showing it once more", move || joins.join(number, SIZE, false, none).is_err()).0);
        }
        real.signal("-KILL");
        while beside.number().is_some() || shell.number().is_some() {
            thread::yield_now();
        }
        // One of the two reads, whichever it is, and the other types to nobody.
        shell.writer().write("one\n");
        beside.writer().write("two\n");
        let (both, reads) = channel();
        for from in [heard, seen] {
            let both = both.clone();
            thread::spawn(move || from.iter().for_each(|bytes| drop(both.send(bytes))));
        }
        until(&reads, &mut String::new(), "got ");
        // The shell has a line of its own, whose end may be heard of before that of the window's line.
        for daemon in [real.daemon.clone(), other] {
            in_time("hearing of its end", move || while !daemon.is_gone() { thread::yield_now() });
        }
        let _ = std::fs::remove_file(real.place.socket());
    }

    /// How long a healthy one takes, at the most.
    #[test]
    #[ignore = "a measurement"]
    fn healthy() {
        let real = Real::new("healthy");
        let _stays = start(&real.daemon, "exec cat").unwrap();
        let most = |what: &str, count: usize, act: &mut dyn FnMut()| {
            let mut all: Vec<Duration> = (0..count).map(|_| { let began = Instant::now(); act(); began.elapsed() }).collect();
            all.sort();
            println!("{what}: middle {:?}, longest {:?} of {count}", all[count / 2], all[count - 1]);
        };
        most("greeting", 2000, &mut || drop(Daemon::connect(&real.place.socket(), nobody).unwrap()));
        most("list", 5000, &mut || drop(real.daemon.list().unwrap()));
        most("start", 500, &mut || drop(start(&real.daemon, "exec cat").unwrap()));
        let long: Vec<u8> = (0..1_000_000).flat_map(|n| format!("\x1b[3{}m{n} {}\r\n", n % 8, "word ".repeat(14)).into_bytes()).collect();
        println!("a state of {} MB", long.len() >> 20);
        most("long state, left and taken up", 5, &mut || {
            let shell = start(&real.daemon, "exec cat").unwrap().0;
            shell.hold(1_000_000);
            let number = shell.number().unwrap();
            shell.leave(&mut || long.clone());
            let began = Instant::now();
            real.daemon.list().unwrap();
            println!("  read after {:?}", began.elapsed());
            let began = Instant::now();
            real.daemon.take(number, Box::new(|_, _| Box::new(Forward(channel().0)))).unwrap();
            println!("  taken after {:?}", began.elapsed());
        });
    }
}
