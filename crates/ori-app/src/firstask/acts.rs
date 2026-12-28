//! Asks at the first start whether files with commands and ssh links are to open here, does what
//! the setting says of it, and opens them when they come.

use super::Kept;
use crate::app::App;
use crate::offering::Offer;
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::quoting::Shell;
use crate::system::{self, Handed};
use ori_core::Values;
use ori_mux::{PaneId, Place};
use serde_json::{Value, json};
use winit::event_loop::ActiveEventLoop;

const SETTING: &str = "app.default_terminal";
const QUESTION: &str = "Use this app as your default terminal?";
const ABOUT: [&str; 3] = [
    "Double-clicking .command or .tool files and clicking ssh links will open this app",
    "instead of Apple's Terminal.",
    "You can change this anytime in app settings, under Startup.",
];
const YES: &str = "Use as default";
const NO: &str = "Keep current default";
const LINK: &str = "Could not open the ssh link. Use only a username, host, and port, with no password, path, or special characters.";
const BARRED: &str = "Cannot run {file}: its permissions do not allow it. Run chmod +x followed by the file path in a shell.";
const NAME: &str = "Cannot run the file: its name or a folder name contains a line break or an invisible character. Rename the file or folder.";
const UNTYPED: &str = "The file was not run: this shell cannot treat the name of the file or a folder it is in as just a name. Rename the file or folder.";
const REFUSED: &str = "Could not change which app opens .command and .tool files and ssh links (macOS error {why}). Try again.";

/// What is to stand at a prompt.
struct Line {
    words: Vec<String>,
    /// Whether it runs there, or waits for the person.
    runs: bool,
}

/// What a file or a link comes to, or why it comes to nothing.
fn read(handed: &Handed, ssh: &[String]) -> Result<Line, String> {
    match handed {
        Handed::File(path) => {
            let name = path.display().to_string();
            if name.contains(char::is_control) {
                return Err(NAME.into());
            }
            if rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_err() {
                return Err(BARRED.replace("{file}", &name));
            }
            Ok(Line { words: vec![name], runs: true })
        }
        // Where it leads is for the person to see before anything goes there.
        Handed::Link(link) => {
            let place = system::ssh_link(link).ok_or(LINK)?;
            Ok(Line { words: ssh.iter().cloned().chain(place).collect(), runs: false })
        }
    }
}

/// Whether it stands at a prompt then. Whoever hands us another file by hand gets a window at its
/// folder.
fn is_typed(handed: &Handed) -> bool {
    match handed {
        Handed::File(path) => path.extension().is_some_and(|e| ["command", "tool"].iter().any(|own| e.eq_ignore_ascii_case(own))) && path.is_file(),
        Handed::Link(_) => true,
    }
}

impl App {
    /// Once the first picture is there.
    pub fn begin_default(&mut self) {
        self.follow_default();
        let state = self.settings.state();
        let plain = self.is_plain() && self.options.workspace.is_none() && self.options.dropdown.is_none() && !system::was_handed();
        if !plain || system::in_place().is_none() {
            return;
        }
        let shown = self.windows.iter().position(|w| w.focused).or(self.windows.len().checked_sub(1));
        let Some(at) = shown.filter(|at| self.windows[*at].overlay.is_none()) else { return };
        // One question at a start. The other one waits for the next.
        if self.asks_for_old_app(at) || Kept::read(&state) != Some(Kept::Open) {
            return;
        }
        // It counts as asked from here on, whatever comes of it.
        if let Err(why) = Kept::forget(&state) {
            return self.note(Err(why.into()));
        }
        let item = |title: &str, choice| Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice };
        let given = Values::from_iter([("id".to_string(), json!(SETTING)), ("value".to_string(), json!(true))]);
        let answers = vec![item(YES, Choice::Sure("settings.set".into(), given)), item(NO, Choice::Value(Value::Null))];
        self.open_overlay(at, Open::list(Picker::telling(QUESTION, ABOUT.map(String::from).into(), answers)), None);
    }

    /// Does what the setting says, if that is not done yet. What another app or the person has
    /// changed since is left as it is.
    pub fn follow_default(&mut self) {
        let (wanted, state) = (self.settings.now.default_terminal, self.settings.state());
        let before = match Kept::read(&state) {
            Some(Kept::Ours(before)) => Some(before),
            _ => None,
        };
        if wanted == before.is_some() {
            return;
        }
        let Some(own) = system::in_place() else { return };
        let now = system::openers();
        let is_own = |app: &String| app.eq_ignore_ascii_case(&own);
        let open_with = |apps: &[String; 2]| system::open_with(apps).map_err(|code| REFUSED.replace("{why}", &code.to_string()));
        let result = match before {
            None => {
                let before = now.map(|app| if is_own(&app) { system::USUAL.into() } else { app });
                Kept::Ours(before).write(&state).map_err(|why| why.to_string()).and_then(|()| open_with(&[own.clone(), own.clone()]))
            }
            Some([script, link]) => {
                let [script_now, link_now] = now;
                let back = [if is_own(&script_now) { script } else { script_now }, if is_own(&link_now) { link } else { link_now }];
                open_with(&back).and_then(|()| Kept::forget(&state).map_err(|why| why.to_string()))
            }
        };
        if let Err(why) = result {
            self.fail(why);
        }
    }

    /// Where the app was started for a file or a link, that goes into its first window.
    pub fn begin_handed(&mut self, pane: PaneId) {
        let Some(handed) = system::handed(is_typed) else { return };
        match read(&handed, &self.settings.now.ssh) {
            Ok(line) => self.put_line(pane, line),
            Err(why) => self.fail(why),
        }
    }

    /// Opens a window for each file or link that came.
    pub fn open_handed(&mut self, event_loop: &ActiveEventLoop) {
        while let Some(handed) = system::handed(|_| true) {
            if let Err(why) = self.open_one(event_loop, &handed) {
                self.fail(why);
            }
        }
    }

    fn open_one(&mut self, event_loop: &ActiveEventLoop, handed: &Handed) -> Result<(), String> {
        // It is of this machine, whichever one new panes are on.
        let mut given = Values::from_iter([("host".to_string(), json!(""))]);
        let line = match handed {
            Handed::File(path) if !is_typed(handed) => {
                let folder = if path.is_dir() { Some(path.as_path()) } else { path.parent() };
                given.extend(folder.map(|f| ("directory".to_string(), json!(f.display().to_string()))));
                None
            }
            _ => Some(read(handed, &self.settings.now.ssh)?),
        };
        let opened = self.spec(&given, None, None).and_then(|(spec, profile)| self.open(event_loop, Place::NewWindow, &spec, profile));
        let pane = opened.map_err(|why| format!("{why:#}"))?;
        if let Some(line) = line {
            self.put_line(pane, line);
        }
        Ok(())
    }

    /// Has it wait for the first prompt of the shell there. That has read by then what the person
    /// has set up, and stays afterwards with all that was printed.
    fn put_line(&mut self, pane: PaneId, line: Line) {
        let Some(console) = self.session.content(pane).and_then(|c| self.consoles.get_mut(&c)) else { return };
        // One that had to be changed would be another file.
        match Shell::of(&console.command).line(&line.words) {
            Some((text, false)) => console.offer = Some(Offer::new(text, line.runs, console.tells)),
            Some(_) => self.fail(NAME.into()),
            None => self.fail(UNTYPED.into()),
        }
    }
}
