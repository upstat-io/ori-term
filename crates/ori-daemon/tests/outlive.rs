//! The daemon as a real process, and windows that are killed.
#![cfg(unix)]

mod ends;

use ori_daemon::Daemon;
use ori_pty::{Host, Question, Sink, Size, Source, Spec, State, Writer};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };
/// A bound on a broken test, not a wait: every receive is woken by an event.
const LIMIT: Duration = Duration::from_secs(60);
/// Tells this program, run as another process, what to be.
const ROLE: &str = "OUTLIVE_ROLE";
const SOCKET: &str = "OUTLIVE_SOCKET";
/// Numbers that the job counts to: more than a terminal holds by itself.
const LAST: u32 = 5000;

/// Not a test by itself: the others start this program again, and this is what runs then.
#[test]
fn another_process() {
    let (Some(role), Some(socket)) = (std::env::var_os(ROLE), std::env::var_os(SOCKET)) else { return };
    let socket = PathBuf::from(socket);
    if role == "daemon" {
        // What runs one test at a time has begun a line with its name, and the word needs its own.
        println!();
        ori_daemon::run(&socket).unwrap();
    } else if role == "prompt" {
        let daemon = Daemon::connect(&socket, || again("daemon", &socket)).unwrap();
        let told = socket.with_file_name("told");
        // It looks for itself: a shell can drop a signal that comes while it still acts on the last.
        let script = format!(r#"echo first; while :; do s=$(stty size); [ "$s" = "$o" ] || {{ o=$s; echo "$s" >> "{0}"; echo at $s; }}; done"#, told.display());
        let _shell = daemon.start(&shell(&script), SIZE, Box::new(move |_| Box::new(Once(socket.with_file_name("seen"))))).unwrap();
        loop {
            std::thread::park();
        }
    } else {
        // Reads a little of a job, and then nothing more until it is killed.
        let daemon = Daemon::connect(&socket, || again("daemon", &socket)).unwrap();
        let job = format!("i=0; while [ $i -lt {LAST} ]; do i=$((i+1)); echo n$i; done; echo end; exec cat");
        let _shell = daemon.start(&shell(&job), SIZE, Box::new(move |_| Box::new(Once(socket.with_file_name("seen"))))).unwrap();
        loop {
            std::thread::park();
        }
    }
}

/// Writes down the first that it hears and takes no more.
struct Once(PathBuf);

impl Sink for Once {
    fn output(&mut self, bytes: &[u8]) {
        std::fs::write(&self.0, bytes).unwrap();
        println!("seen");
        loop {
            std::thread::park();
        }
    }
    fn exited(&mut self, _: u32) {}
}

fn again(role: &str, socket: &Path) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "another_process", "--nocapture"]).env(ROLE, role).env(SOCKET, socket);
    command
}

/// A folder that goes with the test.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        // Not by its real path, which can be longer, and that of a socket has to be short.
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
        let all = checkout.join(".local/test");
        std::fs::create_dir_all(&all).unwrap();
        Self(all.join(format!("d{}-{name}", std::process::id())))
    }

    fn socket(&self) -> PathBuf {
        Daemon::socket(&self.0)
    }

    fn connect(&self) -> Daemon {
        let socket = self.socket();
        Daemon::connect(&socket, || again("daemon", &socket)).unwrap()
    }

    /// Whether the daemon has gone. It takes its socket away as the last thing it does.
    fn until_over(&self) {
        while self.socket().exists() {
            std::thread::yield_now();
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if std::thread::panicking() {
            ends::end_all(self.socket());
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

fn start(host: &dyn Host, spec: &Spec) -> (Box<dyn Source>, Receiver<Got>) {
    let (sender, receiver) = channel();
    (host.start(spec, SIZE, Box::new(|_| Box::new(Forward(sender)))).unwrap(), receiver)
}

fn until(receiver: &Receiver<Got>, seen: &mut String, wanted: &str) {
    while !seen.contains(wanted) {
        match receiver.recv_timeout(LIMIT).unwrap_or_else(|why| panic!("{why} before {wanted:?}; saw {seen:?}")) {
            Got::Output(bytes) => seen.push_str(&String::from_utf8_lossy(&bytes)),
            Got::Exited(code) => panic!("exited with {code} before {wanted:?}; saw {seen:?}"),
        }
    }
}

/// Waits until a process has gone, and whoever started it knows.
fn until_ended(id: &str) {
    while Command::new("kill").args(["-0", id]).stderr(Stdio::null()).status().unwrap().success() {
        std::thread::yield_now();
    }
}

fn numbers(text: &str) -> Vec<u32> {
    text.split_whitespace().filter_map(|word| word.trim_start_matches(|c: char| c != 'n').strip_prefix('n')?.parse().ok()).collect()
}

/// Takes up the one shell there is, once the daemon has seen that its window is gone.
fn take_up(daemon: &Daemon) -> (Box<dyn Source>, Vec<u8>, Receiver<Got>) {
    let shell = loop {
        let (shells, _) = daemon.list().unwrap();
        assert_eq!(shells.len(), 1);
        if !shells[0].held {
            break shells[0].shell;
        }
        std::thread::yield_now();
    };
    let (sender, receiver) = channel();
    let (tell, told) = channel();
    let hear = move |state: State, _: Writer| {
        tell.send((state.bytes.to_vec(), state.size)).unwrap();
        Box::new(Forward(sender)) as Box<dyn Sink>
    };
    let kept = daemon.take(shell.0, Box::new(hear)).unwrap();
    let (before, size) = told.recv().unwrap();
    assert_eq!(size, SIZE);
    (kept, before, receiver)
}

/// Two sizes told at once are one signal, after which a shell finds the size it knew and draws
/// nothing. So there has to be time between them, in which nobody waits for it.
#[test]
fn a_prompt_shows_again_after_its_window_was_killed() {
    let place = Place::new("prompt");
    let mut window = again("prompt", &place.socket()).stdout(Stdio::piped()).spawn().unwrap();
    let said = std::io::BufRead::lines(std::io::BufReader::new(window.stdout.take().unwrap()));
    assert!(said.map_while(Result::ok).any(|line| line.ends_with("seen")));
    window.kill().unwrap();
    window.wait().unwrap();

    // It hears of another size while no window is there.
    let told = place.0.join("told");
    let begun = std::time::Instant::now();
    while !std::fs::read_to_string(&told).unwrap_or_default().ends_with("25 80\n") {
        assert!(begun.elapsed() < LIMIT, "it was told {:?}", std::fs::read_to_string(&told));
        std::thread::yield_now();
    }
    let daemon = place.connect();
    let (kept, _, heard) = take_up(&daemon);
    until(&heard, &mut String::new(), "at 24 80");
    drop((kept, daemon));
}

#[test]
fn a_job_goes_on_when_its_window_is_killed_and_no_number_is_missing() {
    let place = Place::new("kill");
    let mut window = again("window", &place.socket()).stdout(Stdio::piped()).spawn().unwrap();
    let said = std::io::BufRead::lines(std::io::BufReader::new(window.stdout.take().unwrap()));
    assert!(said.map_while(Result::ok).any(|line| line.ends_with("seen")));
    window.kill().unwrap();
    window.wait().unwrap();

    let daemon = place.connect();
    let (kept, before, heard) = take_up(&daemon);
    // Goes on in a terminal, as a window does.
    let mut screen = ori_vt::Terminal::new(ori_vt::grid::Size { rows: 24, columns: 80 }, 10_000);
    screen.go_on(&before);
    let text = |screen: &ori_vt::Terminal| screen.grid().numbers().map(|n| screen.grid().line(n).unwrap().text(0..80) + "\n").collect::<String>();
    let on = |screen: &mut ori_vt::Terminal, wanted: &str| {
        while !text(screen).contains(wanted) {
            match heard.recv_timeout(LIMIT).unwrap() {
                Got::Output(bytes) => screen.advance(&bytes),
                Got::Exited(code) => panic!("exited with {code} before {wanted:?}"),
            }
        }
    };
    on(&mut screen, "end");
    // What the window had read is lost with it, up to the middle of a number.
    let seen = std::fs::read_to_string(place.0.join("seen")).unwrap();
    let first = seen.replace("\r\n", "\n");
    // The rest begins where that stops, on a line of its own.
    let (seen, text) = (seen.len(), first + &text(&screen));
    let all = numbers(&text);
    if let Some(at) = (1..=LAST).zip(&all).position(|(wanted, got)| wanted != *got) {
        let from = text.find(&format!("n{}", at.saturating_sub(2))).unwrap_or_default();
        panic!("number {} is not there; the window had {seen} bytes: {:?}", at + 1, &text[from..text.len().min(from + 80)]);
    }
    assert_eq!(all.len(), LAST as usize);

    // It is a shell like any other again.
    kept.writer().write("typed\n");
    on(&mut screen, "typed");
    drop((kept, daemon));
    place.until_over();
}

#[test]
fn a_shell_of_the_daemon_says_whether_a_line_is_read_without_echo() {
    let place = Place::new("hides");
    let daemon = place.connect();
    let (running, heard) = start(&daemon, &shell("echo open; read a; stty -echo; echo password; read a; stty echo; echo again; read a"));
    let mut seen = String::new();
    for (said, hidden) in [("open", Some(false)), ("password", Some(true)), ("again", Some(false))] {
        until(&heard, &mut seen, said);
        assert_eq!(running.hides(), hidden, "{said}");
        assert_eq!(running.running_within(&Question::within(LIMIT)), Ok(running.running()));
        running.writer().write("\n");
    }
    drop((running, daemon));
    place.until_over();
}

#[test]
fn how_a_shell_ended_is_told_and_the_daemon_goes_with_the_last() {
    let place = Place::new("end");
    let daemon = place.connect();
    let (one, heard) = start(&daemon, &shell("exit 7"));
    assert_eq!(heard.recv_timeout(LIMIT).unwrap(), Got::Exited(7));
    let (two, _heard) = start(&daemon, &shell("exec cat"));
    assert_eq!(daemon.list().unwrap().0.iter().map(|s| s.held).collect::<Vec<_>>(), [true]);
    drop((one, two));
    assert_eq!(daemon.list().unwrap().0, []);
    drop(daemon);
    place.until_over();
}

/// All files under a folder, with who may do what to them and what is in them.
fn files(folder: &Path) -> Vec<(PathBuf, u32, Vec<u8>)> {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    let mut all = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let meta = entry.metadata().unwrap();
        if meta.is_dir() {
            all.extend(files(&entry.path()));
        } else {
            let holds = if meta.file_type().is_socket() { Vec::new() } else { std::fs::read(entry.path()).unwrap() };
            all.push((entry.path(), meta.permissions().mode(), holds));
        }
    }
    all
}

/// Another machine has the daemon for whoever came over a line, who must find no trace of others.
#[test]
fn a_daemon_that_was_reached_over_a_line_leaves_nothing_of_what_was_typed_or_shown() {
    use std::os::unix::fs::PermissionsExt;
    let place = Place::new("trace");
    let daemon = place.connect();
    let ((orders, asks), (hears, news)) = (std::io::pipe().unwrap(), std::io::pipe().unwrap());
    let relaying = std::thread::spawn(move || ori_daemon::far::relay(&daemon, orders, news));
    let far = ori_daemon::far::Far::over(hears, asks, |_| {}).unwrap();
    far.keep("a title of theirs");
    let (running, heard) = start(&far, &shell("echo sh\"\"own; read x; echo got $x; exec cat"));
    let mut seen = String::new();
    until(&heard, &mut seen, "shown");
    running.writer().write("typed\n");
    until(&heard, &mut seen, "got typed");
    let check = |when: &str| {
        assert_eq!(std::fs::metadata(&place.0).unwrap().permissions().mode() & 0o077, 0, "{when}: others can enter");
        for (path, mode, holds) in files(&place.0) {
            assert!(holds.is_empty(), "{when}: {} ({mode:o}) holds {:?}", path.display(), String::from_utf8_lossy(&holds));
        }
    };
    check("while it runs");
    drop((running, far));
    let _ = relaying.join();
    place.until_over();
    check("after the last shell");
}

#[test]
fn a_shell_has_the_folder_and_the_variables_of_its_window() {
    let place = Place::new("room");
    let socket = place.socket();
    let daemon = Daemon::connect(&socket, || {
        let mut command = again("daemon", &socket);
        command.env("MARK", "of the daemon").env_remove("PATH").current_dir("/usr");
        command
    })
    .unwrap();
    // Quoted, or the brackets stand for any file whose name is one of the letters.
    let mut spec = shell(r#"echo "[${MARK-none}] [$ADDED] [$PWD] [${PATH+ours}]"; exec cat"#);
    // Some systems have a link in the place of `/etc`, and a shell says where it leads.
    spec.directory = Some("/dev".into());
    spec.environment = [("ADDED".into(), Some("yes".into()))].into();
    let (running, heard) = start(&daemon, &spec);
    until(&heard, &mut String::new(), "[none] [yes] [/dev] [ours]");
    // Those of another start take the place of the window's, but for what names its terminal.
    let given = [("KITTY_WINDOW_ID", "1"), ("TMUX", "/x,1,0"), ("TERM_PROGRAM", "WezTerm"), ("TERM", "dumb"), ("THEIRS", "yes")];
    let inherited = ori_pty::Inherited(given.map(|(name, value)| (name.into(), value.into())).into());
    let spec = Spec { inherited: Some(std::sync::Arc::new(inherited)), ..shell(r#"echo "[${KITTY_WINDOW_ID-none}] [${TMUX-none}] [$TERM_PROGRAM] [$TERM] [$THEIRS] [${CARGO_PKG_NAME-none}]"; exec cat"#) };
    let (other, heard) = start(&daemon, &spec);
    until(&heard, &mut String::new(), "[none] [none] [ori-term] [xterm-256color] [yes] [none]");
    drop((running, other, daemon));
    place.until_over();
}

#[test]
fn shells_live_on_without_the_daemon() {
    let place = Place::new("lost");
    let daemon = place.connect();
    let (running, heard) = start(&daemon, &shell("echo parent $PPID.; exec cat"));
    let mut seen = String::new();
    until(&heard, &mut seen, ".");
    let parent = &seen.split_whitespace().nth(1).unwrap().trim_end_matches('.').to_string();
    assert!(Command::new("kill").args(["-9", parent]).status().unwrap().success());
    // It may answer for a moment after that.
    until_ended(parent);
    running.writer().write("still here\n");
    until(&heard, &mut seen, "still here");
    // And nobody waits for a daemon that is gone.
    assert!(daemon.list().is_err());
    // The next window has another.
    let next = place.connect();
    assert_eq!(next.list().unwrap().0, []);
    drop(next);
    place.until_over();
}

#[test]
fn a_folder_that_others_can_enter_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let place = Place::new("open");
    drop(place.connect());
    place.until_over();
    let folder = place.socket().parent().unwrap().to_path_buf();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o750)).unwrap();
    assert!(Daemon::connect(&place.socket(), || unreachable!()).is_err());
}

#[test]
fn a_daemon_whose_socket_was_taken_away_still_ends() {
    let place = Place::new("socket");
    let daemon = place.connect();
    let (running, heard) = start(&daemon, &shell("echo parent $PPID.; exec cat"));
    let mut seen = String::new();
    until(&heard, &mut seen, ".");
    let id = seen.split_whitespace().nth(1).unwrap().trim_end_matches('.').to_string();
    std::fs::remove_file(place.socket()).unwrap();
    drop((running, daemon));
    until_ended(&id);
}

#[test]
fn the_windows_are_kept_as_they_were_and_nobody_takes_what_another_has() {
    let place = Place::new("keep");
    let (one, two) = (place.connect(), place.connect());
    one.keep("two tabs");
    let (running, _heard) = start(&one, &shell("exec cat"));
    let (shells, kept) = two.list().unwrap();
    assert_eq!((kept, two.left()), (vec![], vec![]));
    let refused = two.take(shells[0].shell.0, Box::new(|_, _| unreachable!()));
    assert!(refused.is_err_and(|e| e.to_string().contains("another window")));
    // What it kept is for others once it is gone, and for as long as something of it runs.
    one.cut();
    std::mem::forget(running);
    while two.left().is_empty() {
        std::thread::yield_now();
    }
    assert_eq!(two.kept(), ["two tabs"]);
    let (running, ..) = take_up(&two);
    assert_eq!((two.kept(), running.number()), (vec![], Some(shells[0].shell.0)));
    drop((running, one, two));
    place.until_over();
}

#[test]
fn a_window_that_is_left_is_known_while_the_one_who_left_it_goes_on() {
    let place = Place::new("down");
    let daemon = place.connect();
    daemon.keep("what is open");
    let (first, _heard) = start(&daemon, &shell("exec cat"));
    let (second, _heard) = start(&daemon, &shell("exec cat"));
    let (stays, _heard) = start(&daemon, &shell("exec cat"));
    let numbers = [first.number().unwrap(), second.number().unwrap()];
    assert!(first.leave(&mut || b"one".to_vec()) && second.leave(&mut || b"two".to_vec()));
    // One that is still held is nobody's to give away.
    daemon.set_down("a window", &[numbers[0], numbers[1], stays.number().unwrap()]);
    let mut left = daemon.left();
    left.sort_unstable();
    assert_eq!((left, daemon.kept()), (numbers.to_vec(), vec!["a window".to_string()]));
    let take = |n: u64| daemon.take(n, Box::new(|_, _| Box::new(Forget))).unwrap();
    let first = take(numbers[0]);
    assert_eq!(daemon.kept(), ["a window"]);
    let second = take(numbers[1]);
    assert_eq!((daemon.left(), daemon.kept()), (vec![], vec![]));
    drop((first, second, stays, daemon));
    place.until_over();
}

struct Forget;

impl Sink for Forget {
    fn output(&mut self, _: &[u8]) {}
    fn exited(&mut self, _: u32) {}
}

#[test]
fn a_shell_that_is_left_is_the_same_when_it_is_taken_up_again() {
    let place = Place::new("leave");
    let daemon = place.connect();
    // Ends within a letter, whose rest comes when it is asked for.
    let script = r"stty -echo; printf '\033[?2004h\033[1;31mred \303'; read x; printf '\251.\033[?2004l'; exec cat";
    let (running, heard) = start(&daemon, &shell(script));
    let mut screen = ori_vt::Terminal::new(ori_vt::grid::Size { rows: 24, columns: 80 }, 100);
    let mut came = Vec::new();
    while !came.ends_with(b"\xc3") {
        let Got::Output(bytes) = heard.recv_timeout(LIMIT).unwrap() else { panic!() };
        screen.advance(&bytes);
        came.extend(bytes);
    }
    assert!(running.leave(&mut || screen.again(100)));

    let (kept, before, heard) = take_up(&daemon);
    let mut next = ori_vt::Terminal::new(screen.grid().size(), 100);
    next.go_on(&before);
    assert!(next.mode(ori_vt::mode::Mode::BracketedPaste));
    kept.writer().write("\n");
    while !next.grid().row(0).text(0..80).contains('.') {
        let Got::Output(bytes) = heard.recv_timeout(LIMIT).unwrap() else { panic!() };
        next.advance(&bytes);
    }
    assert_eq!(next.grid().row(0).text(0..80), "red é.");
    drop((kept, daemon));
    place.until_over();
}

#[test]
fn how_a_terminal_was_set_is_known_after_its_window_died() {
    let place = Place::new("note");
    let (one, two) = (place.connect(), place.connect());
    let (running, _heard) = start(&one, &shell("stty -echo; exec cat"));
    let mut screen = ori_vt::Terminal::new(ori_vt::grid::Size { rows: 24, columns: 80 }, 100);
    screen.advance(b"secret\x1b[?1049h\x1b[?1002h\x1b[>1u\x1b[>4;2m\x1b[6 q\x1b]2;a title\x07\x1b]11;#102030\x07");
    running.note(&screen.manner());
    // As if it died: nothing is said, and the connection ends.
    one.cut();
    std::mem::forget(running);
    let (kept, before, _heard) = take_up(&two);
    let mut next = ori_vt::Terminal::new(screen.grid().size(), 100);
    next.go_on(&before);
    assert!(next.is_alternate() && next.mode(ori_vt::mode::Mode::MouseButton) && next.keyboard_flags() == 1);
    assert_eq!((next.modify_other_keys(), next.cursor_shape(), next.title()), (screen.modify_other_keys(), ori_vt::terminal::CursorShape::Bar, "a title"));
    assert_eq!(next.manner_key(), screen.manner_key());
    assert!(!String::from_utf8_lossy(&before).contains("secret"));
    drop((kept, one, two));
    place.until_over();
}
