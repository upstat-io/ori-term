//! Files and text that another program lets fall on a pane. A program that asks for such
//! things gets them its way. Else the pane gets them as if the person had pasted them, with
//! the names of files written so that a shell reads one word.

use crate::app::App;
use crate::commands::{Declared, Outcome, act};
use crate::handing::{self, Handing, Load};
use crate::pane::Pane;
use crate::percent;
use crate::quoting::{self, Shell};
use crate::system::{Files, Pointer, SurfaceId};
use crate::tmux::Tie;
use crate::window::{Under, Window};
use anyhow::Context;
use ori_core::{Effect, Kind, Right, Schema};
use ori_mux::{ContentId, PaneId, Rect, WindowId};
use ori_vt::terminal::{Drag, Want};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How often it is asked where a file is.
const FOLLOW: Duration = Duration::from_millis(50);

/// What hangs over our windows, and what of it has fallen.
#[derive(Default)]
pub struct Dropping {
    /// The pane that would get it.
    over: Option<(WindowId, PaneId)>,
    /// The window library says once that a file has come to a window, and not where it goes
    /// from there. While it is there, that is asked for at this time.
    pub follow: Option<(WindowId, Instant)>,
    /// Files come one by one where the window library tells of them.
    fallen: Option<(WindowId, Vec<PathBuf>)>,
}

/// Told when a name has no form that the shell is sure to read as that name.
const UNTYPED: &str = "Nothing was typed: a dropped file or folder name has invisible characters, or this shell cannot treat it as just a name";

/// What a Linux inside Windows calls a file of Windows, or one of its own.
fn inside(name: &str) -> Cow<'_, str> {
    let share = [r"\\wsl$\", r"\\wsl.localhost\"].iter().find_map(|s| name.strip_prefix(s));
    if let Some((_, path)) = share.and_then(|s| s.split_once('\\')) {
        return format!("/{}", path.replace('\\', "/")).into();
    }
    match name.as_bytes() {
        [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic() => format!("/mnt/{}/{}", drive.to_ascii_lowercase() as char, name[3..].replace('\\', "/")).into(),
        _ => name.into(),
    }
}

/// How this shell is told of a file, if there is a way.
fn named(shell: Shell, path: &Path) -> Option<String> {
    if shell == Shell::Inside { shell.name(Path::new(&*inside(path.to_str()?))) } else { shell.name(path) }
}

/// The lines of a list of addresses, as desktops hand files over, and the files of this
/// computer that they mean.
fn listed(list: &str) -> impl Iterator<Item = (&str, Option<PathBuf>)> {
    let lines = list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    lines.map(|line| {
        let path = line.strip_prefix("file://").and_then(|rest| rest.find('/').map(|at| &rest[at..]));
        (line, path.map(unescaped))
    })
}

/// The address of a file.
fn address(path: &std::path::Path) -> String {
    let name = path.to_string_lossy();
    #[cfg(unix)]
    let bytes = std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str());
    #[cfg(not(unix))]
    let bytes = name.replace('\\', "/").into_bytes();
    let start = if name.starts_with('/') { "file://" } else { "file:///" };
    bytes.iter().fold(start.into(), |address, &b| match b {
        b if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) => address + &char::from(b).to_string(),
        b => address + &format!("%{b:02X}"),
    })
}

/// What has fallen.
enum Fallen {
    Files(Vec<PathBuf>),
    List(String),
    Text(String),
}

impl Fallen {
    /// As a person would have typed it. Names have a blank after each, so that one can type on.
    /// Nothing if one of them has no form for this shell: a part would pass for all.
    fn typed(&self, shell: Shell) -> Option<String> {
        let spaced = |word: Option<String>| Some(word? + " ");
        match self {
            Self::Files(files) => files.iter().map(|f| spaced(named(shell, f))).collect(),
            Self::List(list) => listed(list)
                .map(|(line, file)| match file {
                    Some(file) => spaced(named(shell, &file)),
                    // An address of something else, which no program must take for an option.
                    None => spaced(shell.word(line.as_bytes()).filter(|_| !line.starts_with('-'))),
                })
                .collect(),
            Self::Text(text) => Some(text.clone()),
        }
    }
}

impl From<Fallen> for Load {
    fn from(fallen: Fallen) -> Self {
        match fallen {
            Fallen::Files(files) => Self { text: files.iter().map(|f| address(f) + "\r\n").collect(), files: Some(files.into_iter().map(Some).collect()) },
            Fallen::List(text) => Self { files: Some(listed(&text).map(|l| l.1).collect()), text },
            Fallen::Text(text) => Self { text, files: None },
        }
    }
}

fn unescaped(path: &str) -> PathBuf {
    let bytes = percent::decoded(path);
    #[cfg(unix)]
    return PathBuf::from(<std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(bytes));
    #[cfg(not(unix))]
    PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
}

impl Window {
    /// The pane at a point, for something that falls on it.
    fn pane_at(&self, (x, y): (i32, i32)) -> Option<PaneId> {
        match self.at(x, y) {
            _ if self.overlay.is_some() => None,
            Under::Pane(pane) | Under::Handle(pane) | Under::Scrollbar(pane) => Some(pane),
            _ => None,
        }
    }
}

/// Passes on what a program asks for of what fell on it. One that does not read the answers
/// gets no more of it, and if something is lost by that, this says so.
fn give(pane: &Pane, to: &mut Option<Handing>, want: Want) -> Option<String> {
    let handing = to.as_mut()?;
    let busy = handing.is_busy();
    let full = pane.offer(handing.wants(want)?).err()?;
    *to = None;
    busy.then(|| format!("The program stopped accepting what was dragged into the pane, so the rest was not delivered: {full}"))
}

impl App {
    /// Something hangs over a window, or over none any more.
    fn hangs(&mut self, over: Option<(usize, (i32, i32))>, files: bool) {
        let point = over.map_or((0, 0), |o| o.1);
        let over = over.and_then(|(at, point)| Some((self.windows[at].id, self.windows[at].pane_at(point)?)));
        // One that still gets what fell before would lose the rest of it.
        let over = over.filter(|o| self.handing(o.1).is_none_or(|h| !h.is_busy()));
        if let Some((_, left)) = self.dropping.over.filter(|o| over.is_none_or(|n| n.1 != o.1)) {
            self.leaves(left);
        }
        if let Some(console) = over.and_then(|o| self.content(o.1)).and_then(|c| self.consoles.get_mut(&c)) {
            let at = console.spot_at((point.0 as f64, point.1 as f64));
            if let Some(news) = console.handing.as_mut().and_then(|h| h.hangs(at, handing::kind(files))) {
                console.pane.write(news);
            }
        }
        self.dropping.over = over;
        self.mark();
    }

    fn handing(&self, pane: PaneId) -> Option<&Handing> {
        self.consoles.get(&self.content(pane)?)?.handing.as_ref()
    }

    /// What hung over a pane is gone.
    fn leaves(&mut self, pane: PaneId) {
        let Some(console) = self.content(pane).and_then(|c| self.consoles.get_mut(&c)) else { return };
        if let Some(news) = console.handing.as_mut().and_then(Handing::leaves) {
            console.pane.write(news);
        }
    }

    /// Shows which pane would get it, unless its program would not take it.
    fn mark(&mut self) {
        let over = self.dropping.over.filter(|o| self.handing(o.1).and_then(|h| h.would) != Some(false));
        for window in &mut self.windows {
            let area = over.filter(|o| o.0 == window.id).and_then(|(_, pane)| window.area_of(pane));
            if window.mark != area {
                window.mark = area;
                window.refresh();
            }
        }
    }

    /// Who reads what is typed into a pane now, which may be a shell in a shell.
    fn shell_of(&self, content: ContentId) -> Shell {
        // What reads on another machine is known to nobody here.
        if self.hosts.of(content).is_some() {
            return Shell::Other;
        }
        let Some(console) = self.consoles.get(&content) else {
            let Some(was) = self.asleep.get(&content) else { return Shell::Other };
            let usual = || self.settings.profile(&self.registry, was.profile.as_deref()).command;
            return match &was.host {
                Some(_) => Shell::Other,
                None if was.with.is_empty() => Shell::of(&usual()),
                None => Shell::of(&was.with),
            };
        };
        match &console.tmux {
            Some(Tie::Pane { runs: Some(runs), .. }) => return Shell::named(runs),
            Some(_) => return Shell::Other,
            None => {}
        }
        let first = Shell::of(&console.command);
        // What runs in a Linux inside Windows is not seen from here.
        if first == Shell::Inside {
            return first;
        }
        console.pane.pid().and_then(quoting::reads).unwrap_or(if cfg!(windows) { Shell::OtherOfWindows } else { first })
    }

    /// Types the names of what fell into a pane, and into those that are typed into with it, each
    /// in the form of its own shell.
    fn type_names(&mut self, at: usize, content: ContentId, fallen: &Fallen) {
        let mut untyped = false;
        for to in self.receivers(content) {
            match fallen.typed(self.shell_of(to)) {
                // None of them has a line break in it that would have to be asked about.
                Some(names) => self.paste_now(at, &[to], &names),
                None => untyped = true,
            }
        }
        if untyped {
            self.fail(UNTYPED.into());
        }
    }

    /// Gives what has fallen to the pane that it hung over, which gets the keyboard.
    fn falls(&mut self, fallen: Fallen) {
        let over = self.dropping.over.take();
        self.mark();
        let Some((window, pane)) = over else { return };
        let Some(at) = self.windows.iter().position(|w| w.id == window) else { return };
        let Some(content) = self.content(pane) else { return };
        let Some(console) = self.consoles.get_mut(&content) else { return };
        // One that has not said a word may be long gone, and its shell would get nothing.
        let left = match console.handing.as_mut().and_then(|h| Some((h.would?, h))) {
            Some((true, handing)) => {
                handing.falls(fallen.into(), console.pane.writer());
                None
            }
            Some((false, _)) => return self.leaves(pane),
            None => Some(fallen),
        };
        if self.session.focus_pane(pane).is_ok() {
            self.windows[at].refresh();
        }
        if let Some(fallen) = left {
            self.leaves(pane);
            match &fallen {
                Fallen::Text(text) => self.paste(at, Some(content), text),
                names => self.type_names(at, content, names),
            }
        }
    }

    /// What a program says of what is dragged over it.
    pub fn drag_said(&mut self, content: ContentId, said: Drag) {
        let Some(console) = self.consoles.get_mut(&content) else { return };
        let mut ended = None;
        match (said, &mut console.handing) {
            (Drag::Taken { id }, handing) => handing.get_or_insert_default().id = id,
            (Drag::Refused, handing) => *handing = None,
            (Drag::Runs(machine), Some(handing)) => handing.runs_on(&machine),
            (Drag::Would(would), Some(handing)) => handing.would = Some(would),
            (Drag::Done, Some(handing)) => handing.done(),
            (Drag::Wants(want), handing @ Some(_)) => ended = give(&console.pane, handing, want),
            (_, None) => {}
        }
        self.mark();
        if let Some(problem) = ended {
            self.fail(problem);
        }
    }

    /// Where the pointer is in a window, where the system says it.
    fn pointer_over(&self, at: usize) -> Option<(usize, (i32, i32))> {
        let place = Pointer::new().place()?;
        let corner = self.windows[at].handle.inner_position().ok()?;
        Some((at, (place.x - corner.x, place.y - corner.y)))
    }

    pub fn file_hangs(&mut self, at: usize) {
        self.dropping.follow = Some((self.windows[at].id, Instant::now() + FOLLOW));
        let over = self.pointer_over(at);
        self.hangs(over, true);
    }

    pub fn follow_file(&mut self) {
        let window = self.dropping.follow.take().and_then(|(id, _)| self.windows.iter().position(|w| w.id == id));
        if let Some(at) = window {
            self.file_hangs(at);
        }
    }

    pub fn file_leaves(&mut self) {
        self.dropping.follow = None;
        self.hangs(None, true);
    }

    /// One of several, perhaps: they are written once all have come.
    pub fn file_falls(&mut self, at: usize, path: PathBuf) {
        self.dropping.follow = None;
        let id = self.windows[at].id;
        match &mut self.dropping.fallen {
            Some((window, files)) if *window == id => files.push(path),
            fallen => {
                *fallen = Some((id, vec![path]));
                let over = self.pointer_over(at);
                self.hangs(over, true);
            }
        }
    }

    /// Everything that happened at once has been heard.
    pub fn files_fell(&mut self) {
        if let Some((_, files)) = self.dropping.fallen.take() {
            self.falls(Fallen::Files(files));
        }
    }

    /// What the system says itself, where the window library has no ear for it.
    pub fn files_say(&mut self, event_loop: &winit::event_loop::ActiveEventLoop, news: Files) {
        match news {
            Files::Hang(surface, x, y, files) => {
                let at = self.windows.iter().position(|w| SurfaceId::of(&w.handle) == Some(surface));
                let over = at.map(|at| {
                    let scale = self.windows[at].handle.scale_factor();
                    (at, ((x * scale) as i32, (y * scale) as i32))
                });
                self.hangs(over, files);
            }
            Files::Away => self.hangs(None, true),
            Files::List(list) => self.falls(Fallen::List(list)),
            Files::Text(text) => self.falls(Fallen::Text(text)),
        }
        self.heed_drops(event_loop);
    }
}

impl Window {
    fn area_of(&self, pane: PaneId) -> Option<Rect> {
        let mut layouts = std::iter::once(&self.layout).chain(self.layout.floats.iter().map(|f| &f.layout));
        layouts.find_map(|l| l.panes.iter().find(|(id, _)| *id == pane).map(|(_, r)| *r))
    }
}

pub fn commands() -> Vec<Declared> {
    let pixels = || Kind::Number { min: 0.0, max: 100_000.0 };
    let schema = Schema::default()
        .required("x", pixels(), "Distance from the left edge of the window, in pixels.")
        .required("y", pixels(), "Distance from the top edge of the window, in pixels.")
        .required("files", Kind::Path.list(), "Paths of the files being dragged.")
        .with_default("action", Kind::choice(&["drop", "hover"]), "drop", "Use `drop` to release the files onto the pane, or `hover` to keep holding them over it.");
    vec![
        act("input.drop", "Simulates dragging and dropping files onto a pane", "Scripting", Effect::Risks, schema, |app, _, at, given| {
            let number = |name: &str| given[name].as_f64().unwrap_or_default() as i32;
            let files: Vec<PathBuf> = given["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(PathBuf::from).collect();
            app.hangs(Some((at, (number("x"), number("y")))), true);
            app.dropping.over.context("No pane at this position can accept dropped files. Choose a position over a pane.")?;
            if given["action"] == "drop" {
                app.falls(Fallen::Files(files));
            }
            Ok(Outcome::DONE)
        })
        .needs(&[Right::Input]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_word_whatever_is_in_it() {
        let files = |names: &[&str]| Fallen::Files(names.iter().map(PathBuf::from).collect());
        for (shell, names, typed) in [
            (Shell::Ansi, &["/home/a/b-1.txt", "/a b"][..], Some("/home/a/b-1.txt '/a b' ")),
            (Shell::Ansi, &["/a\nid\n", "/it's"], Some(r"$'/a\012id\012' '/it'\''s' ")),
            (Shell::Ansi, &["-rf", "~"], Some("./-rf '~' ")),
            // A quote in one shell is none in another.
            (Shell::Fish, &["/it's"], Some(r"'/it\'s' ")),
            (Shell::Power, &["/it's"], Some("'/it''s' ")),
            // As it is only named, nothing stands before it that would run it.
            (Shell::Power, &[r"C:\a b\c.exe"], Some(r"'C:\a b\c.exe' ")),
            (Shell::Cmd, &[r"C:\a&b", r"C:\%a%"], Some("\"C:\\a&b\" C:\\^%a^% ")),
            (Shell::Inside, &[r"C:\Users\a b"], Some("'/mnt/c/Users/a b' ")),
            // One that cannot be told keeps the others back.
            (Shell::Posix, &["/a", "/b\nid"], None),
            (Shell::Other, &["/a", "/it's $x"], None),
        ] {
            assert_eq!(files(names).typed(shell).as_deref(), typed, "{shell:?} {names:?}");
        }
        let list = |list: &str| Fallen::List(list.into()).typed(Shell::Ansi);
        assert_eq!(list("file:///a%20b\r\nhttps://a.example/?q=1&r\r\n").as_deref(), Some("'/a b' 'https://a.example/?q=1&r' "));
        assert_eq!(list("-rf\r\n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_does_not_read_what_it_asks_for_gets_no_more_and_that_is_said() {
        let pane = crate::pane::deaf();
        let want = Want { item: 1, file: 0, folder: 0 };
        // Nothing has fallen, and there is room for saying so.
        let mut handing = Some(Handing::default());
        assert_eq!(give(&pane, &mut handing, want), None);
        assert!(handing.is_some());
        while pane.give(vec![b'x'; 100 << 10], true).is_ok() {}
        // Nor is anything lost now that there is none.
        assert_eq!(give(&pane, &mut handing, want), None);
        assert!(handing.is_none());
        let mut handing = Handing::default();
        handing.falls(Load { text: "text".into(), files: None }, pane.writer());
        let mut handing = Some(handing);
        let said = (0..1000).find_map(|_| give(&pane, &mut handing, want)).unwrap();
        assert!(said.starts_with("The program stopped accepting what was dragged into the pane, so the rest was not delivered: the program in the pane is not accepting input"), "{said}");
        assert!(handing.is_none());
    }

    #[test]
    fn linux_inside_windows_finds_its_files() {
        assert_eq!(inside(r"C:\Users\a b\x"), "/mnt/c/Users/a b/x");
        assert_eq!(inside(r"\\wsl$\Ubuntu\home\a"), "/home/a");
        assert_eq!(inside(r"\\wsl.localhost\Debian\etc"), "/etc");
        assert_eq!(inside(r"\\server\share"), r"\\server\share");
    }

    #[test]
    fn a_list_of_addresses_is_files_and_the_rest() {
        let list = "# of a desktop\r\nfile:///a%20b/%E6%97%A5\r\nfile://host/c%2\r\nhttps://a.example/?q=1&r\r\n";
        let found: Vec<_> = listed(list).collect();
        let file = |line, path: &str| (line, Some(PathBuf::from(path)));
        assert_eq!(found, [file("file:///a%20b/%E6%97%A5", "/a b/日"), file("file://host/c%2", "/c%2"), ("https://a.example/?q=1&r", None)]);
        assert_eq!(address(std::path::Path::new("/a b/日%")), "file:///a%20b/%E6%97%A5%25");
    }
}
