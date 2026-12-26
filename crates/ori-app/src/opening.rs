//! Going where a link leads. What a program prints decides what is under the pointer, so
//! nothing here can start a program or a script: addresses go to the browser if their
//! kind is allowed, folders to the file manager, text to the person's editor, and any
//! other file is only shown in its folder. No shell sees any of it.

use crate::{drivers, system};
use crate::choice::words;
use crate::app::{App, Signal};
use crate::commands::{act, Declared, Outcome};
use crate::console::directory;
use crate::links::{self, Link, Reading, Target};
use crate::picking::Patterns;
use crate::select::Place;
use crate::settings::expanded;
use crate::window::Under;
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind as Takes, Right, Schema, Values};
use ori_mux::{ContentId, PaneId, Place as Spot, WindowId};
use ori_pty::Spec;
use ori_render::screen::Mark;
use ori_vt::cell::Underline;
use ori_vt::grid::Grid;
use ori_vt::input::Mods;
use regex::Regex;
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use winit::event_loop::{ActiveEventLoop, AsyncRequestSerial};

/// Held to go where something leads, whoever takes the pointer.
pub const KEY: Mods = if cfg!(target_os = "macos") { Mods::SUPER } else { Mods::CTRL };

words! {
    /// What a click on a link needs.
    pub enum Click {
        /// The key held.
        Key = "key",
        Plain = "plain",
    }
}

/// How links are found and opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    pub click: Click,
    pub kinds: Vec<String>,
    pub files: bool,
    /// What letters are made of, and what else gets them.
    pub letters: String,
    pub patterns: Patterns,
    /// The person's own programs, if not the usual ones.
    pub editor: Vec<String>,
    pub opener: Vec<String>,
}

impl Rules {
    fn allows(&self, address: &str) -> bool {
        links::kind(address).is_some_and(|k| k.eq_ignore_ascii_case("file") || self.kinds.iter().any(|own| own.eq_ignore_ascii_case(k)))
    }
}

/// What the pointer is on that leads somewhere.
#[derive(Debug, Clone, PartialEq)]
pub struct Over {
    pub link: Link,
    /// The file it was found to be.
    file: Option<PathBuf>,
    /// Whether a click goes there now.
    pub ready: bool,
    /// Whether one with the key held would.
    waits: bool,
    /// The view and the lines as they were. When either changes something else may be
    /// under the pointer.
    first: u64,
    stamps: Vec<Option<u64>>,
}

impl Over {
    fn new(link: Link, file: Option<PathBuf>, ready: bool, rules: &Rules, first: u64, grid: &Grid) -> Self {
        let stamps = (link.place.start.line..=link.place.end.line).map(|l| grid.stamp(l)).collect();
        let waits = !ready && matches!(&link.target, Target::Address(address) if rules.allows(address));
        Self { link, file, ready, waits, first, stamps }
    }

    pub fn still_holds(&self, first: u64, grid: &Grid) -> bool {
        self.first == first && self.stamps.iter().zip(self.link.place.start.line..).all(|(stamp, line)| *stamp == grid.stamp(line))
    }

    pub fn marks(&self, width: usize) -> impl Iterator<Item = Mark> {
        let (place, under) = (self.link.place, if self.ready { Underline::Single } else { Underline::Dotted });
        (place.start.line..=place.end.line).map(move |line| Mark { line, columns: place.columns(line, width), text: None, back: None, under: Some(under) })
    }

    pub fn state(&self) -> Value {
        let place = self.link.place;
        json!({ "leads": self.told(), "marked": self.link.marked, "ready": self.ready, "line": place.start.line, "column": place.start.column, "end_line": place.end.line, "end_column": place.end.column })
    }

    /// Whether it says more than the text under the pointer does.
    pub fn is_news(&self) -> bool {
        self.ready || self.link.marked
    }

    /// Where it leads, and how one gets there if a click alone does not do it.
    pub fn told_in_bar(&self) -> String {
        let hint = if self.waits { "{key}+click to open".replace("{key}", if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" }) + "  " } else { String::new() };
        hint + &self.told()
    }

    /// Where it leads, before anyone goes there.
    pub fn told(&self) -> String {
        match (&self.link.target, &self.file) {
            (Target::Address(address), _) => links::shown(address),
            (Target::File(reading), file) => {
                let path = file.as_ref().map_or(reading.path.clone(), |f| f.display().to_string());
                links::shown(&reading.line.map_or(path.clone(), |l| format!("{path}:{l}")))
            }
        }
    }
}

/// What came of a look at the disk.
#[derive(Debug)]
pub enum News {
    /// Of the ways to read what is at a place, the first that is a file.
    Over(ContentId, Place, Option<(Link, PathBuf)>),
    /// What there is to do with a file that was clicked.
    Open(WindowId, Result<(PathBuf, Reading, What), String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Folder,
    Text,
    Other,
}

/// How an editor is told of a line, and whether it has a window of its own.
struct Editor {
    names: &'static [&'static str],
    arguments: &'static [&'static str],
    windowed: bool,
}

const EDITORS: [Editor; 5] = [
    Editor { names: &["vi", "vim", "nvim", "nano", "emacs", "emacsclient", "micro", "kak", "joe", "ne", "less", "view"], arguments: &["+{line}", "{file}"], windowed: false },
    Editor { names: &["hx", "helix"], arguments: &["{file}:{line}:{column}"], windowed: false },
    Editor { names: &["code", "code-insiders", "codium", "vscodium", "cursor", "windsurf"], arguments: &["-g", "{file}:{line}:{column}"], windowed: true },
    Editor { names: &["subl", "zed", "zeditor"], arguments: &["{file}:{line}:{column}"], windowed: true },
    Editor { names: &["gvim", "mvim", "kate", "gedit", "gnome-text-editor", "kwrite", "mousepad", "notepad", "notepad++"], arguments: &["{file}"], windowed: true },
];

/// What opens a text file for the person, and whether that has a window of its own.
/// `own` is what they set, in which {file}, {line} and {column} may stand.
pub fn editor(own: &[String], at: &Reading) -> (Vec<String>, bool) {
    let named = || ["VISUAL", "EDITOR"].iter().filter_map(|name| std::env::var(name).ok()).find(|v| !v.trim().is_empty());
    let usual = || named().unwrap_or_else(|| if cfg!(windows) { "notepad" } else { "vi" }.into()).split_whitespace().map(String::from).collect();
    let words: Vec<String> = if own.is_empty() { usual() } else { own.to_vec() };
    let name = words.first().map_or(String::new(), |w| Path::new(w).file_stem().map_or(String::new(), |s| s.to_string_lossy().to_lowercase()));
    let known = EDITORS.iter().find(|e| e.names.contains(&name.as_str()));
    let filled = |word: &str| word.replace("{line}", &at.line.unwrap_or(1).to_string()).replace("{column}", &at.column.unwrap_or(1).to_string()).replace("{file}", &at.path);
    let windowed = known.is_some_and(|e| e.windowed);
    if words.iter().any(|w| w.contains("{file}")) {
        return (words.iter().map(|w| filled(w)).collect(), windowed);
    }
    let plain = ["{file}"];
    let arguments = known.filter(|_| at.line.is_some()).map_or(&plain[..], |e| e.arguments);
    (words.iter().cloned().chain(arguments.iter().map(|w| filled(w))).collect(), windowed)
}

/// Whether an editor is known to run in the terminal until the file is closed. Some of them
/// can be told to hand it to a window and end.
pub fn stays(words: &[String]) -> bool {
    let name = words.first().map_or(String::new(), |w| Path::new(w).file_stem().map_or(String::new(), |s| s.to_string_lossy().to_lowercase()));
    EDITORS.iter().any(|e| !e.windowed && e.names.contains(&name.as_str())) && !words.iter().any(|w| matches!(w.as_str(), "-g" | "-n" | "--no-wait"))
}

/// What makes an editor with a window of its own wait until the file is closed there. Without
/// it they hand the file over and end at once.
const WAITS: [(&[&str], &[&str]); 8] = [
    (&["code", "code-insiders", "codium", "vscodium", "cursor", "windsurf"], &["--wait"]),
    (&["subl", "zed", "zeditor"], &["--wait"]),
    (&["gvim", "mvim"], &["-f"]),
    (&["kate"], &["--block"]),
    (&["gedit"], &["--wait"]),
    (&["gnome-text-editor"], &["--standalone"]),
    (&["mousepad"], &["--disable-server"]),
    (&["kwrite", "notepad"], &[]),
];

/// Has an editor end no sooner than the file is closed, and says whether that is so.
pub fn waiting(mut words: Vec<String>) -> (Vec<String>, bool) {
    let name = words.first().map_or(String::new(), |w| Path::new(w).file_stem().map_or(String::new(), |s| s.to_string_lossy().to_lowercase()));
    let Some((_, own)) = WAITS.iter().find(|w| w.0.contains(&name.as_str())) else { return (words, false) };
    if !own.iter().any(|w| words.iter().any(|o| o == w)) {
        words.splice(1..1, own.iter().map(|w| w.to_string()));
    }
    (words, true)
}

/// The file that is meant by a path in the output, if that is on this machine. On
/// Windows a look at a network path would sign in to its server.
fn resolved(path: &str, base: Option<&Path>) -> Option<PathBuf> {
    let path = expanded(path);
    let path = if path.is_absolute() { path } else { base?.join(path) };
    system::is_local(&path).then(|| path.components().collect())
}

/// The first of these that is there.
fn found(links: Vec<Link>, base: Option<&Path>) -> Option<(Link, PathBuf)> {
    links.into_iter().find_map(|link| {
        let Target::File(reading) = &link.target else { return None };
        let path = resolved(&reading.path, base).filter(|p| p.symlink_metadata().is_ok())?;
        Some((link, path))
    })
}

/// What a file is, by how it begins. Its name says nothing: one that looks like a
/// picture may be a program.
fn what(path: &Path) -> std::io::Result<What> {
    let about = std::fs::metadata(path)?;
    if about.is_dir() {
        return Ok(What::Folder);
    }
    // A pipe would keep us waiting.
    if !about.is_file() {
        return Ok(What::Other);
    }
    let mut start = Vec::new();
    std::fs::File::open(path)?.take(4096).read_to_end(&mut start)?;
    Ok(if start.contains(&0) { What::Other } else { What::Text })
}

/// What the desktop gave for a click, with which another program may come before us.
pub type Token = Option<String>;

/// Where a program finds its token, on Wayland and on X11.
const TOKENS: [&str; 2] = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"];

/// Starts a program that lives on without us. What it was given is told if it fails.
pub fn start(words: Vec<String>, token: Token, failed: impl FnOnce(String) + Send + 'static) -> Result<()> {
    start_and(words, token, |problem| {
        if let Some(problem) = problem {
            failed(problem);
        }
    })
}

/// The same, and tells when it has ended, with what was wrong if anything.
pub fn start_and(words: Vec<String>, token: Token, ended: impl FnOnce(Option<String>) + Send + 'static) -> Result<()> {
    let (name, rest) = words.split_first().context("Cannot open this link: no program is set to open it")?;
    let mut command = Command::new(name);
    command.args(rest).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    ori_pty::as_before(&mut command);
    // Ours is used up, and it is for us alone which drivers we load.
    for name in TOKENS.into_iter().chain(drivers::chosen()) {
        command.env_remove(name);
    }
    if let Some(token) = token {
        command.envs(TOKENS.map(|name| (name, token.as_str())));
    }
    let mut child = command.spawn().with_context(|| format!("Could not start program \"{name}\""))?;
    let name = name.clone();
    // Waited for, or it would stay in the list of processes for as long as we run.
    std::thread::Builder::new().name("opened".into()).spawn(move || {
        let failed = child.wait().ok().filter(|code| !code.success());
        ended(failed.map(|code| format!("Could not open the link: {name} failed (error code {code})")));
    })?;
    Ok(())
}

/// What is known of links while the pointer moves.
#[derive(Default)]
pub struct Links {
    /// Where the pointer was when links were last looked for, and whether a click counted.
    pointed: Option<(ContentId, Place, bool)>,
    /// What finds addresses of the kinds that open. Made when it is first needed.
    addresses: Option<(Vec<String>, Option<Regex>)>,
    /// What starts once the desktop gave its token.
    waiting: Vec<(AsyncRequestSerial, Starting)>,
}

type Starting = Box<dyn FnOnce(Token) -> Result<()>>;

impl Links {
    pub fn addresses(&mut self, kinds: &[String]) -> Option<Regex> {
        if self.addresses.as_ref().is_none_or(|(of, _)| of != kinds) {
            self.addresses = Some((kinds.to_vec(), links::pattern(kinds)));
        }
        self.addresses.as_ref()?.1.clone()
    }
}

impl App {
    pub fn failing(&self) -> impl FnOnce(String) + Send + 'static {
        let proxy = self.proxy.clone();
        move |problem| drop(proxy.send_event(Signal::Failed(problem)))
    }

    /// Looks for a link where the pointer is. Without the key files are not looked for, as
    /// that asks the disk, and what is found only says how to go there.
    pub fn look_under(&mut self, at: usize, mods: Mods) {
        let window = &self.windows[at];
        let pane = if let (Under::Pane(pane), None, None) = (window.under, &window.overlay, window.hold) { Some(pane) } else { None };
        let Some(content) = pane.and_then(|p| self.content(p)) else { return self.unpoint(at) };
        let plain = self.settings.now.links.click == Click::Plain;
        let held = mods == KEY || mods == KEY.with(Mods::SHIFT);
        let Some(console) = self.consoles.get(&content) else { return self.unpoint(at) };
        // A program that takes the pointer gets all but this. The names of files stay its own, as
        // editors do things of theirs with such a click on a word.
        let theirs = console.gives_pointer(mods);
        if theirs && !held {
            return self.unpoint(at);
        }
        let (ready, here) = (held || plain && mods == Mods::default(), console.cell());
        if self.links.pointed == Some((content, here, ready)) {
            return;
        }
        // Within the same one nothing is new.
        let known = console.pane.over.as_ref().filter(|o| o.ready == ready && o.link.place.start <= here && here < o.link.place.end).is_some();
        self.unpoint_but(at, known.then_some(content));
        self.links.pointed = Some((content, here, ready));
        if known {
            return;
        }
        let pattern = self.links.addresses(&self.settings.now.links.kinds);
        let files = ready && !theirs && self.settings.now.links.files;
        let near = self.hosts.of(content).is_none();
        let rules = &self.settings.now.links;
        let Some(console) = self.consoles.get_mut(&content) else { return };
        let (over, readings) = console.pane.with(|t| {
            let (grid, first) = (t.grid(), console.pane.first_line(t));
            if console.pane.folds(t).at(here.line).is_some() {
                return (None, Vec::new());
            }
            let link = links::marked(grid, here).or_else(|| links::address(grid, here, pattern.as_ref()?));
            let readings = if files && near && link.is_none() { links::files(grid, here) } else { Vec::new() };
            (link.map(|l| Over::new(l, None, ready, rules, first, grid)), readings)
        });
        if over.is_some() {
            console.pane.over = over;
            return self.windows[at].refresh();
        }
        if !readings.is_empty() {
            let (base, proxy) = (console.whereabouts(), self.proxy.clone());
            // A disk may sleep, or be on a network that hangs.
            let look = move || drop(proxy.send_event(Signal::Link(News::Over(content, here, found(readings, base.as_deref())))));
            let _ = std::thread::Builder::new().name("look".into()).spawn(look);
        }
    }

    /// The pointer is on no link of this window any more.
    pub fn unpoint(&mut self, at: usize) {
        self.unpoint_but(at, None);
    }

    fn unpoint_but(&mut self, at: usize, but: Option<ContentId>) {
        let Some((content, ..)) = self.links.pointed.take().filter(|p| Some(p.0) != but) else { return };
        if self.consoles.get_mut(&content).is_some_and(|c| c.pane.over.take().is_some()) {
            self.windows[at].refresh();
        }
    }

    /// Whether a click where the pointer is goes somewhere.
    pub fn leads(&self, pane: PaneId) -> bool {
        self.content(pane).and_then(|c| self.consoles.get(&c)?.pane.over.as_ref()).is_some_and(|o| o.ready)
    }

    pub fn go_there(&mut self, event_loop: &ActiveEventLoop, at: usize, pane: PaneId) {
        let Some(over) = self.content(pane).and_then(|c| self.consoles.get(&c)?.pane.over.clone()) else { return };
        let result = match (over.link.target, over.file) {
            (Target::Address(address), _) => self.open_address(at, &address),
            (Target::File(reading), Some(file)) => self.open_file(at, file, reading),
            (Target::File(_), None) => Ok(()),
        };
        self.settle(event_loop);
        if let Err(problem) = result {
            self.fail(format!("{problem:#}"));
        }
    }

    pub fn copy_link(&mut self, pane: PaneId) {
        let Some(over) = self.content(pane).and_then(|c| self.consoles.get(&c)?.pane.over.as_ref()) else { return };
        let text = match (&over.link.target, &over.file) {
            (Target::Address(address), _) => address.clone(),
            (Target::File(reading), file) => file.as_ref().map_or(reading.path.clone(), |f| f.display().to_string()),
        };
        self.clipboards.write(crate::clipboard::Which::Clipboard, &text);
    }

    pub fn open_address(&mut self, at: usize, address: &str) -> Result<()> {
        let rules = &self.settings.now.links;
        if !rules.allows(address) {
            let kind = links::kind(address).map_or("none".into(), |k| format!("{k}:"));
            bail!("Cannot open this link: its type ({kind}) is not allowed. Check the link types setting.");
        }
        if address.chars().any(|c| c.is_control() || c.is_whitespace()) {
            bail!("Cannot open this link: it contains spaces or invisible characters and was blocked for safety");
        }
        if links::kind(address).is_some_and(|k| k.eq_ignore_ascii_case("file")) {
            // What follows these belongs to the reader of the file and not to its name.
            let end = address.find(['#', '?']).unwrap_or(address.len());
            let line = address[end..].trim_start_matches(['#', 'L']).parse().ok();
            let file = directory(&format!("file{}", &address[4..end])).context("Cannot open this link: it points to a file on another computer")?;
            return self.open_file(at, file, Reading { path: String::new(), line, column: None });
        }
        let failed = self.failing();
        let (opener, address) = (rules.opener.clone(), address.to_string());
        self.with_token(at, Box::new(move |token| match opener.is_empty() {
            false => start(opener.into_iter().chain([address]).collect(), token, failed),
            true => system::hand_over(&address, token, failed),
        }))
    }

    /// Starts something that may come before our window, if the desktop lets it.
    pub fn with_token(&mut self, at: usize, run: Starting) -> Result<()> {
        if let Some(token) = self.token(at) {
            return run(Some(token));
        }
        match self.windows.get(at).and_then(|w| system::ask_for_token(&w.handle)) {
            Some(asked) => {
                self.links.waiting.push((asked, run));
                Ok(())
            }
            None => run(None),
        }
    }

    pub fn token_came(&mut self, asked: AsyncRequestSerial, token: String) {
        if let Some(found) = self.links.waiting.iter().position(|w| w.0 == asked) {
            let result = self.links.waiting.remove(found).1(Some(token));
            self.fail_if(result);
        }
    }

    /// Opens what is at a place in the text of the pane that has the keyboard.
    pub fn open_at(&mut self, at: usize, place: Place) -> Result<()> {
        let pattern = self.links.addresses(&self.settings.now.links.kinds);
        let console = self.console(at, &Values::new())?;
        let (link, readings) = console.pane.with(|t| {
            let link = links::marked(t.grid(), place).or_else(|| links::address(t.grid(), place, pattern.as_ref()?));
            (link, links::files(t.grid(), place))
        });
        match link.map(|l| l.target) {
            Some(Target::Address(address)) => self.open_address(at, &address),
            _ => self.open_first(at, readings),
        }
    }

    /// Opens the file that words mean.
    pub fn open_words(&mut self, at: usize, words: &str) -> Result<()> {
        self.open_first(at, links::paths(words))
    }

    fn open_first(&mut self, at: usize, readings: Vec<Link>) -> Result<()> {
        let here = self.beside_meant(at, &Values::new())?;
        if let Some(host) = here.host {
            bail!("Cannot open this file: its name comes from the remote host {host}, not this computer");
        }
        let base = self.console(at, &Values::new())?.whereabouts();
        let (window, proxy) = (self.windows[at].id, self.proxy.clone());
        std::thread::Builder::new().name("look".into()).spawn(move || {
            let result = match found(readings, base.as_deref()) {
                Some((Link { target: Target::File(reading), .. }, file)) => what(&file).map(|w| (file, reading, w)).map_err(|e| e.to_string()),
                _ => Err("no file with that name exists on this computer".into()),
            };
            drop(proxy.send_event(Signal::Link(News::Open(window, result))));
        })?;
        Ok(())
    }

    /// Finds out what a file is, and then opens it.
    fn open_file(&mut self, at: usize, file: PathBuf, reading: Reading) -> Result<()> {
        let (window, proxy) = (self.windows[at].id, self.proxy.clone());
        std::thread::Builder::new().name("look".into()).spawn(move || {
            let result = what(&file).map_err(|e| format!("{}: {e}", file.display())).map(|w| (file, reading, w));
            drop(proxy.send_event(Signal::Link(News::Open(window, result))));
        })?;
        Ok(())
    }

    pub fn linked(&mut self, event_loop: &ActiveEventLoop, news: News) {
        match news {
            News::Over(content, here, found) => {
                // The pointer may be elsewhere by now.
                let Some((_, _, ready)) = self.links.pointed.filter(|p| (p.0, p.1) == (content, here)) else { return };
                let (Some((link, file)), Some(console)) = (found, self.consoles.get_mut(&content)) else { return };
                let rules = &self.settings.now.links;
                let over = console.pane.with(|t| Over::new(link, Some(file), ready, rules, console.pane.first_line(t), t.grid()));
                console.pane.over = Some(over);
                let window = self.session.showing(content).map(|(_, s)| s.window);
                if let Some(window) = self.windows.iter_mut().find(|w| Some(w.id) == window) {
                    window.shape_pointer(winit::window::CursorIcon::Pointer);
                    window.refresh();
                }
            }
            News::Open(window, result) => {
                let result = result.map_err(anyhow::Error::msg).and_then(|(file, reading, what)| self.show_file(event_loop, window, file, reading, what));
                if let Err(problem) = result {
                    self.fail(format!("{problem:#}"));
                }
            }
        }
    }

    fn show_file(&mut self, event_loop: &ActiveEventLoop, window: WindowId, file: PathBuf, reading: Reading, what: What) -> Result<()> {
        if what != What::Text {
            let failed = self.failing();
            let at = self.windows.iter().position(|w| w.id == window).unwrap_or(usize::MAX);
            return self.with_token(at, Box::new(move |token| system::reveal(&file, what == What::Folder, token, failed)));
        }
        let reading = Reading { path: file.display().to_string(), ..reading };
        let (command, windowed) = editor(&self.settings.now.links.editor, &reading);
        if windowed {
            let failed = self.failing();
            let at = self.windows.iter().position(|w| w.id == window).unwrap_or(usize::MAX);
            return self.with_token(at, Box::new(move |token| start(command, token, failed)));
        }
        let window = self.session.window(window).context("The window was not found. It may have been closed.")?;
        let place = Spot::Bar(window.id(), window.tabs().len());
        let spec = Spec { command, directory: file.parent().map(Path::to_path_buf), ..self.options.spec.clone() };
        self.open(event_loop, place, &spec, None).map(drop)
    }
}

pub fn commands() -> [Declared; 1] {
    let to = Schema::default().required("to", Takes::Text, "Link to a website or file, written as it appears in the pane.");
    [act("link.open", "Opens a link or file as if it were clicked", "Scripting", Effect::Risks, to, |app, _, at, given: &Values| {
        let to = given.get("to").and_then(Value::as_str).unwrap_or_default();
        if links::kind(to).is_some_and(|k| k.len() > 1) && to.contains(':') && !Path::new(to).is_absolute() {
            app.open_address(at, to)?;
            return Ok(Outcome::DONE);
        }
        let base = app.beside_meant(at, &Values::new())?;
        let base = if base.host.is_none() { app.console(at, &Values::new())?.whereabouts() } else { None };
        let file = resolved(to, base.as_deref()).context("Cannot open this path: it belongs to another computer")?;
        app.open_file(at, file, Reading { path: to.into(), line: None, column: None })?;
        Ok(Outcome::DONE)
    }).needs(&[Right::Processes])]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(format!("../../.local/test/opening-{name}-{}", std::process::id()));
        std::fs::create_dir_all(root.join("sub")).unwrap();
        root.canonicalize().unwrap()
    }

    #[test]
    fn nothing_that_was_only_printed_can_start_a_program() {
        let root = folder("what");
        let write = |name: &str, bytes: &[u8]| std::fs::write(root.join(name), bytes).unwrap();
        write("run.sh", b"#!/bin/sh\necho ran\n");
        write("run.desktop", b"[Desktop Entry]\nExec=calc\n");
        write("picture.png", b"\x7fELF\0\0\0");
        write("empty", b"");
        let what = |name: &str| what(&root.join(name)).unwrap();
        // A script is text to read. What is no text is shown in its folder.
        assert_eq!([what("run.sh"), what("run.desktop"), what("picture.png"), what("empty"), what("sub")], [What::Text, What::Text, What::Other, What::Text, What::Folder]);
        assert!(super::what(&root.join("none")).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_kinds_that_are_allowed_are_opened() {
        let rules = Rules { click: Click::Key, kinds: vec!["https".into(), "mailto".into()], files: true, letters: String::new(), patterns: Patterns::new(), editor: vec![], opener: vec![] };
        for good in ["https://a.example/$(calc)&calc", "HTTPS://a.example", "mailto:a@b.example", "file:///etc/hosts"] {
            assert!(rules.allows(good), "{good}");
        }
        for bad in ["ssh://-oProxyCommand=calc", "javascript:alert(1)", "x-man-page://ls", "http://a.example", "calc.exe", "//host/share", "-a Calculator", ""] {
            assert!(!rules.allows(bad), "{bad}");
        }
    }

    #[test]
    fn the_first_reading_that_is_there_is_taken() {
        let root = folder("found");
        std::fs::write(root.join("sub/a.rs"), "").unwrap();
        let place = links::files(terminal("at sub/a.rs:12:5,").grid(), Place { line: 0, column: 5 });
        let (link, path) = found(place, Some(&root)).unwrap();
        assert_eq!((path, link.place.end.column), (root.join("sub/a.rs"), 16));
        let git = links::files(terminal("+++ b/sub/a.rs").grid(), Place { line: 0, column: 8 });
        assert_eq!(found(git, Some(&root)).unwrap().1, root.join("sub/a.rs"));
        let none = links::files(terminal("sub/b.rs").grid(), Place { line: 0, column: 2 });
        assert!(found(none.clone(), Some(&root)).is_none() && found(none, None).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn terminal(text: &str) -> ori_vt::Terminal {
        let mut t = ori_vt::Terminal::new(ori_vt::grid::Size { rows: 2, columns: 40 }, 10);
        t.advance(text.as_bytes());
        t
    }

    #[test]
    fn each_editor_is_told_of_the_line_in_its_own_way() {
        let at = |line| Reading { path: "/a b/$(x).rs".into(), line, column: Some(5) };
        let run = |own: &[&str], line| editor(&own.iter().map(|w| w.to_string()).collect::<Vec<_>>(), &at(line));
        let is = |words: &[&str], windowed| (words.iter().map(|w| w.to_string()).collect::<Vec<_>>(), windowed);
        assert_eq!(run(&["/usr/bin/nvim"], Some(3)), is(&["/usr/bin/nvim", "+3", "/a b/$(x).rs"], false));
        assert_eq!(run(&["nvim"], None), is(&["nvim", "/a b/$(x).rs"], false));
        assert_eq!(run(&["code"], Some(3)), is(&["code", "-g", "/a b/$(x).rs:3:5"], true));
        assert_eq!(run(&["unknown", "-x"], Some(3)), is(&["unknown", "-x", "/a b/$(x).rs"], false));
        assert_eq!(run(&["ed", "--at={line}", "{file}"], Some(3)), is(&["ed", "--at=3", "/a b/$(x).rs"], false));
    }

    #[test]
    fn an_editor_with_a_window_is_made_to_wait_where_that_is_known() {
        let run = |words: &[&str]| {
            let (words, waits) = waiting(words.iter().map(|w| w.to_string()).collect());
            (words.join(" "), waits)
        };
        assert_eq!(run(&["/usr/bin/code", "-g", "a:3:1"]), ("/usr/bin/code --wait -g a:3:1".into(), true));
        assert_eq!(run(&["code", "--wait", "a"]), ("code --wait a".into(), true));
        assert_eq!(run(&["gvim", "a"]), ("gvim -f a".into(), true));
        assert_eq!(run(&["notepad", "a"]), ("notepad a".into(), true));
        assert_eq!(run(&["notepad++", "a"]), ("notepad++ a".into(), false));
        assert_eq!(run(&[]), (String::new(), false));
    }

    #[test]
    fn an_editor_in_the_terminal_has_the_file_until_it_ends() {
        let stays = |words: &[&str]| stays(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        assert!(stays(&["/usr/bin/vim", "+3", "a"]) && stays(&["nano", "a"]) && stays(&["hx", "a:3"]));
        assert!(!stays(&["vim", "-g", "a"]) && !stays(&["emacsclient", "-n", "a"]) && !stays(&["code", "a"]) && !stays(&["my-editor", "a"]) && !stays(&[]));
    }
}
