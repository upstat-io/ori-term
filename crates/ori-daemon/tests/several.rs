//! One shell in several windows, with the daemon as a real process.
#![cfg(unix)]

use ori_daemon::{Counts, Daemon};
use ori_pty::{Host, Sink, Size, Source, Spec, State, Writer};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };
const SMALL: Size = Size { rows: 10, columns: 40, width: 320, height: 160 };
/// A bound on a broken test, not a wait: all that is waited for is told.
const LIMIT: Duration = Duration::from_secs(120);
const SOCKET: &str = "SEVERAL_SOCKET";
/// How often a shell goes from one window to two and back while it prints or is typed in.
const TURNS: usize = 25;

/// Not a test by itself: the others start this program again, and this is what runs then.
#[test]
fn another_process() {
    if let Some(socket) = std::env::var_os(SOCKET) {
        ori_daemon::run(Path::new(&socket)).unwrap();
    }
}

/// A folder that goes with the test.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/s{}-{name}", std::process::id()));
        std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
        Self(folder.parent().unwrap().canonicalize().unwrap().join(folder.file_name().unwrap()))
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
        // Its socket is the last thing that the daemon takes away.
        while !std::thread::panicking() && Daemon::socket(&self.0).exists() {
            std::thread::yield_now();
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What a window knows of a shell.
#[derive(Default)]
struct Seen {
    screen: Option<ori_vt::Terminal>,
    /// All that was printed, as it came.
    bytes: Vec<u8>,
    sizes: Vec<Size>,
    answers: Option<bool>,
    /// How often it was given the state instead of what was printed.
    again: usize,
    exited: Option<u32>,
    lost: bool,
}

#[derive(Default)]
struct Pane {
    seen: Mutex<Seen>,
    news: Condvar,
    /// It takes nothing more from the first that it hears.
    hangs: bool,
    go: Mutex<bool>,
    goes: Condvar,
}

impl Pane {
    fn change(&self, with: impl FnOnce(&mut Seen)) {
        with(&mut self.seen.lock().unwrap());
        self.news.notify_all();
    }

    fn until<T>(&self, what: &str, mut is: impl FnMut(&mut Seen) -> Option<T>) -> T {
        let mut found = None;
        let (seen, late) = self.news.wait_timeout_while(self.seen.lock().unwrap(), LIMIT, |s| {
            found = is(s);
            found.is_none()
        }).unwrap();
        assert!(!late.timed_out(), "no {what}; it ends with {:?}", String::from_utf8_lossy(&seen.bytes[seen.bytes.len().saturating_sub(200)..]));
        found.unwrap()
    }

    fn until_text(&self, wanted: &str) {
        self.until(wanted, |s| text(s).contains(wanted).then_some(()));
    }

    fn wake(&self) {
        *self.go.lock().unwrap() = true;
        self.goes.notify_all();
    }
}

fn text(seen: &Seen) -> String {
    let grid = seen.screen.as_ref().unwrap().grid();
    grid.numbers().map(|n| { let line = grid.line(n).unwrap(); line.text(0..grid.size().columns).trim_end().to_string() + "\n" }).collect()
}

fn cells(size: Size) -> ori_vt::grid::Size {
    ori_vt::grid::Size { rows: size.rows.into(), columns: size.columns.into() }
}

fn cell(size: Size) -> (u16, u16) {
    (size.width / size.columns, size.height / size.rows)
}

fn screen(state: &State) -> ori_vt::Terminal {
    let mut screen = ori_vt::Terminal::new(cells(state.size), 10_000);
    screen.resize(cells(state.size), cell(state.size));
    screen.go_on(state.bytes);
    screen
}

struct Hears(Arc<Pane>);

impl Sink for Hears {
    fn output(&mut self, bytes: &[u8]) {
        if self.0.hangs {
            let go = self.0.go.lock().unwrap();
            drop(self.0.goes.wait_while(go, |go| !*go).unwrap());
        }
        self.0.change(|s| {
            let screen = s.screen.as_mut().unwrap();
            screen.advance(bytes);
            screen.take_events();
            screen.take_replies();
            s.bytes.extend(bytes);
        });
    }
    fn exited(&mut self, code: u32) {
        self.0.change(|s| s.exited = Some(code));
    }
    fn lost(&mut self) {
        self.0.change(|s| s.lost = true);
    }
    fn state(&mut self) -> Option<Vec<u8>> {
        Some(self.0.seen.lock().unwrap().screen.as_mut().unwrap().again(10_000))
    }
    fn again(&mut self, state: State) {
        self.0.change(|s| (s.screen, s.again) = (Some(screen(&state)), s.again + 1));
    }
    fn resized(&mut self, size: Size) {
        self.0.change(|s| {
            s.screen.as_mut().unwrap().resize(cells(size), cell(size));
            s.sizes.push(size);
        });
    }
    fn answers(&mut self, on: bool) {
        self.0.change(|s| s.answers = Some(on));
    }
}

type Shell = (Box<dyn Source>, Arc<Pane>);

fn start(daemon: &Daemon, script: &str) -> Shell {
    let pane = Arc::new(Pane::default());
    pane.change(|s| s.screen = Some(ori_vt::Terminal::new(cells(SIZE), 10_000)));
    let spec = Spec { command: ["/bin/sh", "-c", script].map(String::from).into(), ..Spec::default() };
    let hears = Hears(pane.clone());
    (daemon.start(&spec, SIZE, Box::new(|_| Box::new(hears))).unwrap(), pane)
}

fn hear(pane: &Arc<Pane>) -> ori_pty::HearOn {
    let pane = pane.clone();
    Box::new(move |state: State, _: Writer| {
        pane.change(|s| s.screen = Some(screen(&state)));
        Box::new(Hears(pane)) as Box<dyn Sink>
    })
}

fn join_as(daemon: &Daemon, shell: &dyn Source, size: Size, watches: bool, pane: Pane) -> Shell {
    let pane = Arc::new(pane);
    (daemon.join(shell.number().unwrap(), size, watches, hear(&pane)).unwrap(), pane)
}

fn join(daemon: &Daemon, shell: &dyn Source) -> Shell {
    join_as(daemon, shell, SIZE, false, Pane::default())
}

/// No more is on its way than a window may be behind, so that the first gets all of it as it was
/// printed, not the state in its place.
const BLOCK: u32 = 20_000;

#[test]
fn a_flood_loses_no_byte_and_doubles_none_while_windows_come_and_go() {
    let place = Place::new("flood");
    let (one, two) = (place.connect(), place.connect());
    let (shell, pane) = start(&one, &format!("stty -echo; echo go; while read x && [ $x = on ]; do seq 1 {BLOCK}; done"));
    pane.until_text("go");
    pane.change(|s| s.bytes.clear());
    let block = (1..=BLOCK).map(|n| format!("{n}\r\n")).collect::<String>().into_bytes();
    let done = Arc::new(Mutex::new(false));
    let (input, sees, stops, length) = (shell.writer(), pane.clone(), done.clone(), block.len());
    let asks = std::thread::spawn(move || {
        let mut blocks = 0;
        while !*stops.lock().unwrap() {
            blocks += 1;
            input.write("on\n");
            sees.until("a whole block", |s| (s.bytes.len() >= blocks * length).then_some(()));
        }
        input.write("off\n");
        blocks
    });
    for turn in 0..TURNS {
        let more = |bytes: usize| {
            let before = pane.seen.lock().unwrap().bytes.len();
            pane.until("more", |s| (s.bytes.len() > before + bytes).then_some(()));
        };
        let (beside, slow) = join_as(&two, &*shell, SIZE, false, Pane { hangs: turn % 3 > 0, ..Pane::default() });
        more((turn % 4) * 100_000);
        drop(beside);
        slow.wake();
        more((turn % 3) * 70_000);
    }
    *done.lock().unwrap() = true;
    let blocks = asks.join().unwrap();
    assert_eq!(pane.until("end", |s| s.exited), 0);
    let seen = pane.seen.lock().unwrap();
    assert_eq!((seen.bytes.len(), seen.again), (blocks * block.len(), 0));
    for (at, part) in seen.bytes.chunks(block.len()).enumerate() {
        let wrong = part.iter().zip(&block).position(|(a, b)| a != b);
        assert_eq!(wrong, None, "in block {at}: {:?}", wrong.map(|w| String::from_utf8_lossy(&part[w.saturating_sub(40)..part.len().min(w + 40)]).into_owned()));
    }
    drop(seen);
    drop((shell, one, two));
}

#[test]
fn keys_that_are_typed_while_windows_come_and_go_arrive_once_and_in_order() {
    let place = Place::new("keys");
    let (one, two) = (place.connect(), place.connect());
    let (shell, pane) = start(&one, "stty raw -echo; echo go; exec cat");
    pane.until_text("go");
    pane.change(|s| s.bytes.clear());
    let done = Arc::new(Mutex::new(false));
    let (input, sees, stops) = (shell.writer(), pane.clone(), done.clone());
    let types = std::thread::spawn(move || {
        let (mut typed, mut length) = (0, 0);
        while !*stops.lock().unwrap() {
            typed += 1;
            let key = format!("{typed};");
            length += key.len();
            input.write(key);
            if typed % 50 == 0 {
                sees.until("what was typed", |s| (s.bytes.len() + 100_000 > length).then_some(()));
            }
        }
        typed
    });
    for turn in 0..TURNS {
        let more = |what: &str| {
            let before = pane.seen.lock().unwrap().bytes.len();
            pane.until(what, |s| (s.bytes.len() > before).then_some(()));
        };
        let (beside, slow) = join_as(&two, &*shell, SIZE, false, Pane { hangs: turn % 3 > 0, ..Pane::default() });
        more("a key while two show it");
        drop(beside);
        slow.wake();
        more("a key after one has gone");
    }
    *done.lock().unwrap() = true;
    let typed: u32 = types.join().unwrap();
    let wanted = (1..=typed).map(|n| format!("{n};")).collect::<String>();
    // The last key says that all others were on their way before it.
    let last = format!(";{typed};");
    pane.until(&last, |s| s.bytes.ends_with(last.as_bytes()).then_some(()));
    let seen = pane.seen.lock().unwrap();
    let wrong = seen.bytes.iter().zip(wanted.as_bytes()).position(|(a, b)| a != b);
    let near = wrong.map(|w| String::from_utf8_lossy(&seen.bytes[w.saturating_sub(40)..seen.bytes.len().min(w + 40)]).into_owned());
    assert_eq!((near, seen.bytes.len(), seen.again), (None, wanted.len(), 0));
    drop(seen);
    drop((shell, one, two));
}

#[test]
fn both_hold_the_same_after_a_flood_that_the_second_met_within_a_letter() {
    let place = Place::new("same");
    let (one, two) = (place.connect(), place.connect());
    // The first two bytes of three.
    let (shell, pane) = start(&one, r"printf 'a\342\202'; read x; printf '\254b\n'; seq -f 'n%.0f €' 1 90000; printf '\033[31mred'; exec cat");
    pane.until("the letter", |s| s.bytes.ends_with(b"\xe2\x82").then_some(()));
    let (beside, other) = join(&two, &*shell);
    beside.writer().write("\n");
    for p in [&pane, &other] {
        p.until("the end", |s| text(s).ends_with("n90000 €\nred\n").then_some(()));
    }
    let state = |p: &Pane| p.seen.lock().unwrap().screen.as_mut().unwrap().again(10_000);
    assert_eq!(state(&pane), state(&other));
    drop((shell, beside, one, two));
}

#[test]
fn whoever_is_left_has_it_alone_again_when_the_other_window_dies() {
    let place = Place::new("dies");
    let (one, two) = (place.connect(), place.connect());
    let (shell, pane) = start(&one, "exec cat");
    let (beside, other) = join(&two, &*shell);
    shell.writer().write("both\n");
    other.until_text("both\nboth");
    two.cut();
    shell.writer().write("one\n");
    pane.until_text("one\none");
    // And the other way round.
    let three = place.connect();
    let (stays, last) = join(&three, &*shell);
    one.cut();
    // The other was typed in last, so this says that the daemon knows of its end. Until then the
    // shell would go on for it.
    last.until("that it answers", |s| s.answers.filter(|a| *a));
    stays.writer().write("last\n");
    last.until_text("last\nlast");
    std::mem::forget((shell, beside));
    drop((stays, one, two, three));
}

#[test]
fn what_is_typed_in_a_window_that_only_watches_does_not_arrive() {
    let place = Place::new("watch");
    let (one, two) = (place.connect(), place.connect());
    let (shell, pane) = start(&one, "exec cat");
    let (beside, other) = join_as(&two, &*shell, SMALL, true, Pane::default());
    beside.writer().write("not this\n");
    // Its own line is in order, so this is behind that.
    beside.resize(SIZE).unwrap();
    beside.watch(false);
    beside.writer().write("but this\n");
    for p in [&pane, &other] {
        p.until_text("but this\nbut this");
        assert!(!text(&p.seen.lock().unwrap()).contains("not this"));
        assert_eq!(p.seen.lock().unwrap().sizes, []);
    }
    // One that watches ends nothing, and is not left with the terminal.
    beside.watch(true);
    beside.writer().write("nor this\n");
    // The other window speaks on another line, and may be heard first.
    other.until("that it only watches", |s| s.answers.filter(|a| !a));
    drop(shell);
    // It does what else nobody would once it is the only one.
    other.until("that it is alone", |s| s.answers.filter(|a| *a));
    assert_eq!(two.list().unwrap().0.len(), 1);
    drop(beside);
    let left = loop {
        if let Some(left) = two.left().first() {
            break *left;
        }
        std::thread::yield_now();
    };
    let last = Arc::new(Pane::default());
    let taken = two.take(left, hear(&last)).unwrap();
    assert!(!text(&last.seen.lock().unwrap()).contains("nor this"));
    drop((taken, one, two));
}

#[test]
fn what_is_typed_without_being_shown_is_told_to_nobody() {
    let place = Place::new("secret");
    let (one, two) = (place.connect(), place.connect());
    let (shell, pane) = start(&one, "stty -echo; echo password; read x; stty echo; echo thanks; exec cat");
    pane.until_text("password");
    shell.writer().write("hush");
    let (beside, other) = join(&two, &*shell);
    assert_eq!(beside.hides(), Some(true));
    shell.writer().write("hush\n");
    for p in [&pane, &other] {
        p.until_text("thanks");
        let seen = p.seen.lock().unwrap();
        assert!(!text(&seen).contains("hush") && !String::from_utf8_lossy(&seen.bytes).contains("hush"));
    }
    drop((shell, beside, one, two));
}

#[test]
fn the_size_is_that_of_the_window_typed_in_last() {
    let place = Place::new("size");
    let (one, two) = (place.connect(), place.connect());
    let (shell, pane) = start(&one, "while read x; do echo $x $(stty size).; done");
    let (beside, other) = join_as(&two, &*shell, SMALL, false, Pane::default());
    beside.writer().write("a\n");
    for p in [&pane, &other] {
        p.until_text("a 10 40.");
        assert_eq!(p.seen.lock().unwrap().sizes, [SMALL]);
    }
    shell.writer().write("b\n");
    other.until_text("b 24 80.");
    two.count(Counts::Smallest);
    other.until("the small size", |s| (s.sizes.last() == Some(&SMALL)).then_some(()));
    shell.writer().write("c\n");
    pane.until_text("c 10 40.");
    // Alone it has its own again.
    drop(beside);
    pane.until("its own size", |s| (s.sizes.last() == Some(&SIZE)).then_some(()));
    shell.writer().write("d\n");
    pane.until_text("d 24 80.");
    drop((shell, one, two));
}

#[test]
fn all_hear_how_it_ended_and_one_that_has_it_alone_again_does_too() {
    let place = Place::new("ended");
    let (one, two) = (place.connect(), place.connect());
    let (shell, pane) = start(&one, "read x; echo bye; exit 7");
    let (beside, other) = join(&two, &*shell);
    beside.writer().write("\n");
    for p in [&pane, &other] {
        assert_eq!(p.until("end", |s| s.exited), 7);
        assert!(text(&p.seen.lock().unwrap()).contains("bye"));
    }
    drop((shell, beside));
    let (shell, pane) = start(&one, "read x; exit 8");
    drop(join(&two, &*shell));
    shell.writer().write("\n");
    assert_eq!(pane.until("end", |s| s.exited), 8);
    drop((shell, one, two));
}

/// Whoever stops reading waits for the reader, and that one for the end that somebody has to tell.
#[test]
fn how_it_ended_is_heard_if_it_ends_while_it_changes_hands() {
    let place = Place::new("hands");
    let (one, two) = (place.connect(), place.connect());
    // Or the daemon would end with each shell.
    let (stays, _pane) = start(&one, "exec cat");
    for turn in 0..60 {
        let (shell, pane) = start(&one, "read x; exit 9");
        let (beside, _other) = join(&two, &*shell);
        if turn % 2 == 0 {
            // While it goes back to one.
            shell.writer().write("\n");
            drop(beside);
        } else {
            // While it goes from one to two, for the second time.
            drop(beside);
            shell.writer().write("\n");
            let number = shell.number().unwrap();
            let _ = two.join(number, SIZE, false, hear(&Arc::default()));
        }
        assert_eq!(pane.until("end", |s| s.exited), 9, "in turn {turn}");
    }
    drop((stays, one, two));
}

#[test]
fn one_that_nobody_has_is_shown_by_two_and_goes_on_when_both_leave_it() {
    let place = Place::new("left");
    let (one, two) = (place.connect(), place.connect());
    let (shell, pane) = start(&one, "echo first; exec cat");
    pane.until_text("first");
    let number = shell.number().unwrap();
    let state = |p: &Arc<Pane>| p.seen.lock().unwrap().screen.as_mut().unwrap().again(10_000);
    assert!(shell.leave(&mut || state(&pane)));
    let panes = [Arc::new(Pane::default()), Arc::new(Pane::default())];
    let [a, b] = [0, 1].map(|n| [&one, &two][n].join(number, SIZE, false, hear(&panes[n])).unwrap());
    b.writer().write("second\n");
    panes.iter().for_each(|p| p.until_text("first\nsecond\nsecond"));
    assert!(a.leave(&mut || state(&panes[0])) && b.leave(&mut || state(&panes[1])));
    assert_eq!(two.left(), [number], "whoever has left it finds it left");
    let last = Arc::new(Pane::default());
    let taken = two.take(number, hear(&last)).unwrap();
    assert!(text(&last.seen.lock().unwrap()).contains("first\nsecond\nsecond"));
    drop((taken, one, two));
}

/// As a pane that is shown on another machine.
struct Alone(Arc<Pane>);

impl Sink for Alone {
    fn output(&mut self, bytes: &[u8]) {
        Hears(self.0.clone()).output(bytes);
    }
    fn exited(&mut self, _: u32) {}
}

#[test]
fn one_that_cannot_be_shared_stays_where_it_is() {
    let place = Place::new("cannot");
    let (one, two) = (place.connect(), place.connect());
    let pane = Arc::new(Pane::default());
    pane.change(|s| s.screen = Some(ori_vt::Terminal::new(cells(SIZE), 10_000)));
    let spec = Spec { command: ["/bin/sh", "-c", "read x; echo got $x; read x; exit 3"].map(String::from).into(), ..Spec::default() };
    let hears = Alone(pane.clone());
    let shell = one.start(&spec, SIZE, Box::new(|_| Box::new(hears))).unwrap();
    for _ in 0..3 {
        let refused = two.join(shell.number().unwrap(), SIZE, false, hear(&Arc::default()));
        assert!(refused.is_err_and(|e| e.to_string().contains("cannot share it")));
    }
    assert!(two.join(7, SIZE, false, hear(&Arc::default())).is_err_and(|e| e.to_string().contains("no longer exists")));
    shell.writer().write("it\n");
    pane.until_text("got it");
    drop((shell, one, two));
}

#[test]
fn one_window_reads_on_without_the_daemon_and_the_others_hear_that_it_is_lost() {
    let place = Place::new("without");
    let (one, two) = (place.connect(), place.connect());
    let (shell, pane) = start(&one, "echo parent $PPID.; exec cat");
    pane.until_text(".");
    let parent = text(&pane.seen.lock().unwrap()).split_whitespace().nth(1).unwrap().trim_end_matches('.').to_string();
    let (beside, other) = join(&two, &*shell);
    beside.writer().write("both\n");
    pane.until_text("both\nboth");
    assert!(Command::new("kill").args(["-9", &parent]).status().unwrap().success());
    // Until its line has closed, what is typed goes to a daemon that is dead already.
    while beside.number().is_some() || shell.number().is_some() {
        std::thread::yield_now();
    }
    // The first to notice reads on.
    let (reads, shows, lost) = loop {
        match [&pane, &other].map(|p| p.seen.lock().unwrap().lost) {
            [true, true] => panic!("nobody reads on"),
            [true, false] => break (&beside, &other, &pane),
            [false, true] => break (&shell, &pane, &other),
            [false, false] => std::thread::yield_now(),
        }
    };
    reads.writer().write("on\n");
    shows.until_text("on\non");
    assert_eq!(shows.seen.lock().unwrap().answers, Some(true));
    assert!(!text(&lost.seen.lock().unwrap()).contains("on\non"));
    assert_eq!((beside.number(), shell.number()), (None, None));
    std::fs::remove_file(Daemon::socket(&place.0)).unwrap();
    drop((shell, beside, one, two));
}
