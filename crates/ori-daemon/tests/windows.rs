//! The daemon of Windows as a real process, and windows that are killed.
#![cfg(windows)]

mod ends;

use ori_daemon::Daemon;
use ori_pty::windows::pipe;
use ori_pty::{Clears, Host, Sink, Size, Source, Spec, State, Writer};
use std::io::Write;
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
const LAST: u32 = 5000;
/// Holds the process number of each daemon there was.
const NUMBERS: &str = "numbers";

/// Not a test by itself: the others start this program again, and this is what runs then.
#[test]
fn another_process() {
    let (Some(role), Some(socket)) = (std::env::var_os(ROLE), std::env::var_os(SOCKET)) else { return };
    let socket = PathBuf::from(socket);
    if role == "daemon" {
        let mut all = std::fs::OpenOptions::new().create(true).append(true).open(socket.with_file_name(NUMBERS)).unwrap();
        writeln!(all, "{}", std::process::id()).unwrap();
        drop(all);
        // What runs one test at a time has begun a line with its name, and the word needs its own.
        println!();
        ori_daemon::run(&socket).unwrap();
    } else if role == "filling" {
        fill();
    } else {
        // Reads a little of a job, and then nothing more until it is killed.
        let daemon = Daemon::connect(&socket, || again("daemon", &socket)).unwrap();
        let (job, enough) = match role.to_str() {
            Some("quiet") => ("echo on show& set /p x=".to_string(), "on show"),
            Some("fills") => (String::new(), "drawn at 24"),
            _ => (format!("(for /L %i in (1,1,{LAST}) do @echo n%i.)& echo end& more"), "n50."),
        };
        let seen = socket.with_file_name("seen");
        let (told, enough_seen) = channel();
        daemon.keep("two tabs");
        let mut spec = cmd(&job);
        match role.to_str() {
            Some("quiet") => spec.systems_console = true,
            Some("fills") => {
                let own = std::env::current_exe().unwrap().to_string_lossy().into_owned();
                spec.command = [&own, "--exact", "another_process", "--nocapture"].map(String::from).into();
                spec.environment = [(ROLE.into(), Some("filling".into()))].into();
            }
            _ => {}
        }
        let shell = daemon.start(&spec, SIZE, Box::new(move |writer| Box::new(Once { seen, enough, all: Vec::new(), writer, told }))).unwrap();
        let mut set = screen(&[]);
        set.advance(b"\x1b[?1002h\x1b[>1u");
        shell.note(&set.manner());
        enough_seen.recv().unwrap();
        println!("seen");
        loop {
            std::thread::park();
        }
    }
}

/// A program that fills the screen, and draws it whenever its console says that it has another size.
fn fill() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> *mut std::ffi::c_void;
        fn SetConsoleMode(console: *mut std::ffi::c_void, mode: u32) -> i32;
        fn ReadConsoleInputW(console: *mut std::ffi::c_void, records: *mut [u16; 10], room: u32, read: *mut u32) -> i32;
    }
    const INPUT: u32 = -10_i32 as u32;
    const TELL_OF_SIZES: u32 = 8;
    const SIZE: u16 = 4;
    // SAFETY: the console is there for as long as this runs. A record has 20 bytes, and there is
    // room for the one.
    unsafe {
        let from = GetStdHandle(INPUT);
        assert_ne!(SetConsoleMode(from, TELL_OF_SIZES), 0);
        println!("drawn at 24");
        let (mut record, mut read) = ([0; 10], 0);
        while ReadConsoleInputW(from, &mut record, 1, &mut read) != 0 {
            // What it is, and for a size the columns and rows.
            if let [SIZE, _, _, rows, ..] = record {
                println!("drawn again at {rows}");
            }
        }
    }
}

/// Writes down what it hears until there is enough of it, and takes no more.
struct Once {
    seen: PathBuf,
    enough: &'static str,
    all: Vec<u8>,
    writer: Writer,
    told: Sender<()>,
}

impl Sink for Once {
    fn output(&mut self, bytes: &[u8]) {
        greet(bytes, &self.writer);
        self.all.extend(bytes);
        if !String::from_utf8_lossy(&self.all).contains(self.enough) {
            return;
        }
        std::fs::write(&self.seen, &self.all).unwrap();
        self.told.send(()).unwrap();
        loop {
            std::thread::park();
        }
    }
    fn exited(&mut self, _: u32) {}
}

/// The console begins with asking where the cursor is and, if it is the newer one, what this is.
/// It waits for that.
fn greet(bytes: &[u8], writer: &Writer) {
    for (asked, answer) in [(&b"\x1b[6n"[..], &b"\x1b[1;1R"[..]), (b"\x1b[c", b"\x1b[?62c")] {
        if bytes.windows(asked.len()).any(|w| w == asked) {
            writer.answer(answer.to_vec());
        }
    }
}

fn again(role: &str, socket: &Path) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "another_process", "--nocapture"]).env(ROLE, role).env(SOCKET, socket);
    command
}

/// Whether the newer console lies beside this program. Its files are not among the sources, so
/// whoever only has those has none. With `ORI_TEST_NEWER_CONSOLE` set it has to be there.
fn has_newer_console() -> bool {
    let there = std::env::current_exe().unwrap().with_file_name("console").is_dir();
    if !there {
        assert!(std::env::var_os("ORI_TEST_NEWER_CONSOLE").is_none(), "the newer console does not lie beside this program");
        // Straight to it, or it is only shown where a test fails.
        let _ = writeln!(std::io::stderr(), "no newer console beside this program; only that of the system is tried");
    }
    there
}

/// A folder that goes with the test, beside this program, as it runs where nothing else of the
/// project is.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let folder = std::env::current_exe().unwrap().with_file_name(format!("d{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn socket(&self) -> PathBuf {
        Daemon::socket(&self.0)
    }

    fn connect(&self) -> Daemon {
        let socket = self.socket();
        Daemon::connect(&socket, || again("daemon", &socket)).unwrap()
    }

    /// A window that shows a program, and is killed in the middle of it.
    fn killed(&self, role: &str) {
        let mut window = again(role, &self.socket()).stdout(Stdio::piped()).spawn().unwrap();
        let said = std::io::BufRead::lines(std::io::BufReader::new(window.stdout.take().unwrap()));
        assert!(said.map_while(Result::ok).any(|line| line.ends_with("seen")));
        window.kill().unwrap();
        window.wait().unwrap();
    }

    fn until_over(&self) {
        let address = Daemon::address(&self.socket()).unwrap();
        while pipe::is_there(&address) {
            std::thread::yield_now();
        }
        self.nothing_is_left();
    }

    /// Neither a daemon nor a console or a program that it began.
    fn nothing_is_left(&self) {
        let numbers = std::fs::read_to_string(self.0.join(NUMBERS)).unwrap();
        assert!(numbers.lines().count() > 0);
        for number in numbers.lines() {
            // It waits for the end of each, and names what does not end.
            let script = format!(
                "$all = @(Get-CimInstance Win32_Process | Where-Object {{ $_.ProcessId -eq {number} -or $_.ParentProcessId -eq {number} }}); \
                 foreach ($one in $all) {{ $p = Get-Process -Id $one.ProcessId -ErrorAction SilentlyContinue; if ($p -and -not $p.WaitForExit(60000)) {{ \
                 '{{0}} of {{1}}: {{2}}' -f $one.ProcessId, $one.ParentProcessId, $one.CommandLine; $p.Threads | ForEach-Object {{ '{{0}} {{1}}' -f $_.ThreadState, $_.WaitReason }} }} }}; 'looked'"
            );
            let told = Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &script]).stdin(Stdio::null()).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&told.stdout).trim(), "looked", "{}", String::from_utf8_lossy(&told.stderr));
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

struct Forward(Sender<Got>, Writer);

impl Sink for Forward {
    fn output(&mut self, bytes: &[u8]) {
        greet(bytes, &self.1);
        let _ = self.0.send(Got::Output(bytes.into()));
    }
    fn exited(&mut self, code: u32) {
        let _ = self.0.send(Got::Exited(code));
    }
}

fn cmd(line: &str) -> Spec {
    Spec { command: ["cmd.exe", "/d", "/q", "/c", line].map(String::from).into(), ..Spec::default() }
}

fn start(host: &dyn Host, spec: &Spec) -> (Box<dyn Source>, Receiver<Got>) {
    let (sender, receiver) = channel();
    (host.start(spec, SIZE, Box::new(|writer| Box::new(Forward(sender, writer)))).unwrap(), receiver)
}

fn until(receiver: &Receiver<Got>, seen: &mut String, wanted: &str) {
    while !seen.contains(wanted) {
        match receiver.recv_timeout(LIMIT).unwrap() {
            Got::Output(bytes) => seen.push_str(&String::from_utf8_lossy(&bytes)),
            Got::Exited(code) => panic!("exited with {code} before {wanted:?}; saw {seen:?}"),
        }
    }
}

fn finish(receiver: &Receiver<Got>) -> (String, u32) {
    let mut seen = String::new();
    loop {
        match receiver.recv_timeout(LIMIT).unwrap() {
            Got::Output(bytes) => seen.push_str(&String::from_utf8_lossy(&bytes)),
            Got::Exited(code) => return (seen, code),
        }
    }
}

fn numbers(text: &str) -> Vec<u32> {
    text.split('n').filter_map(|part| part.split_once('.')?.0.parse().ok()).collect()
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
    let hear = move |state: State, writer: Writer| {
        tell.send((state.bytes.to_vec(), state.size)).unwrap();
        Box::new(Forward(sender, writer)) as Box<dyn Sink>
    };
    let kept = daemon.take(shell.0, Box::new(hear)).unwrap();
    let (before, size) = told.recv().unwrap();
    assert_eq!(size, SIZE);
    (kept, before, receiver)
}

fn screen(state: &[u8]) -> ori_vt::Terminal {
    let mut screen = ori_vt::Terminal::new(ori_vt::grid::Size { rows: 24, columns: 80 }, 10_000);
    screen.go_on(state);
    screen
}

fn text(screen: &ori_vt::Terminal) -> String {
    screen.grid().numbers().map(|n| screen.grid().line(n).unwrap().text(0..80).trim_end().to_string() + "\n").collect()
}

fn until_shown(screen: &mut ori_vt::Terminal, heard: &Receiver<Got>, wanted: &str) {
    while !text(screen).contains(wanted) {
        match heard.recv_timeout(LIMIT).unwrap() {
            Got::Output(bytes) => screen.advance(&bytes),
            Got::Exited(code) => panic!("exited with {code} before {wanted:?}"),
        }
    }
}

#[test]
fn a_job_goes_on_when_its_window_is_killed_and_no_number_is_missing() {
    let place = Place::new("kill");
    place.killed("window");
    let daemon = place.connect();
    let (kept, before, heard) = take_up(&daemon);
    let mut screen = screen(&before);
    until_shown(&mut screen, &heard, "end");
    let seen = std::fs::read_to_string(place.0.join("seen")).unwrap();
    let (first, then) = (numbers(&seen), numbers(&text(&screen)));
    // The console may show again what was on its screen, so numbers can come twice, but none is
    // left out, and what the window had goes over into what came after without a gap.
    let missing: Vec<_> = (1..=LAST).filter(|n| !first.contains(n) && !then.contains(n)).collect();
    // The one in the middle of which the window died is in neither whole.
    assert!(missing.len() <= 1 && missing.iter().all(|n| *n == first.last().unwrap() + 1), "missing {missing:?}, the window had up to {:?}", first.last());
    assert!(then.is_sorted_by(|a, b| a < b), "{then:?}");

    // It is a program like any other again.
    kept.writer().write("typed\r");
    until_shown(&mut screen, &heard, "typed");
    drop((kept, daemon));
    place.until_over();
}

#[test]
fn how_a_shell_ended_is_told_and_the_daemon_goes_with_the_last() {
    let place = Place::new("end");
    let daemon = place.connect();
    // The last that it says comes before that, however quickly it ends.
    for code in [7, 0, 3, 250] {
        let (_one, heard) = start(&daemon, &cmd(&format!("echo last words& exit {code}")));
        let (seen, ended) = finish(&heard);
        assert!(seen.contains("last words"), "{seen:?}");
        assert_eq!(ended, code);
    }
    for systems_console in [true, false].into_iter().filter(|systems| *systems || has_newer_console()) {
        let (one, _heard) = start(&daemon, &Spec { systems_console, ..cmd("more") });
        assert_eq!(one.redraws(), systems_console, "the window is not told which console it is");
    }
    let (two, _heard) = start(&daemon, &cmd("more"));
    assert_eq!(daemon.list().unwrap().0.iter().map(|s| s.held).collect::<Vec<_>>(), [true]);
    drop(two);
    assert_eq!(daemon.list().unwrap().0, []);
    drop(daemon);
    place.until_over();
}

#[test]
fn a_shell_has_the_folder_and_the_variables_of_its_window() {
    let place = Place::new("room");
    let socket = place.socket();
    let daemon = Daemon::connect(&socket, || {
        let mut command = again("daemon", &socket);
        command.env("MARK", "of the daemon").env_remove("PATH").current_dir(r"C:\Windows");
        command
    })
    .unwrap();
    let mut spec = cmd("echo [%MARK%] [%ADDED%] [%CD%]& if defined PATH echo ours");
    spec.directory = Some(r"C:\Windows\System32".into());
    spec.environment = [("ADDED".into(), Some("yes".into()))].into();
    let (running, heard) = start(&daemon, &spec);
    let (seen, _) = finish(&heard);
    assert!(seen.contains(r"[%MARK%] [yes] [C:\Windows\System32]") && seen.contains("ours"), "{seen:?}");
    drop((running, daemon));
    place.until_over();
}

#[test]
fn a_shell_is_told_of_a_new_size_by_way_of_the_daemon() {
    let place = Place::new("size");
    let daemon = place.connect();
    let (running, heard) = start(&daemon, &cmd("echo ready& set /p x=& mode con"));
    until(&heard, &mut String::new(), "ready");
    running.resize(Size { rows: 30, columns: 101, ..SIZE }).unwrap();
    running.writer().write("\r");
    let (seen, _) = finish(&heard);
    assert!(seen.contains("101"), "{seen:?}");
    drop((running, daemon));
    place.until_over();
}

#[test]
fn a_shell_that_is_left_is_the_same_when_it_is_taken_up_again() {
    let place = Place::new("leave");
    let daemon = place.connect();
    let (running, heard) = start(&daemon, &cmd("echo first& set /p x=& echo second& set /p x="));
    let mut shown = screen(&[]);
    until_shown(&mut shown, &heard, "first");
    assert!(running.leave(&mut || shown.again(100)));
    let (kept, before, heard) = take_up(&daemon);
    let mut next = screen(&before);
    assert!(text(&next).contains("first"));
    kept.writer().write("\r");
    until_shown(&mut next, &heard, "second");
    drop((kept, daemon));
    place.until_over();
}

#[test]
fn a_shell_that_is_left_while_it_prints_has_each_line_once() {
    let place = Place::new("flood");
    let daemon = place.connect();
    let (running, heard) = start(&daemon, &cmd(&format!("(for /L %i in (1,1,{LAST}) do @echo n%i.)& echo end& set /p x=")));
    let mut shown = screen(&[]);
    until_shown(&mut shown, &heard, "n50.");
    let left = running.leave(&mut || {
        // What was read until now and is still on its way here.
        for got in heard.try_iter() {
            let Got::Output(bytes) = got else { panic!("{got:?}") };
            shown.advance(&bytes);
        }
        shown.again(10_000)
    });
    assert!(left);
    let (kept, before, heard) = take_up(&daemon);
    let mut next = screen(&before);
    until_shown(&mut next, &heard, "end");
    assert_eq!(numbers(&text(&next)), (1..=LAST).collect::<Vec<_>>());
    drop((kept, daemon));
    place.until_over();
}

#[test]
fn how_a_terminal_was_set_and_what_it_showed_is_known_after_its_window_died() {
    let place = Place::new("note");
    // The daemon is there before, so that what was kept can be asked for.
    let daemon = place.connect();
    place.killed("quiet");
    while daemon.left().is_empty() {
        std::thread::yield_now();
    }
    assert_eq!(daemon.kept(), ["two tabs"]);
    let (kept, before, heard) = take_up(&daemon);
    let mut next = screen(&before);
    assert!(next.mode(ori_vt::mode::Mode::MouseButton) && next.keyboard_flags() == 1);
    // The console has it still, and shows it once more.
    until_shown(&mut next, &heard, "on show");
    drop((kept, daemon));
    place.until_over();
}

/// The newer console draws nothing by itself, so the program is told of a size, as elsewhere.
#[test]
fn a_program_that_fills_the_screen_draws_it_for_the_next_window() {
    if !has_newer_console() {
        return;
    }
    let place = Place::new("fills");
    let daemon = place.connect();
    place.killed("fills");
    while daemon.left().is_empty() {
        std::thread::yield_now();
    }
    let (kept, before, heard) = take_up(&daemon);
    assert!(!kept.redraws());
    let mut next = screen(&before);
    until_shown(&mut next, &heard, "drawn again at 24");
    drop((kept, daemon));
    place.until_over();
}

/// Everything is sent on, and questions are answered by the terminal of the test.
struct Hears(Sender<Vec<u8>>);

impl Sink for Hears {
    fn output(&mut self, bytes: &[u8]) {
        let _ = self.0.send(bytes.into());
    }
    fn exited(&mut self, _: u32) {}
}

/// A shell with the terminal that shows it.
struct Shown {
    running: Box<dyn Source>,
    heard: Receiver<Vec<u8>>,
    screen: ori_vt::Terminal,
}

impl Shown {
    fn new(daemon: &Daemon, command: &str) -> Self {
        let (sender, heard) = channel();
        let spec = Spec { command: command.split(' ').map(String::from).collect(), ..Spec::default() };
        let running = daemon.start(&spec, SIZE, Box::new(|_| Box::new(Hears(sender)))).unwrap();
        Self { running, heard, screen: screen(&[]) }
    }

    /// Reads on until that is there. Before each piece is shown, `first` may do something.
    fn until(&mut self, what: &str, first: &mut dyn FnMut(&mut Self), done: &dyn Fn(&str) -> bool) {
        while !done(&text(&self.screen)) {
            let bytes = self.heard.recv_timeout(LIMIT).unwrap_or_else(|_| panic!("no {what}: {}", text(&self.screen)));
            first(self);
            self.screen.advance(&bytes);
            let replies = self.screen.take_replies();
            if !replies.is_empty() {
                self.running.writer().answer(replies);
            }
        }
    }

    fn until_prompt(&mut self) {
        self.until("prompt", &mut |_| (), &at_prompt);
    }

    /// As the app does it.
    fn clear(&mut self) {
        assert_eq!(self.running.clears(), Clears::Around);
        self.screen.clear_to_row();
        assert!(self.running.clear(true));
    }

    fn lines(&self) -> Vec<String> {
        let all = text(&self.screen);
        let all: Vec<_> = all.lines().map(|l| l.trim_end().to_string()).collect();
        all[..all.iter().rposition(|l| !l.is_empty()).map_or(0, |n| n + 1)].to_vec()
    }
}

fn at_prompt(text: &str) -> bool {
    text.trim_end().ends_with('>')
}

/// Clears again and again while `cmd` prints without a pause, and then goes on at its prompt.
/// Where the output is ahead of the terminal, console and terminal clear at different places in it.
#[test]
fn what_is_printed_while_a_screen_is_cleared_is_there_once() {
    if !has_newer_console() {
        return;
    }
    let place = Place::new("cleared-flood");
    let daemon = place.connect();
    let mut shell = Shown::new(&daemon, "cmd.exe /d /k prompt $G");
    shell.until_prompt();
    shell.running.writer().write(format!("for /L %i in (1,1,{LAST}) do @echo n%i.\r"));
    // What was cleared is seen before that.
    let (mut before, mut cleared) = (Vec::new(), 0);
    let mut clear = |shell: &mut Shown| {
        if cleared < 20 && text(&shell.screen).contains("n3.") | (cleared > 0) {
            cleared += 1;
            before.extend(numbers(&text(&shell.screen)));
            let row = shell.screen.cursor().row;
            let kept = numbers(&(shell.screen.grid().row(row).text(0..80) + "\n"));
            before.retain(|n| !kept.contains(n));
            shell.clear();
        }
    };
    shell.until("end", &mut clear, &|text| text.contains(&format!("n{LAST}.")) && at_prompt(text));
    shell.running.writer().write("echo behind\r");
    shell.until("answer", &mut |_| (), &|text| text.lines().any(|l| l.trim() == "behind") && at_prompt(text));
    assert_eq!(cleared, 20);
    before.extend(numbers(&text(&shell.screen)));
    assert_eq!(before, (1..=LAST).collect::<Vec<_>>());
    let end: Vec<_> = shell.lines().into_iter().filter(|l| !l.is_empty()).rev().take(4).collect();
    assert_eq!(end, [">", "behind", ">echo behind", &format!("n{LAST}.")]);
    drop((shell, daemon));
    place.until_over();
}

/// The editor of lines remembers the row where the line began.
#[test]
fn a_line_that_is_being_typed_goes_on_in_the_first_row() {
    if !has_newer_console() {
        return;
    }
    let place = Place::new("cleared-line");
    let daemon = place.connect();
    for begun in ["", "echo be"] {
        let mut shell = Shown::new(&daemon, "cmd.exe /d /k prompt $G");
        shell.until_prompt();
        shell.running.writer().write("echo first\r");
        shell.until("answer", &mut |_| (), &|text| text.lines().any(|l| l.trim() == "first") && at_prompt(text));
        shell.running.writer().write(begun);
        shell.until("line", &mut |_| (), &|text| text.trim_end().ends_with(&format!(">{begun}")));
        shell.clear();
        // What is typed goes to the console by another way than this, and could come first.
        daemon.list().unwrap();
        shell.running.writer().write("echo behind".strip_prefix(begun).unwrap());
        shell.until("rest", &mut |_| (), &|text| text.contains("hind"));
        shell.running.writer().write("\r");
        shell.until("answer", &mut |_| (), &|text| text.lines().any(|l| l.trim() == "behind") && at_prompt(text));
        assert_eq!(shell.lines(), [">echo behind", "behind", "", ">"], "{begun:?}");
    }
    drop(daemon);
    place.until_over();
}

/// Its programs put the cursor where they think that they are, and fail if that place is gone.
#[test]
fn a_console_in_which_something_else_than_cmd_runs_is_not_cleared() {
    let place = Place::new("not-cleared");
    let daemon = place.connect();
    let mut shell = Shown::new(&daemon, "powershell.exe -NoLogo -NoProfile");
    shell.until_prompt();
    shell.running.writer().write("echo be");
    shell.until("line", &mut |_| (), &|text| text.trim_end().ends_with("echo be"));
    assert_eq!(shell.running.clears(), Clears::Nothing);
    assert!(!shell.running.clear(true) && shell.running.clear(false));
    daemon.list().unwrap();
    shell.running.writer().write("hind\r");
    shell.until("answer", &mut |_| (), &|text| text.lines().any(|l| l.trim() == "behind") && at_prompt(text));
    let lines = shell.lines();
    assert!(lines.len() == 3 && lines[0].ends_with("> echo behind") && lines[1] == "behind", "{lines:?}");
    drop(shell);
    // It counts as well what was started from there.
    let mut shell = Shown::new(&daemon, "cmd.exe /d /k prompt $G");
    shell.until_prompt();
    if has_newer_console() {
        assert_eq!(shell.running.clears(), Clears::Around);
    }
    shell.running.writer().write("powershell -NoLogo -NoProfile\r");
    shell.until("other prompt", &mut |_| (), &|text| text.lines().any(|l| l.starts_with("PS ")) && at_prompt(text));
    assert_eq!(shell.running.clears(), Clears::Nothing);
    let (systems, _heard) = start(&daemon, &Spec { systems_console: true, ..cmd("more") });
    assert_eq!(systems.clears(), Clears::Nothing);
    assert!(!systems.clear(true) && systems.clear(false));
    drop((shell, systems, daemon));
    place.until_over();
}

#[test]
fn nobody_takes_what_another_has_and_nobody_else_can_listen_there() {
    let place = Place::new("held");
    let (one, two) = (place.connect(), place.connect());
    let (running, _heard) = start(&one, &cmd("more"));
    let shells = two.list().unwrap().0;
    let refused = two.take(shells[0].shell.0, Box::new(|_, _| unreachable!()));
    assert!(refused.is_err_and(|e| e.to_string().contains("another window")));
    assert!(pipe::Listener::bind(&Daemon::address(&place.socket()).unwrap()).is_err());
    drop((running, one, two));
    place.until_over();
    // One that sits there already is not taken for the daemon, and none can begin.
    let _squatter = pipe::Listener::bind(&Daemon::address(&place.socket()).unwrap()).unwrap();
    assert!(ori_daemon::serve(&place.socket(), || unreachable!()).is_err());
}

#[test]
fn two_windows_that_come_at_once_find_one_daemon() {
    let place = Place::new("race");
    for _ in 0..5 {
        let all: Vec<_> = std::thread::scope(|s| {
            let each: Vec<_> = (0..4).map(|_| s.spawn(|| place.connect())).collect();
            each.into_iter().map(|e| e.join().unwrap()).collect()
        });
        let (running, _heard) = start(&all[0], &cmd("more"));
        assert!(all.iter().all(|d| d.list().unwrap().0.len() == 1));
        drop((running, all));
        place.until_over();
    }
}
