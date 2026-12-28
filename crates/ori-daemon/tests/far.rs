//! Shells at the other end of a line, which here is made of pipes, as that of ssh is.
#![cfg(unix)]

mod ends;

use ori_daemon::Daemon;
use ori_daemon::far::{Far, Said, relay};
use ori_pty::{Host, Sink, Size, Source, Spec, State, Writer};
use std::io::{Read, Write, pipe};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };
/// A bound on a broken test, not a wait: every receive is woken by an event.
const LIMIT: Duration = Duration::from_secs(60);

/// Another machine with a daemon of its own, in a folder that goes with the test.
struct Machine {
    folder: PathBuf,
    daemon: Option<JoinHandle<()>>,
}

impl Machine {
    fn new(name: &str) -> Self {
        // Not by its real path, which can be longer, and that of a socket has to be short.
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
        let folder = checkout.join(format!(".local/test/f{}-{name}", std::process::id()));
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder).unwrap();
        let (tell, ready) = channel();
        let socket = Daemon::socket(&folder);
        let daemon = std::thread::spawn(move || ori_daemon::serve(&socket, || Ok(tell.send(())?)).unwrap());
        ready.recv_timeout(LIMIT).unwrap();
        Self { folder, daemon: Some(daemon) }
    }

    /// Its folder by the path that a system tells where a program is.
    fn real(&self) -> PathBuf {
        self.folder.canonicalize().unwrap()
    }

    fn daemon(&self) -> Daemon {
        Daemon::connect(&Daemon::socket(&self.folder), || panic!("it runs")).unwrap()
    }

    /// A line to it, what is said of the line, and what cuts it.
    fn join(&self) -> (Far, Receiver<Said>, Between) {
        let (between, (hears, asks), (orders, news)) = Between::begin();
        let daemon = self.daemon();
        std::thread::spawn(move || relay(&daemon, orders, news));
        let (tell, said) = channel();
        let far = Far::over(hears, asks, move |s| drop(tell.send(s))).unwrap();
        assert_eq!(said.recv_timeout(LIMIT).unwrap(), Said::Hello(env!("CARGO_PKG_VERSION").into()));
        (far, said, between)
    }
}

/// What passes on all that is said, each way, as ssh does. It ends with the line.
struct Between([Child; 2]);

/// What one side hears, and where it speaks.
type Side = (ChildStdout, ChildStdin);

impl Between {
    /// With the side of whoever shows the shells, and that of the relay.
    fn begin() -> (Self, Side, Side) {
        // A Mac hands a pipe on to whatever starts just as it is made, which would keep it open.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap();
        let mut both = [(); 2].map(|()| Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
        let [(to_relay, at_relay), (to_far, at_far)] = both.each_mut().map(|one| (one.stdin.take().unwrap(), one.stdout.take().unwrap()));
        (Self(both), (at_far, to_relay), (at_relay, to_far))
    }

    /// As if ssh died: the system closes all that it had open.
    fn cut(self) {
        for mut one in self.0 {
            one.kill().unwrap();
            one.wait().unwrap();
        }
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        // It goes with its last shell, so none may be left behind.
        if std::thread::panicking() {
            ends::end_all(Daemon::socket(&self.folder));
        } else {
            self.daemon.take().unwrap().join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[derive(Debug, PartialEq)]
enum Got {
    Output(Vec<u8>),
    Exited(u32),
    Lost,
}

struct Forward(Sender<Got>);

impl Sink for Forward {
    fn output(&mut self, bytes: &[u8]) {
        let _ = self.0.send(Got::Output(bytes.into()));
    }
    fn exited(&mut self, code: u32) {
        let _ = self.0.send(Got::Exited(code));
    }
    fn lost(&mut self) {
        let _ = self.0.send(Got::Lost);
    }
}

fn shell(script: &str) -> Spec {
    Spec { command: ["/bin/sh", "-c", script].map(String::from).into(), ..Spec::default() }
}

fn start(host: &dyn Host, script: &str) -> (Box<dyn Source>, Receiver<Got>) {
    let (sender, receiver) = channel();
    (host.start(&shell(script), SIZE, Box::new(|_| Box::new(Forward(sender)))).unwrap(), receiver)
}

fn until(receiver: &Receiver<Got>, wanted: &str) -> String {
    let mut seen = String::new();
    while !seen.contains(wanted) {
        match receiver.recv_timeout(LIMIT).unwrap() {
            Got::Output(bytes) => seen.push_str(&String::from_utf8_lossy(&bytes)),
            other => panic!("{other:?} before {wanted:?}; saw {seen:?}"),
        }
    }
    seen
}

fn text(screen: &ori_vt::Terminal) -> String {
    let grid = screen.grid();
    grid.numbers().map(|n| grid.line(n).unwrap().text(0..80).trim_end().to_string() + "\n").collect()
}

/// Takes one up, and gives its terminal as it was, in which a window goes on: what comes next may
/// begin in the middle of a word.
fn take(host: &dyn Host, number: u64) -> (Box<dyn Source>, Receiver<Got>, ori_vt::Terminal) {
    let (sender, receiver) = channel();
    let (tell, told) = channel();
    let hear = move |state: State, _: Writer| {
        let mut screen = ori_vt::Terminal::new(ori_vt::grid::Size { rows: state.size.rows.into(), columns: state.size.columns.into() }, 10_000);
        screen.go_on(state.bytes);
        tell.send(screen).unwrap();
        Box::new(Forward(sender)) as Box<dyn Sink>
    };
    let source = host.take(number, Box::new(hear)).unwrap();
    let screen = told.recv_timeout(LIMIT).unwrap();
    (source, receiver, screen)
}

fn left(daemon: &Daemon, count: usize) -> Vec<u64> {
    loop {
        let left = daemon.left();
        if left.len() == count {
            return left;
        }
        std::thread::yield_now();
    }
}

#[test]
fn a_shell_there_is_like_one_here() {
    let machine = Machine::new("like");
    let (far, _said, _) = machine.join();
    let (one, heard) = start(&far, "stty size; read a; echo got $a; stty size; exit 7");
    until(&heard, "24 80\r\n");
    one.resize(Size { rows: 30, columns: 100, ..SIZE }).unwrap();
    one.writer().write("word\n");
    assert!(until(&heard, "30 100\r\n").contains("got word\r\n"));
    assert_eq!(heard.recv_timeout(LIMIT).unwrap(), Got::Exited(7));
    // One that cannot be started says why, and is over.
    let (sender, heard) = channel();
    let none = Spec { command: vec!["/nowhere/at/all".into()], ..Spec::default() };
    let _none = far.start(&none, SIZE, Box::new(|_| Box::new(Forward(sender)))).unwrap();
    until(&heard, "/nowhere/at/all");
    assert_eq!(heard.recv_timeout(LIMIT).unwrap(), Got::Exited(1));
}

#[test]
fn what_runs_there_and_where_is_told_without_asking() {
    let machine = Machine::new("now");
    let (far, _said, _) = machine.join();
    let folder = machine.real();
    let (one, heard) = start(&far, &format!("cd {}; echo there; exec cat", folder.display()));
    until(&heard, "there");
    let end = std::time::Instant::now() + LIMIT;
    while (one.running().as_deref(), one.directory().as_deref()) != (Some("cat"), Some(folder.as_path())) {
        assert!(std::time::Instant::now() < end, "{:?} in {:?}", one.running(), one.directory());
        std::thread::yield_now();
    }
}

#[test]
fn a_cut_line_loses_nothing_and_what_ran_can_be_taken_up() {
    let machine = Machine::new("cut");
    let (far, said, line) = machine.join();
    let (one, heard) = start(&far, "i=0; while [ $i -lt 3000 ]; do i=$((i+1)); echo n$i; done; echo end; read a; echo $a; exec cat");
    until(&heard, "n20\r\n");
    line.cut();
    while !matches!(heard.recv_timeout(LIMIT).unwrap(), Got::Lost) {}
    assert_eq!(said.recv_timeout(LIMIT).unwrap(), Said::Gone);
    assert!(!one.leave(&mut Vec::new), "nobody hears that any more");

    let daemon = machine.daemon();
    let number = left(&daemon, 1)[0];
    let (far, _said, _) = machine.join();
    let (again, heard, mut screen) = take(&far, number);
    if !text(&screen).contains("end") {
        screen.advance(until(&heard, "end").as_bytes());
    }
    let numbers: Vec<u32> = text(&screen).split_whitespace().filter_map(|w| w.strip_prefix('n')?.parse().ok()).collect();
    assert_eq!(numbers, (1..=3000).collect::<Vec<_>>());
    again.writer().write("more\n");
    until(&heard, "more\r\nmore");
}

#[test]
fn where_a_quiet_one_is_and_what_runs_in_it_is_told_once_it_is_taken_up() {
    let machine = Machine::new("quiet");
    let daemon = machine.daemon();
    let folder = machine.real().join("here");
    std::fs::create_dir(&folder).unwrap();
    let (far, _said, _) = machine.join();
    let (one, heard) = start(&far, &format!("cd '{}'; echo ready; exec cat", folder.display()));
    until(&heard, "ready");
    // By then it is `cat`, which says nothing more.
    while one.running().as_deref() != Some("cat") {
        std::thread::yield_now();
    }
    assert!(one.leave(&mut Vec::new));
    let (again, _heard, _) = take(&far, left(&daemon, 1)[0]);
    let end = std::time::Instant::now() + LIMIT;
    while (again.running().as_deref(), again.directory()) != (Some("cat"), Some(folder.clone())) {
        assert!(std::time::Instant::now() < end, "{:?} in {:?}", again.running(), again.directory());
        std::thread::yield_now();
    }
}

#[test]
fn one_that_is_left_runs_on_as_it_was() {
    let machine = Machine::new("leave");
    let daemon = machine.daemon();
    let (far, _said, _) = machine.join();
    let (one, heard) = start(&far, "echo first; read a; echo $a; exec cat");
    until(&heard, "first");
    while one.number().is_none() {
        std::thread::yield_now();
    }
    let number = one.number().unwrap();
    assert!(one.leave(&mut Vec::new));
    assert_eq!(left(&daemon, 1), [number]);
    let (again, heard, shown) = take(&far, number);
    let shown = text(&shown);
    assert!(shown.starts_with("first\n"), "{shown:?}");
    again.writer().write("second\n");
    until(&heard, "second\r\nsecond");
    // One that there is not says so.
    let (sender, refused) = channel();
    let _none = far.take(1, Box::new(|_, _| Box::new(Forward(sender)))).unwrap();
    until(&refused, "no longer exists");
}

/// A sink that takes nothing until it is told to.
#[test]
fn what_was_left_over_a_line_is_found_over_another_with_its_windows() {
    let machine = Machine::new("found");
    let (far, _, _) = machine.join();
    let (one, heard) = start(&far, "echo here; read x");
    until(&heard, "here");
    far.keep("as it was");
    // What it prints can come before its number.
    let number = loop {
        if let Some(number) = one.number() {
            break number;
        }
        std::thread::yield_now();
    };
    assert!(one.leave(&mut Vec::new));
    far.set_down("set down", &[number]);
    let (other, said, _) = machine.join();
    let asked = |far: &Far| {
        far.list().unwrap();
        said.recv_timeout(LIMIT).unwrap()
    };
    // The lines are two, and what goes over the first may take longer.
    let told = loop {
        match asked(&other) {
            Said::Left { shells, kept } if !shells.is_empty() && !kept.is_empty() => break (shells, kept),
            Said::Left { .. } => {}
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(told, (vec![number], vec!["set down".to_string()]));
    let (taken, heard, shown) = take(&other, number);
    assert!(text(&shown).contains("here"));
    drop((taken, heard, far));
}

struct Stuck(Receiver<()>);

impl Sink for Stuck {
    fn output(&mut self, _: &[u8]) {
        let _ = self.0.recv();
    }
    fn exited(&mut self, _: u32) {}
}

#[test]
fn one_that_floods_and_is_not_read_holds_up_nobody_and_can_be_ended() {
    let machine = Machine::new("flood");
    let (far, _said, _) = machine.join();
    let (free, stuck) = channel();
    let flood = far.start(&shell("exec yes"), SIZE, Box::new(|_| Box::new(Stuck(stuck)))).unwrap();
    let (other, heard) = start(&far, "read a; echo $a; exec cat");
    other.writer().write("still here\n");
    until(&heard, "still here\r\nstill here");
    drop(flood);
    drop(free);
}

#[test]
fn an_end_that_speaks_something_else_is_named() {
    let ((_asked, asks), (hears, mut other)) = (pipe().unwrap(), pipe().unwrap());
    let (tell, said) = channel();
    // More than some systems hold for a line, so somebody has to read meanwhile.
    let writes = std::thread::spawn(move || drop(other.write_all(&b"This account is not available.\n".repeat(3000))));
    let _far = Far::over(hears, asks, move |s| drop(tell.send(s))).unwrap();
    assert!(matches!(said.recv_timeout(LIMIT).unwrap(), Said::Strange(_)));
    assert_eq!(said.recv_timeout(LIMIT).unwrap(), Said::Gone);
    // Nobody reads the rest, and it ends with the line.
    writes.join().unwrap();
}

/// Words as they go over the line, about a shell.
fn words(shell: u64, words: &str) -> Vec<u8> {
    let length = words.len() as u32;
    [&b"s"[..], &shell.to_le_bytes(), &(length + 4).to_le_bytes(), &length.to_le_bytes(), words.as_bytes()].concat()
}

#[test]
fn a_version_that_speaks_another_language_is_named_before_anything_of_it_is_misread() {
    let ((_asked, asks), (hears, mut other)) = (pipe().unwrap(), pipe().unwrap());
    let all = [b"\0ori-term shells\n".to_vec(), words(0, r#"{"hello":{"language":9,"version":"7.0"}}"#), words(1, r#"{"now":"something else"}"#)].concat();
    other.write_all(&all).unwrap();
    let (tell, said) = channel();
    let _far = Far::over(hears, asks, move |s| drop(tell.send(s))).unwrap();
    let said: Vec<_> = said.iter().take_while(|s| *s != Said::Gone).collect();
    let [Said::Unlike(why)] = said.as_slice() else { panic!("{said:?}") };
    assert!(why.contains("7.0 on the remote host") && why.contains(env!("CARGO_PKG_VERSION")), "{why}");
}

/// A Mac takes no such name.
#[cfg(target_os = "linux")]
#[test]
fn a_folder_that_is_no_text_is_told_to_who_can_read_it_and_left_out_for_an_older_version() {
    use std::io::{BufRead, BufReader};
    let machine = Machine::new("odd");
    let odd = machine.folder.join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"f\xfcr"));
    std::fs::create_dir(&odd).unwrap();
    let script = format!("cd {}/f*; echo in; read a; cd ..; echo out; exec cat", machine.folder.display());
    let (far, _said, _) = machine.join();
    let (one, heard) = start(&far, &script);
    until(&heard, "in");
    while one.directory().as_deref() != Some(&odd) {
        std::thread::yield_now();
    }
    // One beside it starts there too. Only the end is shown, as a long line would be broken.
    let (sender, beside) = channel();
    let spec = Spec { directory: Some(odd.clone()), ..shell("pwd | tail -c 4 | od -An -c; exec cat") };
    let _beside = far.start(&spec, SIZE, Box::new(|_| Box::new(Forward(sender)))).unwrap();
    until(&beside, "f 374   r");

    // The same as 0.8.0 greets and asks, which says nothing of folders.
    let ((orders, mut to), (from, news)) = (pipe().unwrap(), pipe().unwrap());
    let daemon = machine.daemon();
    let relaying = std::thread::spawn(move || relay(&daemon, orders, news));
    let start = format!(r#"{{"start":{{"spec":{{"command":["/bin/sh","-c",{script:?}],"directory":null,"environment":{{}}}},"size":{{"rows":24,"columns":80,"width":640,"height":384}}}}}}"#);
    to.write_all(&[words(0, r#"{"hello":{"language":1,"version":"0.8.0"}}"#), words(1, &start)].concat()).unwrap();
    let mut from = BufReader::new(from);
    from.skip_until(b'\n').unwrap();
    let mut told = Vec::new();
    while told.len() < 2 {
        let mut head = [0; 13];
        from.read_exact(&mut head).unwrap();
        let mut body = vec![0; u32::from_le_bytes(head[9..].try_into().unwrap()) as usize];
        from.read_exact(&mut body).unwrap();
        if head[0] == b's' && body[4..].starts_with(br#"{"now""#) {
            told.push(String::from_utf8(body.split_off(4)).unwrap());
            to.write_all(&[&b"b"[..], &1_u64.to_le_bytes(), &1_u32.to_le_bytes(), b"\n"].concat()).unwrap();
        }
    }
    assert!(told[0].contains(r#""directory":null"#), "{told:?}");
    assert!(told[1].contains(&format!(r#""directory":"{}""#, machine.real().display())), "{told:?}");
    to.write_all(&words(1, r#""end""#)).unwrap();
    drop(to);
    relaying.join().unwrap().unwrap();
}

/// Reads nothing until it is let go.
struct Holding(Receiver<()>, Forward);

impl Sink for Holding {
    fn output(&mut self, _: &[u8]) {
        let _ = self.0.recv();
    }
    fn exited(&mut self, _: u32) {}
    fn lost(&mut self) {
        self.1.lost();
    }
}

#[test]
fn a_machine_that_sends_more_than_it_may_is_cut_off() {
    let ((_asked, asks), (hears, mut other)) = (pipe().unwrap(), pipe().unwrap());
    let (tell, said) = channel();
    let far = Far::over(hears, asks, move |s| drop(tell.send(s))).unwrap();
    let (go_on, held) = channel();
    let (sender, heard) = channel();
    let _shell = far.start(&shell("true"), SIZE, Box::new(|_| Box::new(Holding(held, Forward(sender))))).unwrap();
    let mut piece = vec![b'b'];
    piece.extend(1_u64.to_le_bytes());
    piece.extend((64_u32 << 10).to_le_bytes());
    piece.resize(piece.len() + (64 << 10), b'x');
    let flood = [b"\0ori-term shells\n".to_vec(), piece.repeat(20)].concat();
    let flooding = std::thread::spawn(move || other.write_all(&flood));
    assert!(matches!(said.recv_timeout(LIMIT).unwrap(), Said::Strange(why) if why.contains("more than")));
    assert_eq!(said.recv_timeout(LIMIT).unwrap(), Said::Gone);
    drop(go_on);
    assert_eq!(heard.recv_timeout(LIMIT).unwrap(), Got::Lost);
    drop((_shell, far));
    let _ = flooding.join();
}

#[test]
fn a_shell_can_be_asked_back_from_a_line_that_is_dead_without_a_word() {
    let machine = Machine::new("back");
    let (first, _said, _line) = machine.join();
    // Nothing of what it prints is ever read there.
    let (go_on, held) = channel();
    let (sender, over) = channel();
    let old = first.start(&shell("echo begun; yes flood | head -n 200000; echo all; read a; echo $a; exec cat"), SIZE, Box::new(|_| Box::new(Holding(held, Forward(sender))))).unwrap();
    let (second, _said, _line) = machine.join();
    while old.number().is_none() {
        std::thread::yield_now();
    }
    let number = old.number().unwrap();
    let (sender, heard) = channel();
    let new = second
        .take(
            number,
            Box::new(move |state: State, _| {
                assert!(!state.blank);
                let _ = sender.send(Got::Output(state.bytes.into()));
                Box::new(Forward(sender))
            }),
        )
        .unwrap();
    until(&heard, "all");
    new.writer().write("here\n");
    until(&heard, "here");
    // The one who had it is told, as soon as it listens again.
    drop(go_on);
    assert!(matches!(over.recv_timeout(LIMIT), Err(_) | Ok(Got::Exited(0))));
    drop((old, new, first, second));
}

#[test]
fn what_was_cleared_here_is_not_there_when_it_is_taken_up() {
    for cut in [false, true] {
        let machine = Machine::new(if cut { "clearcut" } else { "clear" });
        let daemon = machine.daemon();
        let (far, _said, line) = machine.join();
        let (one, heard) = start(&far, "seq -f old%g 100; printf 'left> '; read a; echo $a; exec cat");
        until(&heard, "left>");
        assert!(one.clear(true));
        one.writer().write("new\n");
        until(&heard, "new\r\nnew");
        if cut {
            line.cut();
        } else {
            assert!(one.leave(&mut Vec::new));
        }
        let number = left(&daemon, 1)[0];
        let (far, _said, _) = machine.join();
        let (_again, _heard, shown) = take(&far, number);
        assert!(text(&shown).starts_with("left> new\nnew\n"), "{:?}", text(&shown));
    }
}

#[test]
fn an_older_end_is_not_told_to_clear_and_keeps_its_line() {
    let ((mut asked, asks), (hears, mut other)) = (pipe().unwrap(), pipe().unwrap());
    // The same as 0.9.1 greets, which ends the line at an order that it does not know.
    other.write_all(&[b"\0ori-term shells\n".to_vec(), words(0, r#"{"hello":{"language":1,"version":"0.9.1"}}"#)].concat()).unwrap();
    let (tell, said) = channel();
    let far = Far::over(hears, asks, move |s| drop(tell.send(s))).unwrap();
    assert_eq!(said.recv_timeout(LIMIT).unwrap(), Said::Hello("0.9.1".into()));
    let (one, _heard) = start(&far, "cat");
    assert!(!one.clear(true));
    assert!(one.leave(&mut Vec::new));
    drop(far);
    let mut told = Vec::new();
    asked.read_to_end(&mut told).unwrap();
    let told = String::from_utf8_lossy(&told);
    assert!(told.contains("start") && told.contains("leave") && !told.contains("clear"), "{told:?}");
}
