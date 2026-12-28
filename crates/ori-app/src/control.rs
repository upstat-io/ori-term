//! Commands for automation and tests: see what the app shows, act as the person
//! would, and wait for things to happen. Input given here takes the same way as
//! that of a real keyboard and pointer from the moment the window has it.

use crate::app::App;
use crate::commands::{act, Declared, Gives, Outcome};
use crate::console::Consoles;
use crate::keys::Pressed;
use crate::plugins::Done;
use crate::workspace::naming_pane;
use anyhow::{Context, Result, bail};
use base64::prelude::{BASE64_STANDARD, Engine};
use ori_api::{Answer, Call, Client, Reply};
use ori_config::file::{How, replace};
use ori_core::{Effect, Kind, Right, Schema, Values};
use ori_mux::{ContentId, WindowId};
use ori_render::capture::Shot;
use ori_vt::input::{Button, Mods};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use winit::dpi::PhysicalSize;
use winit::event::{MouseScrollDelta, TouchPhase};

/// Names the socket to programs in the terminal, if there is one.
pub const VARIABLE: &str = "ORI_TERM_CONTROL";

/// A caller that is told once something is there.
pub struct Waiting {
    pub until: Instant,
    pub what: Wanted,
    pub reply: Option<Reply>,
}

pub enum Wanted {
    Text { pane: ContentId, text: String },
    /// An event, in one pane or anywhere.
    Event { id: String, pane: Option<u64> },
}

impl Waiting {
    /// Whether a pane has to tell what it prints although nobody sees it.
    pub fn hears(&self, content: ContentId) -> bool {
        match &self.what {
            Wanted::Text { pane, .. } => *pane == content,
            Wanted::Event { .. } => true,
        }
    }

    /// Answers if there is an answer. Says whether it still waits.
    pub fn check(&mut self, consoles: &Consoles, asleep: impl Fn(ContentId) -> bool, now: Instant) -> bool {
        let late = self.until <= now;
        let answer = match &self.what {
            Wanted::Text { pane, text } => match consoles.get(pane) {
                None if !asleep(*pane) => Answer::Error("The pane closed while waiting".into()),
                Some(c) if c.lines().iter().any(|l| l.contains(text)) => Answer::Result(Value::Null),
                _ if late => Answer::Error(format!("Timed out waiting for text {text:?}. Increase the wait time or check the pane output.")),
                _ => return true,
            },
            Wanted::Event { id, .. } if late => Answer::Error(format!("Timed out waiting for event {id}. Increase the wait time or check that it happens.")),
            Wanted::Event { .. } => return true,
        };
        self.end(answer)
    }

    /// Something happened. Says whether it still waits.
    pub fn told(&mut self, id: &str, payload: &Value) -> bool {
        match &self.what {
            Wanted::Event { id: wanted, pane } if wanted == id && pane.is_none_or(|p| payload["pane"] == p) => self.end(Answer::Result(payload.clone())),
            _ => true,
        }
    }

    fn end(&mut self, answer: Answer) -> bool {
        if let Some(reply) = self.reply.take() {
            reply.send(answer);
        }
        false
    }
}

const BUTTONS: [(&str, Button); 7] = [("left", Button::Left), ("middle", Button::Middle), ("right", Button::Right), ("back", Button::Back), ("forward", Button::Forward), ("tenth", Button::Tenth), ("eleventh", Button::Eleventh)];
const MODS: [(&str, Mods); 4] = [("shift", Mods::SHIFT), ("alt", Mods::ALT), ("ctrl", Mods::CTRL), ("super", Mods::SUPER)];

fn text<'a>(given: &'a Values, name: &str) -> &'a str {
    given.get(name).and_then(Value::as_str).unwrap_or_default()
}

fn number(given: &Values, name: &str) -> f64 {
    given.get(name).and_then(Value::as_f64).unwrap_or_default()
}

fn held(given: &Values) -> Mods {
    let names = given.get("mods").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    names.filter_map(|n| MODS.iter().find(|m| m.0 == n)).fold(Mods::default(), |all, m| all.with(m.1))
}

/// What is on the screen is not for the other users of the machine. A file of its
/// own takes the place of whatever has the name, so that neither the rights of an
/// older one nor a link that somebody put there decide who can read it.
pub fn write_private(path: impl AsRef<std::path::Path>, bytes: &[u8]) -> std::io::Result<()> {
    replace(path.as_ref(), bytes, How { private: true, ..How::default() })
}

/// What there is to know of a window, of a tab and of a pane without a text that stands on a
/// screen, that the person typed, selected or looks for, or that is in a list. Titles, and what a
/// program tells the terminal of itself, are none of those. Whatever is not named here is left
/// out for those who may not read screens, so something new is kept back until it is put here.
const OF_A_WINDOW: [&str; 23] = [
    "id", "title", "focused", "marked", "frames", "on_gpu", "scale", "font_size", "position", "width", "height", "cell", "pointer_hidden", "pictured", "dividers", "areas", "mode", "hidden", "dropdown", "left_out",
    // These hold more, and are looked through.
    "overlay", "tabs", "groups",
];
const OF_A_TAB: [&str; 14] = ["id", "name", "color", "background", "text_color", "title_format", "title_format_remote", "group", "active", "chosen", "zoomed", "floats", "left_out", "panes"];
/// Its name is one that a person gave, like that of a tab.
const OF_A_GROUP: [&str; 6] = ["id", "name", "color", "folded", "tabs", "left_out"];
const OF_A_PANE: [&str; 39] = [
    "id", "title", "tab_title", "program", "contexts", "running", "variables", "flags", "doing", "tmux", "directory", "watches", "news", "done", "area", "origin", "rows", "columns", "first_line", "text_steps", "shift", "lines", "cursor", "alternate", "mouse", "drops", "drags", "ended", "selected", "asleep", "focused",
    "scrollbar", "together", "left_out", "unknown",
    // What is known of one that is not restored yet.
    "profile", "host", "shell", "beside",
];

/// Says in the state of a window which groups its tabs form, and with each tab in which it is.
fn tell_groups(window: &ori_mux::Window, state: &mut Value) {
    let one = |g: &ori_mux::Group| {
        let tabs: Vec<_> = window.members(g.id()).iter().map(|t| t.id().0).collect();
        json!({ "id": g.id().0, "name": g.name(), "color": g.color(), "folded": g.is_folded(), "tabs": tabs })
    };
    state["groups"] = window.groups().iter().map(one).collect();
    let told = state.get_mut("tabs").and_then(Value::as_array_mut).into_iter().flatten();
    for (tab, state) in window.tabs().iter().zip(told) {
        state["group"] = json!(tab.group().map(|g| g.0));
    }
}

/// Leaves out of the state of a window what only those may know who may read screens, and says
/// where something is missing.
pub fn without_texts(window: &mut Value) {
    fn keep(of: &mut Value, plain: &[&str]) {
        let Value::Object(fields) = of else { return };
        let all = fields.len();
        fields.retain(|name, value| value.is_null() || plain.contains(&name.as_str()));
        if fields.len() < all {
            fields.insert("left_out".into(), json!(true));
        }
    }
    fn each<'a>(of: &'a mut Value, name: &str) -> impl Iterator<Item = &'a mut Value> {
        of.get_mut(name).and_then(Value::as_array_mut).into_iter().flatten()
    }
    keep(window, &OF_A_WINDOW);
    // That something is open can be known, and whose list it is.
    if let Some(overlay) = window.get_mut("overlay") {
        keep(overlay, &["id"]);
    }
    each(window, "groups").for_each(|group| keep(group, &OF_A_GROUP));
    for tab in each(window, "tabs") {
        keep(tab, &OF_A_TAB);
        for pane in each(tab, "panes") {
            keep(pane, &OF_A_PANE);
            // The shell may say there what was typed at the prompt.
            for context in each(pane, "contexts") {
                if context.as_object_mut().is_some_and(|c| c.remove("cmdline").is_some()) {
                    context["left_out"] = json!(true);
                }
            }
        }
    }
}

/// Takes one step after the other where `find` says. Any of them may close the window that
/// all are for, and what is left has nowhere to go then.
fn in_turn<A>(app: &mut A, steps: &[bool], find: impl Fn(&A) -> Option<usize>, mut step: impl FnMut(&mut A, usize, bool)) {
    for down in steps {
        let Some(at) = find(app) else { return };
        step(app, at, *down);
    }
}

/// A picture that was asked for while a font was still looked for. It would show empty places
/// that are filled a moment later.
pub struct Picture {
    window: WindowId,
    make: Make,
    done: Done,
}

/// Makes the answer of a picture.
type Make = Box<dyn FnOnce(&Shot) -> Result<Value> + Send>;

impl App {
    fn picture(&mut self, at: usize, make: impl FnOnce(&Shot) -> Result<Value> + Send + 'static) -> Result<Outcome> {
        let shot = self.draw(at, |window, scene, graphics| window.capture(scene, graphics))?;
        // Only drawing begins a search.
        if !self.text.is_searching() {
            return Ok(make(&shot)?.into());
        }
        let window = self.windows[at].id;
        Ok(Outcome::Later(Box::new(move |app, done| {
            app.pictures.push(Picture { window, make: Box::new(make), done });
            Ok(())
        })))
    }

    /// Takes the pictures that waited for a font, now that a search has ended.
    pub fn give_pictures(&mut self) {
        for Picture { window, make, done } in std::mem::take(&mut self.pictures) {
            let Some(at) = self.windows.iter().position(|w| w.id == window) else {
                done(Err("Could not take a screenshot because the window closed".into()));
                continue;
            };
            let shot = self.draw(at, |window, scene, graphics| window.capture(scene, graphics));
            // What was found may have shown more that no font at hand has.
            if self.text.is_searching() {
                self.pictures.push(Picture { window, make, done });
            } else {
                done(shot.and_then(|shot| make(&shot)).map_err(|error| format!("{error:#}")));
            }
        }
    }
}

pub fn commands() -> Vec<Declared> {
    let none = Schema::default;
    let pixels = || Kind::Number { min: -100_000.0, max: 100_000.0 };
    let pane = naming_pane;
    let mods = |s: Schema| s.with_default("mods", Kind::choice(&MODS.map(|m| m.0)).list(), json!([]), "Modifier keys held down during the action.");
    vec![
        act("app.state", "Returns windows, tabs, panes, and everything else on screen as structured data", "Scripting", Effect::Reads, none(), |app, _, _, _| {
            let (all, texts) = (app.tells_all(), app.tells_texts());
            let problem = app.problem();
            let problem = json!(if !all && problem == app.settings.problem() { app.settings.problem_place() } else { problem });
            let tells = crate::console::Tells { all, texts, runs: ori_pty::Question::within(crate::typing::PATIENCE) };
            let state = |w: &crate::window::Window| {
                let window = app.session.window(w.id)?;
                let mut state = w.state(window, &app.consoles, &app.asleep, &app.together, &tells);
                tell_groups(window, &mut state);
                state["problem"] = problem.clone();
                state["mode"] = json!(app.keying.mode().map(|m| &m.name));
                state["signs"] = app.signs(w.id).iter().map(|s| s.says.as_str()).collect();
                state["hidden"] = json!(w.is_hidden());
                state["dropdown"] = json!(app.dropdown.is(w.id));
                if !texts {
                    without_texts(&mut state);
                }
                Some(state)
            };
            Ok(app.windows.iter().filter_map(state).collect::<Value>().into())
        }).anywhere(),
        act("app.commands", "Returns all actions and their arguments", "Scripting", Effect::Reads, none(), |app, _, _, _| {
            let all: Vec<_> = app.registry.commands().map(|(_, c)| c).collect();
            Ok(serde_json::to_value(all)?.into())
        }).anywhere(),
        act("pane.text", "Returns the visible text in a pane as a list of rows", "Scripting", Effect::Reads, pane(none()), |app, _, at, given| Ok(json!(app.console(at, given)?.lines()).into())).needs(&[Right::Screens]),
        act(
            "pane.wait",
            "Waits until the given text appears in a pane",
            "Scripting",
            Effect::Reads,
            pane(none()).required("text", Kind::Text, "Text to wait for. It must fit on a single row.").with_default("timeout", Kind::Integer { min: 0, max: 600_000 }, 10_000, "Maximum time to wait, in milliseconds."),
            |app, _, at, given| {
                let until = Instant::now() + Duration::from_millis(number(given, "timeout") as u64);
                let id = given.get("pane").and_then(Value::as_u64).map(ori_mux::PaneId).or_else(|| app.current(at));
                let pane = id.and_then(|p| app.content(p)).context("The pane was not found. It may have been closed.")?;
                Ok(Outcome::When(Waiting { until, what: Wanted::Text { pane, text: text(given, "text").into() }, reply: None }))
            },
        ).needs(&[Right::Screens]),
        act("app.events", "Returns all events and the values each includes", "Scripting", Effect::Reads, none(), |app, _, _, _| {
            let all: Vec<_> = app.registry.events().map(|(_, e)| e).collect();
            Ok(serde_json::to_value(all)?.into())
        }).anywhere(),
        act(
            "app.wait",
            "Waits for a new event of a given kind and returns its values, ignoring earlier ones",
            "Scripting",
            Effect::Reads,
            none()
                .required("event", Kind::Text, "Kind of event, such as `tab.opened`. Call `app.events` to list all of them.")
                .with_default("pane", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the pane whose events to include. Includes events from all panes when omitted.")
                .with_default("timeout", Kind::Integer { min: 0, max: 600_000 }, 60_000, "Maximum time to wait, in milliseconds."),
            |app, _, _, given| {
                let id = text(given, "event").to_string();
                if app.registry.event(&id).is_err() {
                    bail!("Unknown event {id:?}. Check the event ID.");
                }
                if id == crate::printed::EVENT {
                    bail!("Event {id} is only sent to plugins. Use `pane.wait` to wait for text to appear.");
                }
                let until = Instant::now() + Duration::from_millis(number(given, "timeout") as u64);
                Ok(Outcome::When(Waiting { until, what: Wanted::Event { id, pane: given.get("pane").and_then(Value::as_u64) }, reply: None }))
            },
        ).gives(Gives::Event),
        act("window.picture", "Returns a screenshot of a window as base64 PNG data", "Scripting", Effect::Reads, none(), |app, _, at, _| {
            app.picture(at, |shot| Ok(json!({ "width": shot.width, "height": shot.height, "png": BASE64_STANDARD.encode(shot.png()?) })))
        }).needs(&[Right::Screens]),
        act("window.capture", "Saves a screenshot of a window to a PNG file", "Scripting", Effect::Risks, none().required("path", Kind::Path, "Path where the PNG file is saved."), |app, _, at, given| {
            let path = text(given, "path").to_string();
            app.picture(at, move |shot| {
                write_private(&path, &shot.png()?).with_context(|| format!("Could not save the screenshot to {path}"))?;
                Ok(json!({ "width": shot.width, "height": shot.height }))
            })
        }).needs(&[Right::Screens, Right::Files]),
        act(
            "graphics.stop",
            "Shuts down the GPU driver to test how the app handles failure",
            "Scripting",
            Effect::Arranges,
            none().with_default("restart", Kind::Bool, true, "Set to `true` to restart the GPU driver, or `false` to draw on the CPU from then on."),
            |app, _, _, given| {
                let gpu = &app.graphics.as_ref().context("The app is not using a graphics driver right now, so none can be stopped")?.gpu;
                // The way back is the same as after a failure.
                gpu.device.destroy();
                gpu.fail("it was stopped");
                if given["restart"] == true {
                    app.starting = None;
                }
                Ok(Outcome::DONE)
            },
        ),
        act(
            "window.resize",
            "Set window size",
            "Windows",
            Effect::Arranges,
            none().required("width", Kind::Integer { min: 1, max: 16_384 }, "Width in pixels.").required("height", Kind::Integer { min: 1, max: 16_384 }, "Height in pixels."),
            |app, _, at, given| {
                // Where the system lets us choose, there is no event for it.
                let size = PhysicalSize::new(number(given, "width") as u32, number(given, "height") as u32);
                if app.windows[at].seek(size) {
                    app.arrange(at)?;
                }
                Ok(Outcome::DONE)
            },
        ),
        act("input.text", "Types text as if from the keyboard", "Scripting", Effect::Risks, none().required("text", Kind::Text, "Text entered all at once, as from a Chinese or Japanese input method."), |app, _, at, given| {
            app.composed(at, text(given, "text"));
            Ok(Outcome::DONE)
        }).needs(&[Right::Input]),
        act("input.key", "Presses a key, with or without modifier keys, as if on the keyboard", "Scripting", Effect::Risks, none().required("keys", Kind::Keys, "Key name with any modifiers, such as `alt+f4`.").with_default("pane", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the pane whose program receives the key, even if it matches a shortcut. Sends it to the pane receiving typing when omitted."), |app, event_loop, at, given| {
            let pressed = Pressed::parse(text(given, "keys")).with_context(|| format!("Unknown key {:?}. Check the key name.", text(given, "keys")))?;
            if let Some((at, content)) = app.named(given)? {
                app.send_key_to(at, &[content], &pressed.event());
                return Ok(Outcome::DONE);
            }
            app.pressed(event_loop, at, &pressed);
            Ok(Outcome::DONE)
        }).needs(&[Right::Input]),
        act("input.hold", "Simulates holding a modifier key temporarily for key modes that end when it is released", "Scripting", Effect::Risks, none().with_default("held", Kind::Bool, true, "Set to `true` to start, or `false` to stop. Physical keys are unaffected. Stops automatically after 10 seconds or when all callers disconnect."), |app, _, _, given| {
            app.keying.lend(given["held"] == json!(true));
            Ok(Outcome::DONE)
        }).needs(&[Right::Input]).unlisted(),
        act(
            "input.mouse",
            "Moves the pointer or clicks as if using a mouse",
            "Scripting",
            Effect::Risks,
            mods(none().required("x", pixels(), "Distance from the left edge of the window, in pixels.").required("y", pixels(), "Distance from the top edge of the window, in pixels."))
                .with_default("action", Kind::choice(&["move", "press", "release", "click"]), "move", "What the mouse does at that position.")
                .with_default("button", Kind::choice(&BUTTONS.map(|b| b.0)), "left", "Mouse button to use."),
            |app, event_loop, at, given| {
                let mods = held(given);
                let button = BUTTONS.iter().find(|b| b.0 == text(given, "button")).map_or(Button::Left, |b| b.1);
                app.moved(event_loop, at, (number(given, "x"), number(given, "y")), mods);
                let steps: &[bool] = match text(given, "action") {
                    "press" => &[true],
                    "release" => &[false],
                    "click" => &[true, false],
                    _ => &[],
                };
                let window = app.windows[at].id;
                in_turn(app, steps, |app| app.windows.iter().position(|w| w.id == window), |app, at, down| app.clicked(event_loop, at, button, down, mods));
                Ok(Outcome::DONE)
            },
        ).needs(&[Right::Input]),
        act(
            "input.wheel",
            "Scroll the window at a point, like a mouse wheel or touchpad",
            "Scripting",
            // Over a program on the other screen it types arrow keys, and commands can be bound to it.
            Effect::Risks,
            mods(none().with_default("notches", Kind::Number { min: -1000.0, max: 1000.0 }, 0, "Number of wheel clicks to scroll. Positive numbers scroll up, and negative numbers scroll down."))
                .with_default("pixels", Kind::Number { min: -100_000.0, max: 100_000.0 }, 0, "Scroll distance in pixels, as from a touchpad, used instead of wheel clicks.")
                .with_default("sideways", Kind::Bool, false, "Scroll horizontally. Positive numbers then scroll left."),
            |app, event_loop, at, given| {
                let pixels = number(given, "pixels");
                let way = |by| if given["sideways"] == json!(true) { (by, 0.0) } else { (0.0, by) };
                let delta = if pixels == 0.0 {
                    let (x, y) = way(number(given, "notches"));
                    MouseScrollDelta::LineDelta(x as f32, y as f32)
                } else {
                    MouseScrollDelta::PixelDelta(way(pixels).into())
                };
                app.wheel(event_loop, at, delta, TouchPhase::Moved, held(given));
                Ok(Outcome::DONE)
            },
        ).needs(&[Right::Input]),
        // While no window has the keyboard, other programs may listen to a password being typed.
        act("input.focus", "Makes the app treat a window as focused or unfocused", "Scripting", Effect::Risks, none().with_default("focused", Kind::Bool, true, "Set to `true` to act as the active window, or `false` to act as an inactive one."), |app, _, at, given| {
            app.focus(at, given["focused"] == json!(true));
            Ok(Outcome::DONE)
        }).needs(&[Right::Input]),
    ]
}

/// Where this user's terminals keep their sockets, and what they lend to programs.
pub fn home() -> PathBuf {
    if cfg!(windows) {
        return PathBuf::from(r"\\.\pipe");
    }
    let base = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join(folder_in(&base))
}

/// The folder for this user alone. In one that all users share it has their number, or whoever
/// came first would keep the others out. Whether it is theirs is looked at where it is made.
#[cfg(unix)]
fn folder_in(base: &Path) -> String {
    use std::os::unix::fs::MetadataExt;
    let me = rustix::process::getuid().as_raw();
    let mine = |path: &Path| std::fs::metadata(path).is_ok_and(|b| b.uid() == me);
    // One that is there and theirs may have their shells behind it.
    if mine(base) || mine(&base.join("ori-term")) { "ori-term".into() } else { format!("ori-term-{me}") }
}

#[cfg(not(unix))]
fn folder_in(_: &Path) -> String {
    "ori-term".into()
}

pub fn own_path() -> PathBuf {
    home().join(format!("ori-term-{}", std::process::id()))
}

/// The terminal meant when none is named: the one this runs in, or the only one.
pub fn nearest() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os(VARIABLE) {
        return Ok(path.into());
    }
    let entries = std::fs::read_dir(home()).into_iter().flatten().flatten().map(|e| e.path());
    let found: Vec<_> = entries.filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("ori-term-")) && !ori_api::clear(p)).collect();
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => bail!("No running copy of the app can be controlled. Allow this on the settings screen under permissions, or start the app with `ori-term --control`."),
        many => bail!("More than one running copy of the app can be controlled. Choose one with `--to` and an address: \n{}", many.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")),
    }
}

/// `ori-term do [--to <socket>] [--window <id>] <command> [name=text] [name:=json]`
pub fn client(arguments: &[String]) -> Result<()> {
    let (mut path, mut window, mut command, mut given) = (None, None, None, Map::new());
    let mut arguments = arguments.iter();
    while let Some(word) = arguments.next() {
        match word.as_str() {
            "--to" => path = Some(PathBuf::from(arguments.next().context("Missing address after `--to`. Give the address of a running copy of the app.")?)),
            "--window" => window = Some(arguments.next().context("Missing window ID after `--window`. Give the ID of a window.")?.parse()?),
            _ if command.is_none() => command = Some(word.clone()),
            _ => {
                let (name, value) = word.split_once('=').with_context(|| format!("Could not read argument {word:?}. Use `name:=json` for numbers, lists, or other JSON, and `name=text` for everything else."))?;
                match name.strip_suffix(':') {
                    Some(name) => given.insert(name.into(), serde_json::from_str(value).with_context(|| format!("Could not read {value:?} as JSON. Check the JSON syntax."))?),
                    None => given.insert(name.into(), value.into()),
                };
            }
        }
    }
    let call = Call { command: command.context("No action was given after `do`. Run `ori-term do app.commands` to list all action IDs.")?, arguments: given, window, most: None };
    let path = path.map_or_else(nearest, Ok)?;
    let text = match Client::new(&path).with_context(|| format!("Could not reach the running app at {}", path.display()))?.call(&call)? {
        Answer::Error(why) => bail!(why),
        Answer::Result(Value::Null) => return Ok(()),
        Answer::Result(Value::String(text)) => text,
        Answer::Result(value) => format!("{value:#}"),
    };
    match std::io::Write::write_all(&mut std::io::stdout(), format!("{text}\n").as_bytes()) {
        // Who reads it may have seen enough, as `head` does.
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        written => Ok(written?),
    }
}

#[cfg(test)]
mod steps {
    use super::in_turn;

    /// Clicks on one of these windows, whose press closes some. Says who got what.
    fn click(mut windows: Vec<u64>, on: u64, closes: &[u64]) -> Vec<(u64, bool)> {
        let mut got = Vec::new();
        in_turn(&mut windows, &[true, false], |w| w.iter().position(|id| *id == on), |w, at, down| {
            got.push((w[at], down));
            if down {
                w.retain(|id| !closes.contains(id));
            }
        });
        got
    }

    #[test]
    fn a_click_that_closes_its_window_ends_there() {
        assert_eq!(click(vec![1, 2], 2, &[2]), [(2, true)], "the last one");
        assert_eq!(click(vec![1, 2], 1, &[1]), [(1, true)], "the next one is not let go of");
    }

    #[test]
    fn a_click_follows_its_window_when_others_close() {
        assert_eq!(click(vec![1, 2, 3], 3, &[1, 2]), [(3, true), (3, false)]);
        assert_eq!(click(vec![1], 1, &[]), [(1, true), (1, false)]);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, symlink};

    #[test]
    fn nobody_can_keep_another_user_out_of_a_folder_for_all() {
        let me = rustix::process::getuid().as_raw();
        assert_eq!(folder_in(Path::new(env!("CARGO_MANIFEST_DIR"))), "ori-term");
        // The root of the system stands for one of somebody else.
        assert_eq!(folder_in(Path::new("/")), format!("ori-term-{me}"));
    }

    #[test]
    fn groups_are_told_with_their_tabs_and_to_those_too_who_may_not_read_screens() {
        use ori_mux::{ContentId, Place, Session};
        let mut session = Session::default();
        session.open(ContentId(1), Place::NewWindow).unwrap();
        let home = session.windows()[0].id();
        for (content, at) in [(2, 1), (3, 2)] {
            session.open(ContentId(content), Place::Bar(home, at)).unwrap();
        }
        let ids: Vec<_> = session.windows()[0].tabs().iter().map(|t| t.id()).collect();
        let (group, _) = session.make_group(&ids[1..], "work".into(), Some("red".into())).unwrap();
        session.fold_group(group, true).unwrap();
        let mut state = json!({ "tabs": ids.iter().map(|t| json!({ "id": t.0 })).collect::<Value>() });
        tell_groups(&session.windows()[0], &mut state);
        assert_eq!(state["groups"], json!([{ "id": group.0, "name": "work", "color": "red", "folded": true, "tabs": [ids[1].0, ids[2].0] }]));
        assert_eq!(state["tabs"].as_array().unwrap().iter().map(|t| t["group"].as_u64()).collect::<Vec<_>>(), [None, Some(group.0), Some(group.0)]);
        // The name of a tab is told to everyone, and a group's is no other sort of name.
        let whole = state.clone();
        without_texts(&mut state);
        assert_eq!(state, whole);
        // Whatever is new in it is kept back until somebody has decided.
        state["groups"][0]["said"] = json!("hush");
        without_texts(&mut state);
        assert_eq!((state["groups"][0].get("said"), &state["groups"][0]["left_out"]), (None, &json!(true)));
    }

    #[test]
    fn what_a_person_gave_a_tab_is_told_to_those_too_who_may_not_read_screens() {
        use ori_mux::{ContentId, Place, Session, TabColors, title::{Format, Formats}};
        let mut session = Session::default();
        session.open(ContentId(1), Place::NewWindow).unwrap();
        let id = session.windows()[0].tabs()[0].id();
        session.name_tab(id, Some("mine".into())).unwrap();
        session.dress_tab(id, TabColors { stripe: Some("red".into()), back: Some("blue".into()), text: Some("white".into()) }).unwrap();
        session.format_tab(id, Formats { local: Format::read("%d"), remote: Format::read("%h") }).unwrap();
        session.make_group(&[id], "work".into(), None).unwrap();
        let window = &session.windows()[0];
        let mut state = json!({ "tabs": [crate::window::tab_state(window, &window.tabs()[0], Vec::new())] });
        tell_groups(window, &mut state);
        // What is empty is told to everyone, so a name that is missing from the list would not show.
        let empty: Vec<_> = state["tabs"][0].as_object().unwrap().iter().filter(|(_, value)| value.is_null()).map(|(name, _)| name).collect();
        assert!(empty.is_empty(), "{empty:?} have to be set here");
        let whole = state.clone();
        without_texts(&mut state);
        assert_eq!(state, whole);
    }

    #[test]
    fn a_picture_is_private_whatever_had_its_name() {
        let root = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test").join(format!("private-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let (picture, other) = (root.join("picture"), root.join("other"));
        let write = |bytes: &[u8]| write_private(picture.to_str().unwrap(), bytes).unwrap();
        std::fs::write(&other, "theirs").unwrap();
        // An older one that all may read, and a link to a file of somebody else.
        std::fs::write(&picture, "old").unwrap();
        write(b"new");
        assert_eq!((std::fs::read(&picture).unwrap(), std::fs::metadata(&picture).unwrap().mode() & 0o777), (b"new".to_vec(), 0o600));
        std::fs::remove_file(&picture).unwrap();
        symlink(&other, &picture).unwrap();
        write(b"mine");
        assert_eq!((std::fs::read(&other).unwrap(), std::fs::read(&picture).unwrap()), (b"theirs".to_vec(), b"mine".to_vec()));
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
