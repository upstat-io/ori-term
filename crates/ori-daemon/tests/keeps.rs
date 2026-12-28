//! How much of what a shell showed is there again once another window takes it up.
#![cfg(unix)]

mod ends;

use ori_daemon::{Daemon, state_of};
use ori_pty::{HearOn, Host, Sink, Size, Source, Spec, State};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };
/// A bound on a broken test, not a wait: all that is waited for is told.
const LIMIT: Duration = Duration::from_secs(120);
const SOCKET: &str = "KEEPS_SOCKET";
/// What a window was told to hold.
const LONG: usize = 50_000;
/// What is held if nobody says.
const USUAL: usize = 10_000;

/// Not a test by itself: the others start this program again, and this is what runs then.
#[test]
fn another_process() {
    if let Some(socket) = std::env::var_os(SOCKET) {
        // What runs one test at a time has begun a line with its name, and the word needs its own.
        println!();
        ori_daemon::run(Path::new(&socket)).unwrap();
    }
}

/// A folder that goes with the test.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        // Not by its real path, which can be longer, and that of a socket has to be short.
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
        let all = checkout.join(".local/test");
        std::fs::create_dir_all(&all).unwrap();
        Self(all.join(format!("k{}-{name}", std::process::id())))
    }

    fn words(&self) -> [PathBuf; 2] {
        ["go", "done"].map(|word| self.0.join(word))
    }

    fn connect(&self) -> Daemon {
        let socket = Daemon::socket(&self.0);
        Daemon::connect(&socket, || {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command.args(["--exact", "another_process", "--nocapture"]).env(SOCKET, &socket);
            command
        })
        .unwrap()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if std::thread::panicking() {
            ends::end_all(Daemon::socket(&self.0));
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What a window shows, which holds as much as it was told.
struct Pane {
    screen: Mutex<ori_vt::Terminal>,
    news: Condvar,
}

struct Hears(Arc<Pane>);

impl Sink for Hears {
    fn output(&mut self, bytes: &[u8]) {
        self.0.screen.lock().unwrap().advance(bytes);
        self.0.news.notify_all();
    }
    fn exited(&mut self, _: u32) {}
    fn state(&mut self) -> Option<Vec<u8>> {
        Some(state_of(&mut self.0.screen.lock().unwrap(), true))
    }
}

impl Pane {
    fn new(limit: usize) -> Arc<Self> {
        let size = ori_vt::grid::Size { rows: SIZE.rows.into(), columns: SIZE.columns.into() };
        Arc::new(Self { screen: Mutex::new(ori_vt::Terminal::new(size, limit)), news: Condvar::new() })
    }

    /// Waits until the row above the cursor is this.
    fn until(&self, wanted: &str) {
        let last = |t: &ori_vt::Terminal| t.cursor().row.checked_sub(1).map(|row| t.grid().row(row).text(0..SIZE.columns.into()).trim_end().to_string());
        let (_seen, late) = self.news.wait_timeout_while(self.screen.lock().unwrap(), LIMIT, |t| last(t).as_deref() != Some(wanted)).unwrap();
        assert!(!late.timed_out(), "no {wanted}");
    }

    /// The numbers that it holds.
    fn numbers(&self) -> Vec<u32> {
        let screen = self.screen.lock().unwrap();
        let grid = screen.grid();
        grid.numbers().filter_map(|n| grid.line(n).unwrap().text(0..SIZE.columns.into()).trim().parse().ok()).collect()
    }
}

/// Counts to 30,000, and to 80,000 once somebody writes to `go`. Then it writes to `done`.
fn counts(host: &dyn Host, place: &Place, pane: &Arc<Pane>) -> Box<dyn Source> {
    let [go, done] = place.words();
    for word in [&go, &done] {
        let _ = std::fs::remove_file(word);
        assert!(Command::new("mkfifo").arg(word).status().unwrap().success());
    }
    let script = format!("stty -echo; seq 1 30000; read x < '{}'; seq 30001 80000; echo > '{}'; read x", go.display(), done.display());
    let spec = Spec { command: ["/bin/sh", "-c", &script].map(String::from).into(), ..Spec::default() };
    let hears = Hears(pane.clone());
    host.start(&spec, SIZE, Box::new(|_| Box::new(hears))).unwrap()
}

/// Has it go on from a state, which may come after a while.
fn goes_on(pane: &Arc<Pane>) -> HearOn {
    let hears = Hears(pane.clone());
    Box::new(move |state: State, _| {
        hears.0.screen.lock().unwrap().go_on(state.bytes);
        hears.0.news.notify_all();
        Box::new(hears)
    })
}

fn take_up(host: &dyn Host, number: u64, pane: &Arc<Pane>) -> Box<dyn Source> {
    host.take(number, goes_on(pane)).unwrap()
}

/// The numbers up to this, as many as fit.
fn last(to: u32, held: usize) -> Vec<u32> {
    ((to + 1).saturating_sub(held as u32).max(1)..=to).collect()
}

/// Leaves a shell that has counted to 30,000 and with `more` counts on to 80,000, and gives what
/// the next window holds.
fn left_and_taken(host: &dyn Host, place: &Place, told: Option<usize>, more: bool) -> Vec<u32> {
    let first = Pane::new(LONG);
    let shell = counts(host, place, &first);
    told.into_iter().for_each(|lines| shell.hold(lines));
    first.until("30000");
    until_known(&*shell);
    let number = shell.number().unwrap();
    assert!(shell.leave(&mut || state_of(&mut first.screen.lock().unwrap(), true)));
    if more {
        let [go, done] = place.words();
        std::fs::write(go, "\n").unwrap();
        std::fs::read(done).unwrap();
    }
    // The end of what is printed there may not have been read yet, and comes on top for this one.
    let next = Pane::new(if more { told.unwrap_or(USUAL) } else { LONG });
    let shell = take_up(host, number, &next);
    next.until(if more { "80000" } else { "30000" });
    let held = next.numbers();
    drop(shell);
    held
}

/// Another machine says it after a while.
fn until_known(shell: &dyn Source) {
    let begun = std::time::Instant::now();
    while shell.number().is_none() {
        assert!(begun.elapsed() < LIMIT, "it has no number");
        std::thread::yield_now();
    }
}

fn check(held: &[u32], to: u32, most: usize) {
    // The screen comes on top of what is above it, and its last row holds the cursor.
    let wanted = last(to, most + usize::from(SIZE.rows) - 1);
    assert!(held == wanted, "{} from {:?} instead of {} from {:?}", held.len(), held.first(), wanted.len(), wanted.first());
}

#[test]
fn a_long_scrollback_is_there_again_after_nobody_showed_it() {
    let place = Place::new("long");
    let daemon = place.connect();
    check(&left_and_taken(&daemon, &place, Some(LONG), false), 30_000, LONG);
    check(&left_and_taken(&daemon, &place, Some(LONG), true), 80_000, LONG);
}

/// As an app does that is older than the service.
#[test]
fn one_that_does_not_say_how_much_has_the_usual() {
    let place = Place::new("usual");
    let daemon = place.connect();
    check(&left_and_taken(&daemon, &place, None, false), 30_000, USUAL);
    check(&left_and_taken(&daemon, &place, None, true), 80_000, USUAL);
}

/// What is said right after the start is said before the other machine has greeted.
#[test]
fn another_machine_holds_as_much() {
    let place = Place::new("far");
    let daemon = place.connect();
    let ((orders, asks), (hears, news)) = (std::io::pipe().unwrap(), std::io::pipe().unwrap());
    let relaying = std::thread::spawn(move || ori_daemon::far::relay(&daemon, orders, news));
    let far = ori_daemon::far::Far::over(hears, asks, |_| {}).unwrap();
    check(&left_and_taken(&far, &place, Some(LONG), false), 30_000, LONG);
    check(&left_and_taken(&far, &place, Some(LONG), true), 80_000, LONG);
    check(&left_and_taken(&far, &place, None, false), 30_000, USUAL);
    drop(far);
    let _ = relaying.join();
}

#[test]
fn one_that_joins_gets_all_and_cuts_nothing() {
    let place = Place::new("joins");
    let daemon = place.connect();
    let first = Pane::new(LONG);
    let shell = counts(&daemon, &place, &first);
    shell.hold(LONG);
    first.until("30000");
    let next = Pane::new(LONG);
    let number = shell.number().unwrap();
    let other = daemon.join(number, SIZE, false, goes_on(&next)).unwrap();
    check(&next.numbers(), 30_000, LONG);
    // One that wants less asks for less, and the others still have theirs.
    other.hold(100);
    assert!(other.leave(&mut Vec::new));
    assert!(shell.leave(&mut || state_of(&mut first.screen.lock().unwrap(), true)));
    let last = Pane::new(LONG);
    let shell = take_up(&daemon, number, &last);
    check(&last.numbers(), 30_000, LONG);
    drop(shell);
}

/// For one that takes no parts it is cut at its older end, and the shell is not lost.
#[test]
fn no_state_is_longer_than_one_message_takes() {
    let size = ori_vt::grid::Size { rows: 24, columns: 80 };
    let mut terminal = ori_vt::Terminal::new(size, 1_000_000);
    // Short ones first, so that the last ones say too little of how many fit.
    (0..300_000).for_each(|_| terminal.advance(b"short\r\n"));
    (0..300_000).for_each(|n| terminal.advance(format!("{n:070}\r\n").as_bytes()));
    let state = state_of(&mut terminal, false);
    assert!((12 << 20..=16 << 20).contains(&state.len()), "{}", state.len());
    let mut next = ori_vt::Terminal::new(size, 1_000_000);
    next.go_on(&state);
    assert_eq!(next.grid().row(22).text(0..70), format!("{:070}", 299_999));
}

/// More than one message takes: a state goes in parts, near and far, and nothing of it is lost.
#[test]
fn a_state_that_is_longer_than_a_message_comes_whole() {
    const LINES: usize = 180_000;
    let place = Place::new("whole");
    let daemon = place.connect();
    let ((orders, asks), (hears, news)) = (std::io::pipe().unwrap(), std::io::pipe().unwrap());
    let begun = place.connect();
    let relaying = std::thread::spawn(move || ori_daemon::far::relay(&begun, orders, news));
    let far = ori_daemon::far::Far::over(hears, asks, |_| {}).unwrap();
    for host in [&daemon as &dyn Host, &far] {
        let first = Pane::new(1_000_000);
        let script = r#"stty -echo; read x; seq 1 180000 | awk '{printf "\033[31m%06d\033[0m \033[1;32ma line\033[0m of text \033[38;5;200msuch as\033[0m programs print, \033[4msome\033[0m\n", $1}'; echo all; while read x; do echo got $x; done"#;
        let spec = Spec { command: ["/bin/sh", "-c", script].map(String::from).into(), ..Spec::default() };
        let hears = Hears(first.clone());
        let shell = host.start(&spec, SIZE, Box::new(|_| Box::new(hears))).unwrap();
        shell.hold(1_000_000);
        shell.writer().write("\n");
        first.until("all");
        until_known(&*shell);
        let number = shell.number().unwrap();
        let length = state_of(&mut first.screen.lock().unwrap(), true).len();
        assert!(length > 16 << 20, "{length} fits into one message");
        assert!(shell.leave(&mut || state_of(&mut first.screen.lock().unwrap(), true)));
        let next = Pane::new(1_000_000);
        let shell = take_up(host, number, &next);
        shell.hold(1_000_000);
        // It is typed in before all is there, and that is not lost.
        shell.writer().write("this\n");
        next.until("got this");
        let screen = next.screen.lock().unwrap();
        let grid = screen.grid();
        let begins = |n| grid.line(n).unwrap().text(0..6).parse::<usize>().ok();
        assert!(grid.numbers().filter_map(begins).eq(1..=LINES), "lines are missing");
        drop(screen);
        // Whoever held it in between holds all of it still.
        assert!(shell.leave(&mut || state_of(&mut next.screen.lock().unwrap(), true)));
        let last = Pane::new(1_000_000);
        let shell = take_up(host, number, &last);
        last.until("got this");
        let held = |p: &Pane| p.screen.lock().unwrap().grid().scrollback();
        assert_eq!(held(&last), held(&next));
        drop(shell);
    }
    drop((far, daemon));
    let _ = relaying.join();
}
