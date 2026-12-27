//! Key modes: for a while, keys mean something else. A mode comes from the settings or
//! from a plugin. It says what becomes of the keys it has no use for, and no mode can
//! keep the keyboard for good: Escape ends it, or a key of its own that has to be there.

use crate::app::App;
use crate::bindings::{self, Binding, Found, Now, When};
use crate::choice::words;
use crate::commands::{act, Declared, Handler, Outcome};
use crate::keys::Chord;
use crate::outside::Maker;
use crate::selecting;
use crate::views;
use anyhow::{Context, bail};
use ori_core::{Effect, Event, Kind, Registry, Schema, Values};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const LEAVE: &str = "keys.leave";
pub const CHANGED: &str = "keys.mode_changed";
const BEGUN: &str = "keys.begun";

words! {
    /// What becomes of keys that a mode has no use for.
    #[derive(Default)]
    enum Others {
        #[default]
        Nothing = "nothing",
        Usual = "usual",
        /// The usual, but nothing reaches the program.
        Commands = "commands",
        Program = "program",
    }
}

/// How it is written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Given {
    keys: Values,
    #[serde(default)]
    title: String,
    #[serde(default)]
    others: Others,
    #[serde(default)]
    once: bool,
    #[serde(default)]
    timeout: f64,
    #[serde(default)]
    keep: Vec<String>,
    #[serde(default)]
    while_held: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mode {
    pub name: String,
    pub title: String,
    bindings: Vec<Binding>,
    others: Others,
    pub once: bool,
    timeout: Option<Duration>,
    /// Commands whose usual keys run them all the same.
    pub keep: Vec<String>,
    /// Whether it ends once no modifier key is down.
    pub while_held: bool,
    /// When it ends if no key comes.
    pub until: Option<Instant>,
    /// Whose keys they are. They do no more than that one may.
    pub maker: Maker,
}

/// A mode as it is written, and by their keys the bindings in it that are wrong.
pub fn read(registry: &Registry<Handler>, name: &str, given: &Value) -> Result<(Mode, Vec<(String, String)>), String> {
    let given = Given::deserialize(given).map_err(|e| e.to_string())?;
    let (bindings, wrong) = bindings::all(registry, &given.keys, false, &[]);
    let leaves = |b: &Binding| b.command.as_deref() == Some(LEAVE) && b.when == When::Always;
    if given.others == Others::Program && !bindings.iter().any(leaves) {
        return Err(format!("This key mode passes every key, even Escape, to the program in the pane, leaving no way out. Add a key that runs `{LEAVE}`."));
    }
    for command in &given.keep {
        registry.command(command).map_err(|e| e.to_string())?;
    }
    let timeout = Some(given.timeout).filter(|t| *t > 0.0).map(|t| Duration::from_secs_f64(t.min(3600.0)));
    let title = if given.title.is_empty() { name.into() } else { given.title };
    Ok((Mode { name: name.into(), title, bindings, others: given.others, once: given.once, timeout, keep: given.keep, while_held: given.while_held, until: None, maker: Maker::Person }, wrong))
}

/// Where something stands, and what is wrong with it.
pub type Problems = Vec<(Vec<String>, String)>;

/// All modes in the settings, and what is wrong with them.
pub fn read_all(registry: &Registry<Handler>, given: &Values) -> (BTreeMap<String, Mode>, Problems) {
    let (mut modes, mut problems) = (BTreeMap::new(), Vec::new());
    // The person's keys for a mode of ours are added to those it has.
    let mut all = given.clone();
    let (own, mut ours) = (all.remove(selecting::MODE), selecting::mode());
    if let Some(Value::Object(own)) = own {
        for (field, value) in own {
            match (&mut ours[&field], value) {
                (Value::Object(keys), Value::Object(own)) => keys.extend(own),
                (field, value) => *field = value,
            }
        }
    }
    all.insert(selecting::MODE.into(), ours);
    for (name, given) in &all {
        match read(registry, name, given) {
            Ok((mode, wrong)) => {
                problems.extend(wrong.into_iter().map(|(keys, what)| (vec![name.clone(), "keys".into(), keys], what)));
                modes.insert(name.clone(), mode);
            }
            Err(what) => problems.push((vec![name.clone()], what)),
        }
    }
    (modes, problems)
}

/// What a mode has a key do.
#[derive(Debug, PartialEq)]
pub enum Does {
    Run(String, Values),
    Leave,
    /// More keys have to follow.
    Wait(Chord),
    Nothing,
    /// The mode has no say in it.
    Usual,
    Program,
}

impl Mode {
    /// Counts the time anew after which it ends without a key.
    pub fn begin(&mut self, now: Instant) {
        self.until = self.timeout.map(|t| now + t);
    }

    /// Whether what runs nothing is kept from the program.
    pub fn is_deaf(&self) -> bool {
        matches!(self.others, Others::Nothing | Others::Commands)
    }

    pub fn key(&self, before: &[Chord], pressed: impl Iterator<Item = Chord> + Clone, now: Now) -> Does {
        // What was begun may be of the usual keys.
        let begun = !before.is_empty() && self.bindings.iter().any(|b| b.chords.starts_with(before));
        let escape = Chord::parse("escape");
        match bindings::find(&self.bindings, before, pressed.clone(), now) {
            (Found::Bound(b), _) => b.command.clone().map_or(Does::Program, |c| Does::Run(c, b.arguments.clone())),
            (Found::Begun, last) => last.map_or(Does::Nothing, Does::Wait),
            (Found::Nothing, _) if begun => Does::Nothing,
            // A key that is given to the program by `false`.
            (Found::Nothing, _) if before.is_empty() && pressed.clone().any(|c| self.bindings.iter().any(|b| b.command.is_none() && b.chords == [c])) => Does::Program,
            (Found::Nothing, _) => match self.others {
                Others::Program => Does::Program,
                _ if pressed.clone().any(|c| Some(c) == escape) => Does::Leave,
                Others::Usual | Others::Commands => Does::Usual,
                Others::Nothing => Does::Nothing,
            },
        }
    }
}

impl App {
    /// Enters a mode of the settings.
    pub fn enter(&mut self, name: &str) -> anyhow::Result<()> {
        let mode = self.settings.modes.get(name).with_context(|| format!("No key mode named {name} is defined in the settings file. Check the name or add it there."))?.clone();
        self.enter_mode(mode);
        Ok(())
    }

    /// Enters one of the settings by its name, or one whose keys are given here.
    pub fn enter_given(&mut self, given: &Values) -> anyhow::Result<()> {
        let name = given.get("name").and_then(Value::as_str).unwrap_or_default();
        if given.get("keys").is_none_or(Value::is_null) {
            return self.enter(name);
        }
        let mut given = given.clone();
        given.remove("name");
        let (mode, wrong) = read(&self.registry, name, &given.into()).map_err(anyhow::Error::msg)?;
        if let Some((keys, what)) = wrong.first() {
            bail!("{keys}: {what}");
        }
        self.enter_mode(Mode { maker: self.outside.maker(), ..mode });
        Ok(())
    }

    fn enter_mode(&mut self, mode: Mode) {
        let name = mode.name.clone();
        let before = self.keying.enter(mode).map(|m| m.name);
        if before.as_deref() == Some(selecting::MODE) && name != selecting::MODE {
            self.stop_carets();
        }
        self.windows.iter_mut().for_each(|w| w.refresh());
        if before.as_ref() != Some(&name) {
            self.emit(CHANGED, &json!({ "mode": name }));
        }
    }

    pub fn leave_mode(&mut self) {
        if let Some(mode) = self.keying.leave() {
            self.mode_ended(&mode);
        }
    }

    /// What follows once a mode is no longer on.
    pub fn mode_ended(&mut self, mode: &Mode) {
        if mode.name == selecting::MODE {
            self.stop_carets();
        }
        self.windows.iter_mut().for_each(|w| w.refresh());
        self.emit(CHANGED, &json!({ "mode": null }));
    }

    /// Ends a mode of a plugin that is gone or has other code now.
    pub fn leave_mode_of(&mut self, plugin: &str) {
        if self.keying.mode().is_some_and(|m| matches!(&m.maker, Maker::Plugin(name) if name == plugin)) {
            self.leave_mode();
        }
    }

    /// Turns on what a plugin asked for while it was loading. Of several the last counts.
    pub fn enter_mode_of(&mut self, plugin: &str, modes: &[Values]) {
        let Some(mut given) = modes.last().cloned() else { return };
        let ready = self.registry.prepare("keys.enter", &mut given).map(drop).map_err(Into::into);
        let result = ready.and_then(|()| self.on_behalf(Maker::Plugin(plugin.into()), |app| app.enter_given(&given)));
        self.note(result);
    }

    pub fn end_mode_in_time(&mut self) {
        if self.keying.mode().and_then(|m| m.until).is_some_and(|u| u <= Instant::now()) {
            self.leave_mode();
        }
    }

    /// Tells of the first keys of several, for those that show what may follow.
    pub fn tell_begun(&mut self) {
        if let Some(keys) = self.keying.news()
            && self.is_told(BEGUN)
        {
            self.emit(BEGUN, &json!({ "keys": keys }));
        }
    }
}

pub fn events() -> Vec<Event> {
    let event = |id: &str, help: &str, payload| Event { id: id.into(), help: help.into(), payload };
    vec![
        event(CHANGED, "Sent when a key mode turns on or off.", Schema::default().required("mode", Kind::Text.optional(), "Name of the current key mode. No value if normal keys are active.")),
        event(BEGUN, "Sent when the first part of a key sequence is typed. Sent again with empty text when the sequence finishes or is canceled.", Schema::default().required("keys", Kind::Text, "Keys typed so far in the key sequence. Empty once it ends.")),
    ]
}

/// The modes in the settings are for everyone.
fn own_mode(plugin: &str, given: &Values) -> Result<(), String> {
    if given.get("keys").is_none_or(Value::is_null) { Ok(()) } else { views::check(plugin, given, "name") }
}

pub fn commands() -> Vec<Declared> {
    let any = || Kind::Map { of: Box::new(Kind::Any) };
    let enter = Schema::default()
        .required("name", Kind::Text, "Name of a key mode defined in settings, or any name when this call provides its own keys.")
        .with_default("keys", any().optional(), Value::Null, "Keys and the actions they run, using the `input.keys` format, to create a key mode on the spot.")
        .with_default("title", Kind::Text, "", "Text shown in the status bar while the key mode is active.")
        .with_default("others", Kind::choice(Others::WORDS), "nothing", "For keys not in the key mode: `nothing` ignores them; `usual` works normally; `commands` runs shortcuts only; `program` sends them to the pane's program.")
        .with_default("once", Kind::Bool, false, "Leave the key mode after a single key press.")
        .with_default("timeout", Kind::Number { min: 0.0, max: 3600.0 }, 0, "Leave the key mode after this many idle seconds. Use 0 to keep it active.")
        .with_default("keep", Kind::Text.list(), json!([]), "IDs of actions whose shortcuts keep working in the key mode, such as `edit.paste`.")
        .with_default("while_held", Kind::Bool, false, "Leave the key mode as soon as no modifier key is held or the window is no longer active.");
    vec![
        act("keys.enter", "Turns on a key mode from the settings or one given in the call", "Scripting", Effect::Risks, enter, |app, _, _, given| {
            app.enter_given(given)?;
            Ok(Outcome::DONE)
        }).guarded(own_mode),
        act(LEAVE, "Exit key mode", "View", Effect::Arranges, Schema::default(), |app, _, _, _| {
            app.leave_mode();
            Ok(Outcome::DONE)
        }),
        act("keys.list", "Returns all shortcuts and what each runs", "Scripting", Effect::Reads, Schema::default().with_default("mode", Kind::Text.optional(), Value::Null, "Name of a key mode. Uses the active key mode when omitted, or the normal shortcuts if none is active."), |app, _, _, given| {
            let bindings = match given.get("mode").and_then(Value::as_str) {
                Some(name) => {
                    let on = app.keying.mode().filter(|m| m.name == name);
                    &on.or_else(|| app.settings.modes.get(name)).with_context(|| format!("Unknown key mode {name}. Check the key mode name."))?.bindings
                }
                None => app.keying.mode().map_or(&app.settings.bindings, |m| &m.bindings),
            };
            let all = app.tells_all();
            Ok(bindings.iter().map(|b| told(&app.registry, b, all)).collect::<Value>().into())
        }).leaves_out(),
    ]
}

/// A key and what it runs. What that is told may be a password, and is left out unless `all` may be
/// known.
pub fn told(registry: &Registry<Handler>, b: &Binding, all: bool) -> Value {
    let row = |id: &String| crate::overlay::row_of(registry, id, &b.arguments).map(|r| r.0);
    let title = b.command.as_ref().and_then(|c| row(c).or_else(|| Some(registry.command(c).ok()?.title.clone())));
    let mut told = json!({
        "keys": b.chords.iter().map(|c| c.written()).collect::<Vec<_>>().join(" "), "printed": b.keys(), "command": b.command,
        "arguments": b.arguments, "title": title, "when": b.when.to_string(),
    });
    if !all && !b.arguments.is_empty() {
        told["arguments"] = json!({});
        told["left_out"] = json!(true);
    }
    told
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_listed_without_what_it_types_for_whoever_may_not_know() {
        let registry = crate::commands::registry();
        let given = json!({ "keys": { "p": { "run": "edit.paste", "text": "no-secret", "hidden": true }, "n": "tab.new" } });
        let (mode, wrong) = read(&registry, "m", &given).unwrap();
        assert_eq!(wrong, []);
        let list = |all: bool| mode.bindings.iter().filter(|b| b.command.is_some()).map(|b| told(&registry, b, all)).collect::<Vec<_>>();
        let of = |list: Vec<Value>, command: &str| list.into_iter().find(|b| b["command"] == command).unwrap();
        assert_eq!(of(list(true), "edit.paste")["arguments"]["text"], "no-secret");
        assert!(!json!(list(false)).to_string().contains("no-secret"));
        let paste = of(list(false), "edit.paste");
        // The hints and all others that show the keys still have what they show.
        assert_eq!((&paste["keys"], &paste["left_out"], &paste["arguments"]), (&json!("p"), &json!(true), &json!({})));
        assert!(paste["title"].is_string() && paste["printed"].is_string());
        assert!(of(list(false), "tab.new").get("left_out").is_none(), "nothing is missing there");
    }

    fn mode(given: Value) -> Result<(Mode, Vec<(String, String)>), String> {
        read(&crate::commands::registry(), "m", &given)
    }

    fn does(mode: &Mode, before: &[&str], key: &str) -> Does {
        let before: Vec<_> = before.iter().map(|k| Chord::parse(k).unwrap()).collect();
        mode.key(&before, Chord::parse(key).into_iter(), Now::default())
    }

    #[test]
    fn a_mode_says_what_becomes_of_every_key() {
        let keys = json!({ "h": { "run": "pane.resize", "side": "left" }, "g n": "tab.new", "x": false });
        let runs = |d: Does, wanted: &str| matches!(d, Does::Run(c, _) if c == wanted);
        for (others, else_) in [("nothing", Does::Nothing), ("usual", Does::Usual)] {
            let (m, wrong) = mode(json!({ "keys": keys, "others": others })).unwrap();
            assert_eq!(wrong, []);
            assert!(runs(does(&m, &[], "h"), "pane.resize"));
            assert_eq!(does(&m, &[], "g"), Does::Wait(Chord::parse("g").unwrap()));
            assert!(runs(does(&m, &["g"], "n"), "tab.new"));
            // What it began itself leads nowhere else, what others began goes on.
            assert_eq!(does(&m, &["g"], "h"), Does::Nothing);
            assert_eq!(does(&m, &["ctrl+a"], "q"), else_);
            assert_eq!((does(&m, &[], "q"), does(&m, &[], "x"), does(&m, &[], "escape")), (else_, Does::Program, Does::Leave));
        }
    }

    #[test]
    fn the_keys_for_selecting_are_the_persons_to_change() {
        let own = |given: Value| {
            let Value::Object(given) = json!({ "select": given }) else { panic!("not a table") };
            let (mut modes, problems) = read_all(&crate::commands::registry(), &given);
            assert_eq!(problems, []);
            modes.remove("select").unwrap()
        };
        let by = |d: Does| if let Does::Run(c, a) = d { format!("{c} {}", a.get("by").and_then(Value::as_str).unwrap_or_default()) } else { format!("{d:?}") };
        let plain = own(json!({}));
        assert_eq!((by(does(&plain, &[], "h")), by(does(&plain, &["g"], "g")), by(does(&plain, &[], "ctrl+shift+left"))), ("select.move left".into(), "select.move top".into(), "select.move word_left".into()));
        // What it does not name runs what it usually does, and Escape leaves.
        assert_eq!((does(&plain, &[], "z"), does(&plain, &[], "escape")), (Does::Usual, Does::Leave));
        let changed = own(json!({ "keys": { "h": "select.stop", "ctrl+n": { "run": "select.move", "by": "down" } } }));
        assert_eq!((by(does(&changed, &[], "h")), by(does(&changed, &[], "ctrl+n")), by(does(&changed, &[], "l"))), ("select.stop ".into(), "select.move down".into(), "select.move right".into()));
    }

    #[test]
    fn no_mode_keeps_the_keyboard() {
        assert!(mode(json!({ "keys": {}, "others": "program" })).unwrap_err().contains("Add a key"));
        assert!(mode(json!({ "keys": { "f1": { "run": LEAVE, "when": "selected" } }, "others": "program" })).is_err());
        let (m, _) = mode(json!({ "keys": { "ctrl+g": LEAVE }, "others": "program" })).unwrap();
        assert_eq!((does(&m, &[], "escape"), does(&m, &[], "q")), (Does::Program, Does::Program));
        assert_eq!(does(&m, &[], "ctrl+g"), Does::Run(LEAVE.into(), Values::new()));
    }

    #[test]
    fn what_is_wrong_is_told_where_it_stands() {
        let given = json!({ "a": { "keys": { "h": "no.such" }, "title": "A" }, "b": { "kes": {} }, "c": { "keys": { "j": "tab.new" } } });
        let Value::Object(given) = given else { panic!("not a table") };
        let (modes, problems) = read_all(&crate::commands::registry(), &given);
        assert_eq!(modes.keys().collect::<Vec<_>>(), ["a", "c", "select"]);
        assert_eq!(problems.iter().map(|p| p.0.join(".")).collect::<Vec<_>>(), ["a.keys.h", "b"]);
    }
}
