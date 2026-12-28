//! What the app can do, and the keys that do it, as data.

use crate::app::App;
use crate::chrome::Sign;
use crate::clipboard::Which;
use crate::control::Waiting;
use crate::plugins::Done;
use crate::timers::Timer;
use ori_core::{Command, Effect, Event, Kind, Owner, Registry, Right, Schema, Setting, Values};
use ori_mux::WindowId;
use serde::Serialize;
use serde_json::{Value, json};
use winit::event_loop::ActiveEventLoop;
use winit::window::Fullscreen;

#[cfg(test)]
#[path = "circle.rs"]
mod circle;

/// Runs a command on a window, given by its place in the app's list.
pub type Run = fn(&mut App, &ActiveEventLoop, usize, &Values) -> anyhow::Result<Outcome>;

/// What a command would end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ends {
    /// What runs in a pane, which stays.
    Program,
    Pane,
    Tab,
    /// All tabs of a group.
    Group,
    Window,
    App,
}

/// What a command answers with, if one of its arguments names that. Then it takes what the
/// declaration of the named one says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gives {
    /// The next event of the kind in `event`.
    Event,
    /// The value of the setting in `id`.
    Setting,
}

/// What else there is to say about a command. It stands where the command is declared, so
/// that whoever goes by it knows no command by name.
#[derive(Debug, Clone, Copy)]
pub struct Traits {
    /// What a plugin must have been allowed to run it.
    pub rights: &'static [Right],
    /// What it needs beyond that, judged by what it is given.
    pub further: fn(&Values) -> Option<Right>,
    pub gives: Option<Gives>,
    /// Refuses what the plugin of this name may not do, whatever its rights.
    pub guard: fn(&str, &Values) -> Result<(), String>,
    pub ends: Option<Ends>,
    /// It works on an open list or the settings, which any other command closes.
    pub keeps_overlay: bool,
    /// It is nothing to choose from a list: it only answers, or has to be told what is meant.
    pub unlisted: bool,
    /// It needs no window.
    pub anywhere: bool,
    /// Its answer has passwords in it that are left out for those who may not start programs.
    pub leaves_out: bool,
    /// What it places comes with the code of the plugin that asks for it: while that loads, calls
    /// are held back. This puts them in the place of all that the plugin had placed before.
    pub with_code: Option<fn(&mut App, &str, &[Values])>,
    /// The command whose calls it takes back, those too that are still held.
    pub undoes: Option<&'static str>,
}

impl Default for Traits {
    fn default() -> Self {
        Self { rights: &[], further: |_| None, gives: None, guard: |_, _| Ok(()), ends: None, keeps_overlay: false, unlisted: false, anywhere: false, leaves_out: false, with_code: None, undoes: None }
    }
}

/// A command as the part of the app that has it declares it.
pub struct Declared {
    pub command: Command<Handler>,
}

/// The id, title and category of a command, what it may do, what it takes, and how it runs.
pub fn act(id: &str, title: &str, category: &str, effect: Effect, arguments: Schema, run: Run) -> Declared {
    let handler = Handler::App(run, Traits::default());
    Declared { command: Command { id: id.into(), title: title.into(), category: category.into(), effect, arguments, handler } }
}

impl Declared {
    fn with(mut self, change: impl FnOnce(&mut Traits)) -> Self {
        if let Handler::App(_, traits) = &mut self.command.handler {
            change(traits);
        }
        self
    }

    pub fn needs(self, rights: &'static [Right]) -> Self {
        self.with(|t| t.rights = rights)
    }

    pub fn needs_for(self, further: fn(&Values) -> Option<Right>) -> Self {
        self.with(|t| t.further = further)
    }

    pub fn gives(self, what: Gives) -> Self {
        self.with(|t| t.gives = Some(what))
    }

    pub fn comes_with_code(self, place: fn(&mut App, &str, &[Values])) -> Self {
        self.with(|t| t.with_code = Some(place))
    }

    pub fn undoes(self, command: &'static str) -> Self {
        self.with(|t| t.undoes = Some(command))
    }

    pub fn guarded(self, guard: fn(&str, &Values) -> Result<(), String>) -> Self {
        self.with(|t| t.guard = guard)
    }

    pub fn ends(self, ends: Ends) -> Self {
        self.with(|t| t.ends = Some(ends))
    }

    pub fn keeps_overlay(self) -> Self {
        self.with(|t| t.keeps_overlay = true)
    }

    pub fn unlisted(self) -> Self {
        self.with(|t| t.unlisted = true)
    }

    pub fn anywhere(self) -> Self {
        self.with(|t| t.anywhere = true)
    }

    pub fn leaves_out(self) -> Self {
        self.with(|t| t.leaves_out = true)
    }
}

#[derive(Debug, Clone)]
pub enum Handler {
    App(Run, Traits),
    /// The plugin of this name runs it.
    Plugin(String),
}

impl Handler {
    /// Those of a plugin's command are the ones that promise the least.
    pub fn traits(&self) -> Traits {
        match self {
            Self::App(_, traits) => *traits,
            Self::Plugin(_) => Traits::default(),
        }
    }
}

/// Goes on with a command that ends later.
type Rest = Box<dyn FnOnce(&mut App, Done) -> anyhow::Result<()>>;

pub enum Outcome {
    Now(Value),
    /// The answer comes once something has happened.
    When(Waiting),
    /// The answer comes from somewhere else.
    Later(Rest),
}

impl Outcome {
    pub const DONE: Self = Self::Now(Value::Null);
}

impl From<Value> for Outcome {
    fn from(value: Value) -> Self {
        Self::Now(value)
    }
}

fn scroll(app: &mut App, at: usize, lines: i64) -> anyhow::Result<Outcome> {
    if app.console(at, &Values::new())?.pane.scroll(lines) {
        app.windows[at].handle.request_redraw();
    }
    Ok(Outcome::DONE)
}

/// What belongs to no other part: the text, the view and the window itself.
pub fn commands() -> Vec<Declared> {
    let none = Schema::default;
    let lines = || Schema::default().with_default("lines", Kind::Integer { min: -100_000, max: 100_000 }, 1, "Number of lines to scroll down. Negative values scroll up.").named_for([("Scroll up one line", json!(-1)), ("Scroll down one line", json!(1))]);
    let pages = || Schema::default().with_default("pages", Kind::Integer { min: -10_000, max: 10_000 }, 1, "Number of screenfuls to scroll down. Negative values scroll up.").named_for([("Scroll up one page", json!(-1)), ("Scroll down one page", json!(1))]);
    let points = || Schema::default().with_default("by", Kind::Number { min: -100.0, max: 100.0 }, 1.0, "Amount to add to the font size. Decimal numbers are allowed, and a negative number makes it smaller.").named_for([("Increase font size", json!(1.0)), ("Decrease font size", json!(-1.0))]);
    vec![
        act("edit.copy", "Copy", "Edit", Effect::Arranges, none(), |app, _, at, _| {
            if app.copy_over(at) || app.copy_find(at) {
                return Ok(Outcome::DONE);
            }
            let pane = &mut app.console(at, &Values::new())?.pane;
            let text = pane.selected();
            pane.selection = None;
            if let Some(text) = text {
                app.clipboards.write(Which::Clipboard, &text);
                app.windows[at].handle.request_redraw();
            }
            Ok(Outcome::DONE)
        }).needs(&[Right::Clipboard]).keeps_overlay(),
        act("edit.paste", "Paste", "Edit", Effect::Risks, none().with_default("text", Kind::Text.optional(), Value::Null, "Text to paste. Uses the clipboard when omitted.").with_default("pane", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the pane whose program receives the text. Sends it to the pane receiving typing when omitted.").with_default("hidden", Kind::Bool, false, "When true, text is typed only while the program in the pane hides what is typed, as at a password prompt. Otherwise, nothing is typed and the action fails."), |app, _, at, given| {
            if given.get("hidden").and_then(Value::as_bool) == Some(true) {
                let content = app.named(given)?.map(|(_, content)| content).or_else(|| app.current_content(at));
                let text = given.get("text").and_then(Value::as_str).map(String::from).or_else(|| app.clipboards.read(Which::Clipboard));
                app.type_hidden(content, &text.unwrap_or_default())?;
                return Ok(Outcome::DONE);
            }
            if let Some((at, content)) = app.named(given)? {
                let text = given.get("text").and_then(Value::as_str).map(String::from).or_else(|| app.clipboards.read(Which::Clipboard));
                text.into_iter().for_each(|text| app.paste_to(at, vec![content], &text));
                return Ok(Outcome::DONE);
            }
            let given = given.get("text").and_then(Value::as_str).map(String::from);
            let types = app.windows[at].overlay.is_some() || app.is_finding(at);
            if given.is_none() && !types && app.current_content(at).is_some_and(|c| app.tells_of_paste(c, Which::Clipboard)) {
                return Ok(Outcome::DONE);
            }
            if let Some(text) = given.or_else(|| app.clipboards.read(Which::Clipboard))
                && !app.type_over(at, &text)
                && !app.type_find(at, &text)
            {
                app.paste(at, None, &text);
            }
            Ok(Outcome::DONE)
        }).needs(&[Right::Input]).needs_for(|given| given.get("text").is_none_or(Value::is_null).then_some(Right::Clipboard)).keeps_overlay(),
        act("view.scroll_lines", "Scroll by lines", "View", Effect::Arranges, lines(), |app, _, at, given| {
            scroll(app, at, given["lines"].as_i64().unwrap_or(0))
        }),
        act("view.scroll_pages", "Scroll by pages", "View", Effect::Arranges, pages(), |app, _, at, given| {
            let rows = app.console(at, &Values::new())?.size().1 as i64;
            scroll(app, at, given["pages"].as_i64().unwrap_or(0) * rows)
        }),
        act("view.scroll_top", "Scroll to top", "View", Effect::Arranges, none(), |app, _, at, _| scroll(app, at, i64::MIN)),
        act("view.scroll_bottom", "Scroll to bottom", "View", Effect::Arranges, none(), |app, _, at, _| scroll(app, at, i64::MAX)),
        act("view.font_size", "Adjust font size", "View", Effect::Arranges, points(), |app, _, at, given| {
            let size = app.windows[at].font_size + given["by"].as_f64().unwrap_or(0.0) as f32;
            app.set_font_size(at, size)?;
            Ok(Outcome::DONE)
        }),
        act("view.font_size_reset", "Reset font size", "View", Effect::Arranges, none(), |app, _, at, _| {
            app.set_font_size(at, app.settings.now.text_size)?;
            Ok(Outcome::DONE)
        }),
        act("window.fullscreen", "Enter or exit full screen", "Windows", Effect::Arranges, none(), |app, _, at, _| {
            let handle = &app.windows[at].handle;
            handle.set_fullscreen(if handle.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) });
            Ok(Outcome::DONE)
        }),
        act("window.solid", "Make this window opaque or restore opacity", "Windows", Effect::Arranges, none(), |app, _, at, _| {
            app.windows[at].solid ^= true;
            app.windows[at].follow_ground();
            Ok(Outcome::DONE)
        }),
        act("window.maximize", "Maximize or restore window", "Windows", Effect::Arranges, none(), |app, _, at, _| {
            let handle = &app.windows[at].handle;
            handle.set_maximized(!handle.is_maximized());
            Ok(Outcome::DONE)
        }),
        act("window.minimize", "Minimize window", "Windows", Effect::Arranges, none(), |app, _, at, _| {
            // That one is in no list to be brought back from.
            if app.dropdown.is(app.windows[at].id) {
                app.hide_dropdown();
            } else {
                app.windows[at].handle.set_minimized(true);
            }
            Ok(Outcome::DONE)
        }),
        act("app.quit", "Quit app", "App", Effect::Risks, none(), |app, event_loop, _, _| {
            app.quit(event_loop)?;
            Ok(Outcome::DONE)
        }).ends(Ends::App).anywhere(),
    ]
}

/// What a part of the app adds to it. Keys, output and drawing do not go by these: they call
/// what they need themselves.
pub struct Part {
    pub commands: fn() -> Vec<Declared>,
    pub events: fn() -> Vec<Event>,
    pub settings: fn() -> Vec<Setting>,
    pub timers: &'static [Timer],
    /// What it says in the status bar of a window.
    pub sign: Option<fn(&App, WindowId) -> Option<Sign>>,
}

impl Part {
    pub const NONE: Self = Self { commands: Vec::new, events: Vec::new, settings: Vec::new, timers: &[], sign: None };
}

/// All that the parts declare.
pub fn declared(parts: &[Part]) -> Registry<Handler> {
    let mut registry = Registry::default();
    for part in parts {
        for Declared { command } in (part.commands)() {
            registry.add_command(&Owner::App, command).expect("built-in commands have ids of their own");
        }
        for setting in (part.settings)() {
            registry.add_setting(&Owner::App, setting).expect("built-in settings have ids of their own and allowed defaults");
        }
        for event in (part.events)() {
            registry.add_event(&Owner::App, event).expect("built-in events have ids of their own");
        }
    }
    registry
}

/// The registry as the app has it.
#[cfg(test)]
pub fn registry() -> Registry<Handler> {
    declared(crate::parts::PARTS)
}
