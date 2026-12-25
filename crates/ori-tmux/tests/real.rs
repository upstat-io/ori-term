//! The talk with a real tmux, on a socket and with settings of its own. Where none is
//! installed there is nothing to try. `ORI_TMUX` names another one.

#![cfg(unix)]

use ori_pty::{Session, Sink, Size, Spec};
use ori_tmux::{Arrangement, Link, Cell, Hear, News, Side, Talk, Turn, Window};
use ori_vt::Terminal;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// A bound on a broken test, not a wait: every receive is woken by an event.
const LIMIT: Duration = Duration::from_secs(20);

fn program() -> String {
    std::env::var("ORI_TMUX").unwrap_or_else(|_| "tmux".into())
}

struct Forward(Sender<Option<Vec<u8>>>);

impl Sink for Forward {
    fn output(&mut self, bytes: &[u8]) {
        let _ = self.0.send(Some(bytes.into()));
    }
    fn exited(&mut self, _: u32) {
        let _ = self.0.send(None);
    }
}

/// A tmux server, which ends with this.
struct Server(PathBuf);

impl Server {
    fn new(name: &str) -> Option<Self> {
        if Command::new(program()).arg("-V").output().is_err() {
            eprintln!("there is no tmux to try this with");
            return None;
        }
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test");
        std::fs::create_dir_all(&folder).unwrap();
        // The path of a socket has to be short.
        Some(Self(folder.canonicalize().unwrap().join(format!("t{}-{name}", std::process::id()))))
    }

    fn words(&self, words: &[&str]) -> Vec<String> {
        [&program(), "-S", self.0.to_str().unwrap(), "-f", "/dev/null"].into_iter().chain(words.iter().copied()).map(String::from).collect()
    }

    /// Does something from outside, and gives what it prints.
    fn run(&self, words: &[&str]) -> String {
        let words = self.words(words);
        let done = Command::new(&words[0]).args(&words[1..]).env_remove("TMUX").env_remove("ENV").env("SHELL", "/bin/sh").output().unwrap();
        String::from_utf8_lossy(&done.stdout).trim_end().into()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // An old one that is told to end while its client loses the terminal waits for that
        // client for ever, and the client for it.
        let pid = self.run(&["display-message", "-p", "#{pid}"]);
        self.run(&["kill-server"]);
        if pid.parse::<u32>().is_ok() {
            let _ = Command::new("kill").args(["-9", &pid]).stderr(std::process::Stdio::null()).status();
        }
        let _ = std::fs::remove_file(&self.0);
    }
}

#[derive(Default)]
struct Shown {
    panes: HashMap<u64, Terminal>,
    windows: Vec<Window>,
    news: Vec<News>,
}

impl Hear for Shown {
    fn output(&mut self, pane: u64, bytes: &[u8]) {
        if let Some(terminal) = self.panes.get_mut(&pane) {
            terminal.advance(bytes);
            // tmux answers what programs ask.
            terminal.take_replies();
        }
    }

    fn news(&mut self, news: News) {
        match &news {
            News::Windows(windows) => self.windows = windows.clone(),
            News::Shape(window, shape) => {
                self.windows.iter_mut().filter(|w| w.window == *window).for_each(|w| w.shape = shape.clone());
            }
            News::Closed(window) => self.windows.retain(|w| w.window != *window),
            _ => {}
        }
        self.news.push(news);
    }
}

/// What the app does, without windows.
struct Client {
    talk: Talk,
    shown: Shown,
    line: Session,
    comes: Receiver<Option<Vec<u8>>>,
    /// What was there after the talk, or before it began.
    left: Vec<u8>,
    begun: bool,
}

/// tmux starts it by another shell, which forgets the prompt that it was given.
const SHELL: &str = "exec env 'PS1=$ ' sh";
const SIZE: (u16, u16) = (60, 12);

fn sizes(cell: &Cell, into: &mut Vec<(u64, u16, u16)>) {
    match cell {
        Cell::Pane { pane, columns, rows } => into.push((*pane, *columns, *rows)),
        Cell::Split { parts, .. } => parts.iter().for_each(|p| sizes(p, into)),
    }
}

impl Client {
    fn new(server: &Server, words: &[&str]) -> Self {
        Self::of(Spec { command: server.words(&[&["-CC"], words].concat()), environment: [("TMUX".into(), None), ("SHELL".into(), Some("/bin/sh".into())), ("PS1".into(), Some("$ ".into())), ("ENV".into(), None)].into(), ..Spec::default() })
    }

    fn of(spec: Spec) -> Self {
        let (sender, comes) = channel();
        let line = Session::spawn(&spec, Size { rows: 24, columns: 80, width: 0, height: 0 }, |_| Forward(sender)).unwrap();
        Self { talk: Talk::new(SIZE, 2000), shown: Shown::default(), line, comes, left: Vec::new(), begun: false }
    }

    /// Takes one piece of what comes. False once the line has ended.
    fn step(&mut self) -> bool {
        let Some(bytes) = self.comes.recv_timeout(LIMIT).unwrap_or_else(|_| panic!("nothing came. {:?} {:?} {:?}", self.shown.news, self.texts(), String::from_utf8_lossy(&self.left))) else { return false };
        let mut bytes = bytes.as_slice();
        if !self.begun {
            const BEGIN: &[u8] = b"\x1bP1000p";
            self.left.extend_from_slice(bytes);
            let Some(at) = self.left.windows(BEGIN.len()).position(|w| w == BEGIN) else { return true };
            self.begun = true;
            let rest = self.left.split_off(at + BEGIN.len());
            self.left.clear();
            return self.take(&rest);
        }
        if self.talk.is_over() {
            self.left.extend_from_slice(bytes);
            bytes = &[];
        }
        self.take(bytes)
    }

    fn take(&mut self, bytes: &[u8]) -> bool {
        if let Some(left) = self.talk.feed(bytes, &mut self.shown) {
            self.left.extend(left);
        }
        let mut all = Vec::new();
        self.shown.windows.iter().for_each(|w| sizes(&w.shape.root, &mut all));
        self.shown.windows.iter().flat_map(|w| &w.shape.floats).for_each(|f| all.push((f.pane, f.columns, f.rows)));
        for (pane, columns, rows) in all {
            let size = ori_vt::grid::Size { rows: rows.into(), columns: columns.into() };
            if let Some(terminal) = self.shown.panes.get_mut(&pane) {
                terminal.resize(size, (8, 16));
            } else {
                self.shown.panes.insert(pane, Terminal::new(size, 2000));
                self.talk.show(pane);
            }
        }
        self.send();
        true
    }

    fn send(&mut self) {
        self.line.write(self.talk.take_lines());
    }

    fn until(&mut self, what: impl Fn(&Self) -> bool) {
        while !what(self) {
            assert!(self.step(), "the line has ended: {:?} {:?} {:?}", self.shown.news, self.texts(), String::from_utf8_lossy(&self.left));
        }
    }

    fn end(&mut self) {
        while self.step() {}
    }

    /// All lines of a pane, those above the screen too, without what is empty at the end.
    fn text(&self, pane: u64) -> Vec<String> {
        let Some(terminal) = self.shown.panes.get(&pane) else { return Vec::new() };
        let grid = terminal.grid();
        let mut lines: Vec<String> = grid.numbers().map(|n| grid.line(n).map_or(String::new(), |r| r.text(0..r.len()).trim_end().into())).collect();
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines
    }

    fn texts(&self) -> Vec<(u64, Vec<String>)> {
        self.shown.panes.keys().map(|p| (*p, self.text(*p))).collect()
    }

    fn has(&self, pane: u64, line: &str) -> bool {
        self.text(pane).iter().any(|l| l == line)
    }

    fn type_in(&mut self, pane: u64, text: &str) {
        self.talk.typed(pane, text.as_bytes());
        self.send();
    }

    /// The panes of a window with their sizes.
    fn sizes(&self, at: usize) -> Vec<(u64, u16, u16)> {
        let mut all = Vec::new();
        self.shown.windows.get(at).into_iter().for_each(|w| sizes(&w.shape.root, &mut all));
        all
    }
}

/// What tmux itself says that a pane shows.
fn theirs(server: &Server, pane: u64) -> Vec<String> {
    let text = server.run(&["capture-pane", "-p", "-S", "-", "-t", &format!("%{pane}")]);
    text.lines().map(|l| l.trim_end().to_string()).collect()
}

#[test]
fn a_shell_is_shown_and_typed_into() {
    let Some(server) = Server::new("typed") else { return };
    let mut client = Client::new(&server, &["new-session", SHELL]);
    client.until(|c| c.has(0, "$"));
    assert_eq!(client.sizes(0), [(0, 60, 12)], "it has the size that we asked for");
    client.type_in(0, "printf '%s|%s\\n' '\u{e9}\u{4e2d}\u{1f600}' 'a\\b'\r");
    client.until(|c| c.has(0, "\u{e9}\u{4e2d}\u{1f600}|a\\b"));
    // More than one line of commands takes, through a program that gives it back.
    let long = "0123456789abcdef".repeat(200);
    client.type_in(0, "stty -echo -icanon; echo re''ady; head -c 3200 | cksum; stty sane\r");
    client.until(|c| c.has(0, "ready"));
    client.type_in(0, &long);
    let sum = Command::new("sh").args(["-c", &format!("printf %s {long} | cksum")]).output().unwrap();
    let sum = String::from_utf8(sum.stdout).unwrap().trim().to_string();
    client.until(|c| c.has(0, &sum));
    let (left, rest) = client.talk.leave();
    client.line.write(left);
    assert_eq!(rest, b"");
    // Nobody listens any more, so its last words are shown, and Enter gives the shell back.
    client.until(|c| String::from_utf8_lossy(&c.left).contains("%exit"));
    client.line.write("\n");
    client.end();
    assert_eq!(server.run(&["list-sessions", "-F", "#{session_attached}"]), "0", "it lives on without us");
}

#[test]
fn a_session_is_taken_up_as_it_was() {
    let Some(server) = Server::new("taken") else { return };
    // Once it is told where the cursor is, tmux has read all that came before the question.
    let ready = |name: &str| format!("; stty -echo -icanon; printf '\\033[6n'; dd bs=1 count=6 >/dev/null 2>&1; {} -S {} wait-for -S {name}; exec cat", program(), server.0.display());
    let first = "printf 'one\\ntwo is far longer than the sixty columns that this pane has, so it goes on in the next\\n'; seq 40; printf '\\033[31mred\\033[m back\\\\slash \\303\\251\\n'";
    server.run(&["new-session", "-d", "-x", "60", "-y", "12", &(first.to_string() + &ready("first"))]);
    server.run(&["wait-for", "first"]);
    let full = "seq 20; printf '\\033[?1049h\\033[?1002;1006;2004h\\033[?1h\\033[44m\\033[2J\\033[Hfull\\033[5;7Hhere\\033[3;4H'";
    server.run(&["split-window", "-h", &(full.to_string() + &ready("full"))]);
    server.run(&["wait-for", "full"]);
    let mut client = Client::new(&server, &["attach"]);
    client.until(|c| c.has(0, "red back\\slash \u{e9}") && c.text(1).iter().any(|l| l == "full"));
    assert_eq!(client.text(0), theirs(&server, 0));
    assert_eq!(client.text(1)[client.text(1).len() - 5..], theirs(&server, 1)[theirs(&server, 1).len() - 5..]);
    let other = &client.shown.panes[&1];
    let mode = |m| other.mode(m);
    use ori_vt::mode::Mode;
    assert!(other.is_alternate() && mode(Mode::MouseSgr) && mode(Mode::CursorKeys));
    // Older ones have no word for it.
    let told = server.run(&["display-message", "-p", "-t", "%1", "#{bracket_paste_flag}"]);
    assert_eq!(mode(Mode::BracketedPaste), told == "1");
    assert_ne!(told, "0");
    assert_eq!((other.cursor().row, other.cursor().column), (2, 3));
    // The screen that was there before comes back.
    client.shown.panes.get_mut(&1).unwrap().advance(b"\x1b[?1049l");
    assert!(client.has(1, "20"), "{:?}", client.text(1));
}

#[test]
fn panes_and_windows_follow_both_sides() {
    let Some(server) = Server::new("follow") else { return };
    let mut client = Client::new(&server, &["new-session", SHELL]);
    client.until(|c| c.has(0, "$"));
    client.talk.split(0, Side::Right);
    client.send();
    client.until(|c| c.sizes(0).len() == 2 && c.shown.panes.contains_key(&1));
    assert_eq!(client.sizes(0), [(0, 30, 12), (1, 29, 12)]);
    client.talk.split(1, Side::Above);
    client.send();
    client.until(|c| c.sizes(0).len() == 3);
    assert_eq!(client.sizes(0).iter().map(|s| s.0).collect::<Vec<_>>(), [0, 2, 1]);
    client.talk.resize_pane(0, Turn::Columns, 20);
    client.send();
    client.until(|c| c.sizes(0)[0].1 == 20);
    client.talk.zoom(1);
    client.send();
    client.until(|c| c.shown.windows[0].shape.zoomed == Some(1));
    client.talk.kill_pane(2);
    client.send();
    client.until(|c| c.sizes(0).len() == 2 && c.shown.windows[0].shape.zoomed.is_none());

    // From outside, without taking the window that is shown away.
    server.run(&["new-window", "-d", "-n", "a name with spaces", "sh"]);
    client.until(|c| c.shown.windows.len() == 2 && c.shown.windows[1].name.is_some());
    assert_eq!(client.shown.windows[1].name.as_deref(), Some("a name with spaces"));
    assert!(!client.shown.news.contains(&News::ActiveWindow(1)));
    client.talk.rename(1, "it's #(date) $HOME; %end 1 2 1");
    client.send();
    client.until(|c| c.shown.windows[1].name.as_deref().is_some_and(|n| n.starts_with("it's")));
    // Older ones put a `\` before the `$` themselves.
    let name = client.shown.windows[1].name.clone().unwrap();
    assert_eq!(name.replace('\\', ""), "it's #(date) $HOME; %end 1 2 1");
    assert_eq!(name, server.run(&["display-message", "-p", "-t", "@1", "#{window_name}"]));
    server.run(&["select-window", "-t", "@1"]);
    client.until(|c| c.shown.news.contains(&News::ActiveWindow(1)));
    client.talk.resize(1, (44, 9));
    client.send();
    client.until(|c| c.sizes(1).first().is_some_and(|s| (s.1, s.2) == (44, 9)));
    client.talk.kill_window(1);
    client.send();
    client.until(|c| c.shown.windows.len() == 1);
    // The last pane of the last window ends, and with it all of it.
    server.run(&["kill-pane", "-t", "%1"]);
    client.type_in(0, "exit\r");
    client.end();
    assert!(matches!(client.shown.news.last(), Some(News::Over(_))), "{:?}", client.shown.news.last());
}

/// Every other thing that is asked of tmux, as each has a syntax of its own there.
#[test]
fn whatever_is_asked_is_done() {
    let Some(server) = Server::new("asked") else { return };
    let mut client = Client::new(&server, &["new-session", SHELL]);
    client.until(|c| c.has(0, "$"));
    let order = |c: &Client, at: usize| c.sizes(at).iter().map(|s| s.0).collect::<Vec<_>>();
    // A window goes behind the one it was asked from.
    server.run(&["new-window", "-d", "sh"]);
    client.until(|c| c.shown.windows.len() == 2);
    client.talk.new_window(0);
    client.send();
    client.until(|c| c.shown.windows.len() == 3);
    assert_eq!(client.shown.windows.iter().map(|w| w.window).collect::<Vec<_>>(), [0, 2, 1]);
    client.talk.split(0, Side::Right);
    client.send();
    client.until(|c| c.sizes(0).len() == 2);
    client.talk.swap(0, 3);
    client.send();
    client.until(|c| order(c, 0) == [3, 0]);
    client.talk.stretch(3, Side::Right, 5);
    client.send();
    client.until(|c| c.sizes(0)[0].1 == 35);
    client.talk.even(3);
    client.send();
    client.until(|c| c.sizes(0)[0].1.abs_diff(c.sizes(0)[1].1) <= 1);
    client.talk.arrange(3, Arrangement::Rows);
    client.send();
    client.until(|c| c.sizes(0)[0].1 == c.sizes(0)[1].1 && c.sizes(0)[0].1 > 50);
    client.talk.arrange(3, Arrangement::Main(Side::Left));
    client.send();
    client.until(|c| c.sizes(0)[0].1 + c.sizes(0)[1].1 < 100 && order(c, 0) == [3, 0]);
    client.talk.join_pane(2, 0, Side::Below);
    client.send();
    client.until(|c| c.shown.windows.len() == 2 && order(c, 0) == [3, 0, 2]);
    client.talk.part_pane(2);
    client.send();
    client.until(|c| c.shown.windows.len() == 3 && order(c, 0) == [3, 0]);
    // What runs is told for the panes that are shown.
    client.type_in(0, "sleep 1000\r");
    client.until(|c| c.shown.news.contains(&News::Runs(0, Some("sleep".into()))));
    client.type_in(0, "\x03");
    client.talk.detach();
    client.send();
    client.end();
    assert!(!client.shown.news.iter().any(|n| matches!(n, News::Said(_))), "{:?}", client.shown.news);
}

/// An option that somebody sets later changes sizes, and tmux says nothing of them by itself.
#[test]
fn titles_and_scrollbars_take_their_room_whenever_they_come() {
    let Some(server) = Server::new("edges") else { return };
    let mut client = Client::new(&server, &["new-session", SHELL]);
    client.until(|c| c.has(0, "$"));
    client.talk.split(0, Side::Right);
    client.send();
    client.until(|c| c.sizes(0).len() == 2);
    client.talk.split(1, Side::Below);
    client.send();
    client.until(|c| c.sizes(0).len() == 3);
    let theirs = || -> Vec<(u64, u16, u16)> {
        let all = server.run(&["list-panes", "-F", "#{pane_id} #{pane_width} #{pane_height}"]);
        all.lines().map(|l| l.split(' ').map(|n| n.trim_start_matches('%').parse::<u64>().unwrap()).collect::<Vec<_>>()).map(|n| (n[0], n[1] as u16, n[2] as u16)).collect()
    };
    let mut before = theirs();
    let has_bars = !server.run(&["show-options", "-gw"]).lines().all(|l| !l.starts_with("pane-scrollbars "));
    let bars: &[[&str; 2]] = &[["pane-scrollbars", "on"], ["pane-scrollbars-style", "width=2,pad=1"], ["pane-scrollbars", "off"]];
    for [option, value] in [["pane-border-status", "bottom"], ["pane-border-status", "top"]].iter().chain(bars.iter().filter(|_| has_bars)) {
        server.run(&["set-option", "-gw", option, value]);
        let now = theirs();
        assert_ne!(now, before, "{option} {value} is no test of anything");
        client.until(|c| c.shown.windows[0].shape.sizes() == now);
        before = now;
    }
}

/// Nobody hears of an error in some of what is sent, so what came of it is looked at.
#[test]
fn what_nobody_hears_of_is_done_as_well() {
    let Some(server) = Server::new("quiet") else { return };
    let mut client = Client::new(&server, &["new-session", SHELL]);
    client.until(|c| c.has(0, "$"));
    let is_old = server.run(&["display-message", "-p", "#{version}"]).starts_with("3.2");
    let flags = server.run(&["list-clients", "-F", "#{client_flags}"]);
    assert!(flags.contains("pause-after=3") && flags.contains("wait-exit"), "{flags}");
    for (side, order) in [(Side::Left, vec![1, 0]), (Side::Above, vec![1, 2, 0]), (Side::Below, vec![1, 2, 0, 3])] {
        client.talk.split(0, side);
        client.send();
        client.until(|c| c.sizes(0).iter().map(|s| s.0).collect::<Vec<_>>() == order);
    }
    let chosen = || server.run(&["display-message", "-p", "#{window_id} #{pane_id}"]);
    client.talk.new_window(0);
    client.send();
    client.until(|c| c.shown.windows.len() == 2);
    client.talk.select_window(0);
    client.talk.select_pane(2);
    // An answer to something later says that it was done.
    client.talk.rename(1, "named");
    client.send();
    client.until(|c| c.shown.windows.iter().any(|w| w.name.as_deref() == Some("named")));
    assert_eq!(chosen(), "@0 %2");
    client.talk.rename(1, "");
    client.send();
    client.until(|c| c.shown.windows.iter().all(|w| w.name.as_deref() != Some("named")));
    assert_eq!(server.run(&["display-message", "-p", "-t", "@1", "#{automatic-rename}"]), "1");
    if !is_old {
        client.talk.colours(0, [1, 2, 3], [0x11, 0x22, 0x33]);
        client.type_in(0, "stty raw -echo; printf '\\033]11;?\\033\\\\'; dd bs=1 count=25 2>/dev/null | tr -d '\\033'; stty sane\r");
        client.until(|c| c.text(0).iter().any(|l| l.contains("rgb:1111/2222/3333")));
    }
    // One that was held back goes on by itself, with what it printed meanwhile.
    // Asked for over this line, an old tmux would tell of it within its answer.
    let name = server.run(&["list-clients", "-F", "#{client_name}"]);
    server.run(&["refresh-client", "-t", &name, "-A", "%2:pause"]);

    client.type_in(2, "echo on-$((40 + 2))\r");
    client.until(|c| c.has(2, "on-42"));
    // Another one takes the line over in the middle of it.
    client.shown = Shown::default();
    client.talk = Talk::resumed(SIZE, 2000);
    client.talk.join(7);
    client.send();
    client.until(|c| c.shown.windows.len() == 2 && c.has(2, "on-42"));
    assert!(client.shown.news.iter().any(|n| matches!(n, News::Session(name) if !name.is_empty())), "{:?}", client.shown.news);
    client.type_in(2, "echo again-$((40 + 2))\r");
    client.until(|c| c.has(2, "again-42"));
    client.talk.detach();
    client.send();
    client.end();
    assert!(!client.shown.news.iter().any(|n| matches!(n, News::Said(_))), "{:?}", client.shown.news);
}

/// More than tmux keeps for one who is slow. What is shown in the end is what is there.

#[test]
fn a_flood_ends_with_the_right_lines() {
    let Some(server) = Server::new("flood") else { return };
    let mut client = Client::new(&server, &["new-session", SHELL]);
    client.until(|c| c.has(0, "$"));
    client.type_in(0, "seq 300000; echo that was it\r");
    client.until(|c| c.has(0, "that was it"));
    client.until(|c| c.text(0).last().is_some_and(|l| l == "$"));
    let (ours, all) = (client.text(0), theirs(&server, 0));
    assert_eq!(ours[ours.len() - 1500..], all[all.len() - 1500..]);
}

#[test]
fn the_shell_goes_on_whatever_ended_it() {
    // One that was killed may still be there for a moment, so the last one has its own.
    let (Some(server), Some(another)) = (Server::new("ends"), Server::new("killed")) else { return };
    // A client that is killed leaves the terminal so that a read there does not wait, unless
    // it is opened anew.
    let started = |server: &Server, last: &str| {
        let words = server.words(&["-CC", "new-session", "sh"]).join(" ");
        Client::of(Spec { command: ["sh", "-c", &format!("{words}; echo {last}; read line </dev/tty; echo got $line")].map(String::from).into(), environment: [("TMUX".into(), None), ("SHELL".into(), Some("/bin/sh".into())), ("PS1".into(), Some("$ ".into()))].into(), ..Spec::default() })
    };
    // A shell that is not asked for its commands forgets the prompt it was given.
    let prompts = |c: &Client| c.text(0).last().is_some_and(|l| l.ends_with('$'));
    let left = |c: &Client, wanted: &str| String::from_utf8_lossy(&c.left).contains(wanted);
    // Detached from outside.
    let mut client = started(&server, "one");
    client.until(prompts);
    server.run(&["detach-client", "-a", "-s", "0"]);
    server.run(&["detach-client", "-s", "0"]);
    // On its way while tmux ends, which nobody here has heard of yet.
    client.type_in(0, "nor is this");
    client.until(|c| left(c, "one"));
    client.type_in(0, "this is never typed");
    client.line.write("mine\r");
    client.until(|c| left(c, "got mine"));
    assert!(!left(&client, "send-keys"), "{:?}", String::from_utf8_lossy(&client.left));
    // The server is killed.
    let mut client = started(&server, "two");
    client.until(|c| !c.shown.windows.is_empty());
    server.run(&["kill-server"]);
    client.until(|c| left(c, "two"));
    assert!(client.talk.is_over());
    // The program is killed without a word: the shell writes a line of its own.
    let mut client = started(&another, "three");
    client.until(prompts);
    // Nothing can keep what is on its way then from the shell, so nothing is.
    client.until(|c| c.shown.windows.iter().any(|w| w.name.as_deref() == Some("sh")) && !c.talk.waits());
    let pid = another.run(&["list-clients", "-F", "#{client_pid}"]);
    assert!(Command::new("kill").args(["-9", &pid]).status().unwrap().success());
    client.until(|c| c.shown.news.iter().any(|n| matches!(n, News::Doubt(_))));
    client.type_in(0, "this is never typed");
    client.line.write("mine\r");
    client.until(|c| c.shown.news.iter().any(|n| matches!(n, News::Doubt(line) if line.contains("got mine"))));
}

/// The thread that reads the line takes the talk's side, and this one only asks.
#[test]
fn a_pane_is_a_source_over_the_line() {
    let Some(server) = Server::new("source") else { return };
    struct Gateway(Sender<Heard>, Option<Link>, Vec<u8>, ori_pty::Writer);
    enum Heard {
        News(News),
        Pane(Vec<u8>),
        Left(Vec<u8>),
        Ended,
    }
    struct Pane(Sender<Heard>);
    impl Sink for Pane {
        fn output(&mut self, bytes: &[u8]) {
            let _ = self.0.send(Heard::Pane(bytes.into()));
        }
        fn exited(&mut self, _: u32) {}
    }
    const BEGIN: &[u8] = b"\x1bP1000p";
    impl Sink for Gateway {
        fn output(&mut self, bytes: &[u8]) {
            let left = if let Some(link) = &self.1 {
                link.feed(bytes)
            } else {
                self.2.extend_from_slice(bytes);
                let Some(at) = self.2.windows(BEGIN.len()).position(|w| w == BEGIN) else { return };
                let told = self.0.clone();
                let link = Link::new(Talk::new(SIZE, 100), self.3.clone(), move |news| drop(told.send(Heard::News(news))));
                // Whoever hears the first news shows the pane, for which it needs the link.
                let _ = LINK.set(link.clone());
                self.1.insert(link).feed(&self.2[at + BEGIN.len()..])
            };
            if let Some(left) = left {
                let _ = self.0.send(Heard::Left(left));
            }
        }
        fn exited(&mut self, _: u32) {
            let _ = self.0.send(Heard::Ended);
        }
    }
    static LINK: std::sync::OnceLock<Link> = std::sync::OnceLock::new();

    let words = server.words(&["-CC", "new-session", "sh"]).join(" ");
    let spec = Spec { command: ["sh", "-c", &format!("{words}; echo back; read line </dev/tty; echo got $line")].map(String::from).into(), environment: [("TMUX".into(), None), ("SHELL".into(), Some("/bin/sh".into())), ("PS1".into(), Some("$ ".into())), ("ENV".into(), None)].into(), ..Spec::default() };
    let (sender, heard) = channel();
    let told = sender.clone();
    let line = Session::spawn(&spec, Size { rows: 24, columns: 80, width: 0, height: 0 }, |writer| Gateway(told, None, Vec::new(), writer)).unwrap();
    let next = || heard.recv_timeout(LIMIT).expect("nothing came");

    while !matches!(next(), Heard::News(News::Windows(w)) if !w.is_empty()) {}
    let link = LINK.get().unwrap();
    let source = link.show(0, Box::new(move |_| Box::new(Pane(sender))));
    let mut text = Vec::new();
    let mut until = |wanted: &str| {
        while !String::from_utf8_lossy(&text).contains(wanted) {
            if let Heard::Pane(bytes) = next() {
                text.extend(bytes);
            }
        }
    };
    until("$ ");
    // An answer that got there would be printed, and the count of what `cat` read tells of it.
    source.writer().write("stty -echo -icanon; echo re''ady; head -c 4 | od -An -c; stty sane\r");
    until("ready");
    source.writer().answer(b"\x1b[?62;4c".to_vec());
    source.writer().write("\u{e9}ab");
    until("303 251   a   b");
    link.detach();
    source.writer().write("this is never typed\r");
    let mut left = Vec::new();
    let mut typed = false;
    loop {
        match next() {
            Heard::Left(bytes) => left.extend(bytes),
            Heard::Ended => break,
            _ => {}
        }
        if !typed && String::from_utf8_lossy(&left).contains("back") {
            line.write("mine\r");
            typed = true;
        }
    }
    let left = String::from_utf8_lossy(&left);
    assert!(left.contains("got mine") && !left.contains("never typed") && !left.contains("%exit"), "{left}");
    assert_eq!(server.run(&["list-sessions", "-F", "#{session_attached}"]), "0");
}
