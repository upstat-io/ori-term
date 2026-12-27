//! The app's own settings: what there is to set, the file it is kept in, and what
//! follows from it. A changed file changes everything that is open.

mod declared;
mod draft;
mod now;
mod store;

pub use declared::{PAGES, Page, SIZES, declared};
pub use draft::asks;
pub use now::{Ask, Bar, Bell, Edge, Full, Keypad, LEAST_LIST, MOST_LIST, Motion, NewStart, Now, Numbers, OnClose, Restore, Stays, Style, Whose};
pub use store::{Store, beside, expanded, home, usual_path};

use crate::system;
use crate::app::{App, Signal};
use crate::bindings::When;
use crate::commands::{act, Declared, Handler, Outcome};
use crate::graphics::{self, Canvas, Shows};
use crate::keys::Chord;
use crate::links::Reading;
use crate::opening;
use crate::overlay::{Open, Overlay, meant, ways};
use crate::picker::{Choice, Item};
use crate::screen::{self, Act, Bound, Entry, Facts, Row, Sample, Screen, Spot, plain, written};
use anyhow::{Context, Result, bail};
use ori_config::Change;
use ori_core::{Effect, Event, Kind, Registry, Right, Schema, Setting, SettingScope, Values};
use ori_mux::Place;
use ori_pty::Spec;
use ori_render::ori_font::{BUILT_IN, Font};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use winit::event_loop::ActiveEventLoop;

pub fn event() -> Event {
    let payload = Schema::default().required("settings", Kind::Text.list(), "IDs of the settings that changed.");
    Event { id: "settings.changed".into(), help: "Sent when one or more settings change, no matter how they were changed.".into(), payload }
}

impl App {
    /// Reads the settings again and has everything that is open follow them.
    pub fn reload_settings(&mut self) {
        // Names of plugins that are read anew only below are no mistakes until then.
        self.settings.settled = false;
        self.follow_settings(Store::load);
        self.claim_key();
        self.follow_plugins();
    }

    /// Has everything that is open follow a change to the settings.
    pub fn follow_settings(&mut self, change: impl FnOnce(&mut Store, &Registry<Handler>)) {
        let all = |app: &Self| app.registry.settings().map(|(_, s)| (s.id.clone(), app.settings.file.get(s, None).clone())).collect::<BTreeMap<_, _>>();
        let (before, was, problem) = (all(self), self.settings.now.clone(), self.settings.problem());
        change(&mut self.settings, &self.registry);
        self.settings.begin_fonts();
        let now = self.settings.now.clone();
        system::keep_apart(now.own_scope);
        self.text.set_options(now.text.clone());
        for window in &mut self.windows {
            if window.style.frame != now.style.frame && system::OWN_FRAME {
                window.handle.set_decorations(now.style.frame == Edge::System);
            }
            window.style = now.style;
            window.lay_paper(now.paper.clone());
            window.preview = now.preview;
            // One that was zoomed keeps its size.
            if window.font_size == was.text_size {
                window.font_size = now.text_size;
            }
        }
        self.consoles.values_mut().for_each(|c| c.follow(&self.settings));
        self.restyle();
        // After the colors, which lie over all of a window on some desktops.
        for window in &mut self.windows {
            window.follow_ground();
            // Now and not with the next picture, as an open settings screen says what came of it.
            window.let_through(self.graphics.as_ref());
        }
        self.follow_effects();
        self.keying.forget_option();
        self.look_for_own_fonts();
        // Drawings for a light bar and for a dark one differ.
        self.dress();
        for at in 0..self.windows.len() {
            let result = self.arrange(at);
            self.note(result);
        }
        self.show_settings();
        let told = self.settings.problem();
        if let Some(told) = told.filter(|t| problem.as_ref() != Some(t)) {
            eprintln!("ori-term: {told}");
        }
        let after = all(self);
        let changed: Vec<_> = after.iter().filter(|(id, value)| before.get(*id) != Some(value)).map(|(id, _)| id).collect();
        if !changed.is_empty() {
            self.emit("settings.changed", &json!({ "settings": changed }));
        }
    }

    /// The desktop was set to light or to dark.
    pub fn lit(&mut self, light: bool) {
        if std::mem::replace(&mut self.settings.light, light) != light {
            self.follow_settings(Store::load);
        }
    }

    /// Reads the settings again whenever their files change.
    pub fn watch_settings(&mut self) {
        let proxy = self.proxy.clone();
        self.settings.watch(move || drop(proxy.send_event(Signal::Settings)));
        // It may have changed since the start.
        self.reload_settings();
    }

    /// Writes one setting to the file, and lets it count at once.
    pub fn set(&mut self, given: &Values, value: Option<Value>) -> Result<Outcome> {
        let (id, profile) = named(given);
        let mut value = value;
        let scope = self.setting(id)?.scope;
        if scope == SettingScope::Hand {
            bail!("The setting {id} can only be changed by a person. Change it on the settings screen.");
        }
        if profile.is_some() && scope == SettingScope::Global {
            bail!("Setting `{id}` cannot be set per profile. Change it for all profiles instead.");
        }
        if let Some(value) = &mut value {
            self.registry.check_setting(id, value)?;
        }
        self.write_settings(&[Change { id: id.into(), profile: profile.map(String::from), value }])?;
        Ok(Outcome::DONE)
    }

    /// Writes some changes to the file together, and lets them count at once.
    pub fn write_settings(&mut self, changes: &[Change]) -> Result<()> {
        // As it is now, whoever wrote it last.
        let text = ori_config::load(&self.settings.path)?.unwrap_or_default();
        let changed = ori_config::change(&text, changes)?;
        if changed != text {
            ori_config::save(&self.settings.path, &changed).with_context(|| format!("Could not write file \"{}\"", self.settings.path.display()))?;
        }
        // The newer word counts over one that was not saved.
        for change in changes {
            self.settings.withdraw(&change.id, change.profile.as_deref());
        }
        self.reload_settings();
        Ok(())
    }

    /// Takes a plugin off the list of those that run.
    pub fn disable_plugin(&mut self, name: &str) -> Result<()> {
        let id = "plugins.enabled";
        let mut enabled = self.settings.file.get(self.setting(id)?, None).as_object().cloned().unwrap_or_default();
        if enabled.remove(name).is_none() {
            self.follow_plugins();
            return Ok(());
        }
        let given = Values::from_iter([("id".to_string(), json!(id))]);
        self.set(&given, Some(Value::Object(enabled))).map(drop)
    }

    /// What the settings screen shows of a profile, or outside of them, with all that waits to
    /// be saved.
    fn facts(&self, at: usize, profile: Option<&str>) -> Facts {
        let drafted = if self.settings.draft.is_empty() { None } else { self.settings.drafted(&self.registry).ok() };
        let store = drafted.as_ref().unwrap_or(&self.settings);
        let item = |title: &str, detail: &str, value: Value| Item { title: title.into(), detail: detail.into(), keys: String::new(), also: written(&value), choice: Choice::Value(value) };
        let commands = || {
            let all = self.registry.commands().flat_map(|(_, c)| ways(c).into_iter().map(move |way| (c, way)));
            all.map(|(c, (title, arguments))| {
                let run = if arguments.is_empty() { json!(c.id) } else { Value::Object(arguments.into_iter().chain([("run".to_string(), json!(c.id))]).collect()) };
                item(&title, &c.category, run)
            })
        };
        let fonts = |font: Font| self.fonts[font as usize].iter().map(|n| item(n, if n == BUILT_IN { "Built-in" } else { "Font" }, json!(n))).collect();
        let entry = |setting: &Setting| {
            let waits = self.settings.proposed(&setting.id, profile);
            // In a file that is broken nothing can be tried, and what waits is shown by itself.
            let alone = waits.filter(|_| drafted.is_none()).and_then(|c| c.value.as_ref());
            let value = alone.unwrap_or_else(|| store.file.get(setting, profile)).clone();
            let offers = match setting.id.as_str() {
                "colors.scheme" | "colors.light_scheme" => store.schemes().iter().map(|n| item(n, "Color scheme", json!(n))).collect(),
                "text.family" | "text.bold_family" | "text.italic_family" => fonts(Font::Mono),
                "window.interface_font" => fonts(Font::Interface),
                "app.profile" => std::iter::once(item("None", "Uses Global settings", json!(""))).chain(store.profiles().map(|p| item(p, "Profile", json!(p)))).collect(),
                "plugins.enabled" => self.plugins.offers().into_iter().map(|(title, about, line)| item(&title, &about, json!(line))).collect(),
                "input.keys" => commands().chain([item("No action", "Sends the key to the program", json!(false))]).collect(),
                "input.unbound" => commands().filter(|i| matches!(&i.choice, Choice::Value(Value::String(_)))).collect(),
                _ => Vec::new(),
            };
            let unset = match setting.id.as_str() {
                "text.family" => self.settings.unchosen_font(Font::Mono),
                "window.interface_font" => self.settings.unchosen_font(Font::Interface),
                _ => String::new(),
            };
            let idle = match setting.id.as_str() {
                crate::updates::SETTING => self.updates.idle().map(String::from),
                _ => screen::elsewhere(setting),
            };
            let idle = idle.unwrap_or_default();
            let usual = if profile.is_some() { store.file.get(setting, None) } else { &setting.default };
            let differs = !screen::alike(&value, usual);
            let swatches = if setting.id == store.scheme_of(profile).0 { store.theme(profile).swatches() } else { Vec::new() };
            let note = match setting.id.as_str() {
                "window.opacity" => self.through(store, at),
                "window.blur" => self.blur(store),
                _ => "",
            };
            Entry { set: store.file.is_set(&setting.id, profile), differs, unsaved: waits.is_some(), setting: setting.clone(), value, offers, swatches, unset, idle, note }
        };
        let mut settings = self.registry.settings_as_declared();
        // What a plugin adds to a group stands with the rest of it.
        let mut pages: Vec<&str> = Vec::new();
        for setting in &settings {
            if !pages.contains(&setting.page.as_str()) {
                pages.push(&setting.page);
            }
        }
        settings.sort_by_key(|s| pages.iter().position(|p| *p == s.page));
        Facts {
            entries: settings.into_iter().map(entry).collect(),
            profiles: store.profiles().map(String::from).collect(),
            path: store.path.display().to_string(),
            problem: self.problem().or_else(|| Some(store.problem_beside(&self.settings)?.what.clone())),
            unsaved: self.settings.draft.len(),
            revert: self.settings.saved.as_ref().map(|s| s.undone),
            keys: if profile.is_none() { self.keys(store) } else { Vec::new() },
            sample: Some(Sample::new(store.theme(profile), store.now.text_size as f64, store.now.style.line_height as f64, self.shape(store),store.now.style.contrast, store.rules(&self.registry, profile).bold_is_bright)),
        }
    }

    /// Every way to run a command that a list offers and every other that a key runs, by
    /// category, with all the keys of each.
    fn keys(&self, store: &Store) -> Vec<Row> {
        let full = |id: &str, given: &Values| meant(&self.registry, id, given);
        // Beside each row, what tells it from others: the arguments in full, and when it counts.
        let mut rows: Vec<(Row, Option<Values>, When)> = Vec::new();
        for (_, command) in self.registry.commands() {
            for (title, arguments) in ways(command) {
                let row = Row { title, category: command.category.clone(), id: command.id.clone(), run: ran(&command.id, &arguments, &When::Always), keys: Vec::new() };
                rows.push((row, full(&command.id, &arguments), When::Always));
            }
        }
        let own: BTreeMap<String, &String> = self.setting("input.keys").ok().and_then(|s| store.file.get(s, None).as_object()).into_iter().flatten().map(|(k, _)| (plain(k), k)).collect();
        for binding in &store.bindings {
            let spelled = binding.chords.iter().map(|c| c.written()).collect::<Vec<_>>().join(" ");
            let (id, all) = match &binding.command {
                Some(id) => (id.as_str(), full(id, &binding.arguments)),
                None => ("", None),
            };
            let at = rows.iter().position(|(r, of, when)| r.id == id && *of == all && *when == binding.when).unwrap_or_else(|| {
                let command = self.registry.command(id).ok();
                let words = binding.arguments.iter().map(|(k, v)| format!("{k} {}", written(v))).chain((binding.when != When::Always).then(|| binding.when.to_string()));
                let words = words.collect::<Vec<_>>().join(", ");
                let title = command.map_or("Send key to program".into(), |c| c.title.clone());
                let row = Row {
                    title: if words.is_empty() { title } else { format!("{title} ({words})") },
                    category: command.map_or("No action".into(), |c| c.category.clone()),
                    id: id.into(),
                    run: if id.is_empty() { json!(false) } else { ran(id, &binding.arguments, &binding.when) },
                    keys: Vec::new(),
                };
                // After the others of the same command.
                let at = rows.iter().rposition(|r| r.0.id == id).map_or(rows.len(), |last| last + 1);
                rows.insert(at, (row, all, binding.when.clone()));
                at
            });
            let mine = own.get(&spelled);
            rows[at].0.keys.push(Bound { shown: binding.keys(), written: mine.map_or(spelled, |k| k.to_string()), own: mine.is_some() });
        }
        let mut order: Vec<String> = Vec::new();
        for (row, ..) in &rows {
            if !order.contains(&row.category) {
                order.push(row.category.clone());
            }
        }
        rows.sort_by_key(|r| order.iter().position(|c| *c == r.0.category));
        rows.into_iter().map(|r| r.0).collect()
    }

    /// The person's own shape of the cursor.
    fn shape<'a>(&'a self, store: &'a Store) -> &'a str {
        self.setting("cursor.shape").ok().and_then(|s| store.file.get(s, None).as_str()).unwrap_or_default()
    }

    /// Has every settings screen that is open show what is so now.
    pub fn show_settings(&mut self) {
        for at in 0..self.windows.len() {
            let Some(screen) = self.windows[at].overlay.as_ref().and_then(Overlay::screen) else { continue };
            let facts = self.facts(at, screen.profile());
            if let Some(Overlay { open: Open::Settings(screen), .. }) = &mut self.windows[at].overlay {
                screen.update(facts);
            }
            self.windows[at].refresh_overlay();
        }
    }

    /// Does what a click or a key on the settings screen meant.
    pub fn act(&mut self, event_loop: &ActiveEventLoop, at: usize, act: Act) {
        self.windows[at].refresh_overlay();
        match act {
            Act::Nothing | Act::Shown => {}
            Act::Close => self.leave_overlay(at),
            Act::Leave(save, next) => {
                if !save {
                    self.settings.draft.clear();
                }
                let result = self.save_settings();
                self.fail_if(result);
                self.show_settings();
                // What could not be saved stays on the screen.
                if self.settings.waits() {
                    return;
                }
                self.close_overlay(at);
                match next {
                    Some(screen::Next::Run(command, arguments)) => self.command(event_loop, at, &command, arguments),
                    Some(screen::Next::End(content, killed)) => self.close_answered(event_loop, content, killed),
                    None => {}
                }
            }
            Act::Turn => self.show_settings(),
            // These stay on the screen, and others leave it.
            Act::Run(command) if ![screen::SAVE, screen::CANCEL, screen::REVERT].contains(&command) && self.asks_to_leave(at, Some((command.into(), Values::new()))) => {}
            Act::Run(command) => {
                self.command(event_loop, at, command, Values::new());
                // Why it did not work is said there too.
                self.show_settings();
            }
            Act::File(id) => {
                let given = Values::from_iter([("id".to_string(), json!(id))]);
                if !self.asks_to_leave(at, Some((screen::FILE.into(), given.clone()))) {
                    self.command(event_loop, at, screen::FILE, given);
                }
            }
            Act::Set(id, value) => {
                let profile = self.windows[at].overlay.as_ref().and_then(Overlay::screen).and_then(|s| s.profile().map(String::from));
                let result = self.propose_setting(Change { id, profile, value });
                self.fail_if(result);
                self.show_settings();
            }
        }
    }

    pub fn click_setting(&mut self, event_loop: &ActiveEventLoop, at: usize, spot: Spot) {
        if let Some(Overlay { open: Open::Settings(screen), .. }) = &mut self.windows[at].overlay {
            let act = screen.click(spot);
            self.act(event_loop, at, act);
        }
    }

    /// Whether the settings screen only wanted to know which key this is.
    pub fn seek_key(&mut self, at: usize, chords: &[Chord]) -> bool {
        let Some(Overlay { open: Open::Settings(screen), .. }) = &mut self.windows[at].overlay else { return false };
        if !screen.seeks() {
            return false;
        }
        screen.seek(chords);
        self.windows[at].refresh_overlay();
        true
    }

    /// The same for the key of the drop-down window, of which only the desktop hears. No command
    /// can have it, so a page that waits for one goes on waiting.
    pub fn seek_dropdown(&mut self) -> bool {
        let Some(at) = self.windows.iter().position(|w| w.focused) else { return false };
        let key = self.settings.now.dropdown.key.as_deref().and_then(Chord::parse);
        key.is_some_and(|key| self.seek_key(at, &[key])) || self.windows[at].overlay.as_ref().and_then(Overlay::screen).is_some_and(Screen::waits)
    }

    /// Nobody is left on a page that takes every key after they went elsewhere.
    pub fn stop_seeking(&mut self, at: usize) {
        if let Some(Overlay { open: Open::Settings(screen), .. }) = &mut self.windows[at].overlay
            && screen.stop()
        {
            self.windows[at].refresh_overlay();
        }
    }

    /// The pointer is on the line of a number, or pulls it along.
    pub fn slide_setting(&mut self, event_loop: &ActiveEventLoop, at: usize, i: usize, part: f64) {
        if let Some(Overlay { open: Open::Settings(screen), .. }) = &mut self.windows[at].overlay {
            let act = screen.slide(i, part);
            self.act(event_loop, at, act);
        }
    }

    /// A click beside what is open closes it, and asks first if something is not saved.
    pub fn leave_overlay(&mut self, at: usize) {
        // A theme that is being made is not left by a click that went beside its panel.
        if self.windows[at].overlay.as_ref().is_some_and(|o| o.making().is_some()) {
            return;
        }
        if !self.asks_to_leave(at, None) {
            self.close_overlay(at);
        }
    }

    pub fn open_settings(&mut self, at: usize) {
        self.look_for_fonts();
        let screen = Screen::new(None, self.facts(at, None));
        self.open_overlay(at, Open::Settings(Box::new(screen)), None);
    }

    /// Why a window stays solid although it should not.
    fn through(&self, store: &Store, at: usize) -> &'static str {
        let window = &self.windows[at];
        // What waits to be saved has changed nothing yet.
        if store.now.style.opacity == u8::MAX || !window.wants_through() {
            return "";
        }
        match &window.canvas {
            // The processor draws first, until the GPU has started.
            Some(Canvas::Cpu(_)) if self.starting.is_some() && !graphics::is_starting() => "No effect: no GPU available",
            Some(Canvas::Gpu(surface)) => match surface.through() {
                Some(Shows::Anew) => "No effect in this window on X11: open a new window",
                Some(Shows::No) => "No effect: not supported by the desktop or the GPU driver",
                Some(Shows::Yes) | None => "",
            },
            _ => "",
        }
    }

    /// Why blur would show nothing as things are.
    fn blur(&self, store: &Store) -> &'static str {
        if store.now.style.opacity == u8::MAX {
            "Opacity is 100% — lower it to see blur"
        } else if self.windows.iter().any(|w| w.is_refused_blur()) {
            "Desktop blur is off — in KDE, turn it on in System Settings > Desktop Effects > Blur"
        } else {
            ""
        }
    }

    fn setting(&self, id: &str) -> Result<&Setting> {
        self.registry.setting(id).ok().with_context(|| format!("No setting has the ID `{id}`. Check the setting ID."))
    }
}

/// What the settings say of a key that runs a command.
fn ran(id: &str, arguments: &Values, when: &When) -> Value {
    if arguments.is_empty() && *when == When::Always {
        return json!(id);
    }
    let mut table = arguments.clone();
    table.insert("run".into(), json!(id));
    if *when != When::Always {
        table.insert("when".into(), json!(when.to_string()));
    }
    Value::Object(table)
}

/// The first line of a settings file that is about this setting.
fn line_of(text: &str, id: &str) -> Option<u32> {
    let mut table = String::new();
    let at = text.lines().position(|line| {
        let line = line.trim();
        let is = |path: &str| path.strip_prefix(id).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
        if let Some(head) = line.strip_prefix('[') {
            table = head.trim_start_matches('[').split(']').next().unwrap_or_default().trim().to_string();
            return is(&table);
        }
        let Some((key, _)) = line.split_once('=').filter(|_| !line.starts_with('#')) else { return false };
        is(&if table.is_empty() { key.trim().to_string() } else { format!("{table}.{}", key.trim()) })
    });
    at.map(|n| n as u32 + 1)
}

fn named(given: &Values) -> (&str, Option<&str>) {
    let text = |name: &str| given.get(name).and_then(Value::as_str);
    (text("id").unwrap_or_default(), text("profile"))
}

/// Whether secrets are kept in a setting: in the variables of the person's programs, and in the
/// texts that their keys type, of which some are for where a password is asked for.
pub fn is_kept(id: &str) -> bool {
    ["shell.environment", "input.keys", "input.modes"].contains(&id)
}

fn what_is_read(given: &Values) -> Option<Right> {
    given.get("id").and_then(Value::as_str).is_some_and(is_kept).then_some(Right::Processes)
}

/// Settings choose what the shell is, and more that would give rights.
fn own_setting(plugin: &str, given: &Values) -> Result<(), String> {
    let id = given.get("id").and_then(Value::as_str).unwrap_or_default();
    if id.split_once('.').is_some_and(|(owner, _)| owner == plugin) { Ok(()) } else { Err(format!("Plugin `{plugin}` tried to change a setting that is not its own. A plugin can only change its own settings.")) }
}

fn unsaved(_: &str, _: &Values) -> Result<(), String> {
    Err("A script cannot save your unsaved changes. Save or discard them first.".into())
}

pub fn commands() -> Vec<Declared> {
    let none = Schema::default;
    let profile = |s: Schema, help| s.with_default("profile", Kind::Text.optional(), Value::Null, help);
    let read = |s| profile(s, "Name of the profile to read from. If left out, values come from the general settings.");
    let id = || Schema::default().required("id", Kind::Text, "ID of the setting, such as `cursor.shape`.");
    let one = || profile(id(), "Name of the profile to change. If left out, changes apply to the general settings.");
    vec![
        act("settings.open", "Open settings", "App", Effect::Arranges, none(), |app, _, at, _| {
            // The same key closes it again.
            if app.windows[at].overlay.as_ref().is_some_and(|o| o.screen().is_some()) {
                app.leave_overlay(at);
            } else {
                app.open_settings(at);
            }
            Ok(Outcome::DONE)
        }).keeps_overlay(),
        act(screen::SAVE, "Save settings", "Settings", Effect::Risks, none(), |app, _, _, _| {
            app.save_settings()?;
            Ok(Outcome::DONE)
        }).guarded(unsaved),
        act(screen::CANCEL, "Discard unsaved changes to settings", "Settings", Effect::Risks, none(), |app, _, _, _| {
            app.settings.draft.clear();
            app.show_settings();
            Ok(Outcome::DONE)
        }).guarded(unsaved),
        act(screen::REVERT, "Undo or redo the last settings save", "Settings", Effect::Risks, none(), |app, _, _, _| {
            app.revert()?;
            Ok(Outcome::DONE)
        }).guarded(unsaved),
        act(screen::FILE, "Open settings file", "App", Effect::Risks, none().with_default("id", Kind::Text.optional(), Value::Null, "ID of the setting to jump to. If omitted, the settings file opens as usual."), |app, event_loop, at, given| {
            app.close_overlay(at);
            let path = app.settings.path.clone();
            if !path.exists() {
                // Something to start from, which changes nothing.
                ori_config::save(&path, &ori_config::print(&app.registry)).with_context(|| format!("writing {}", path.display()))?;
                app.reload_settings();
            }
            let line = match given.get("id").and_then(Value::as_str) {
                Some(id) => {
                    app.setting(id)?;
                    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
                    // One that is not there yet would be written at the end.
                    Some(line_of(&text, id).unwrap_or(text.lines().count().max(1) as u32))
                }
                None => None,
            };
            let spec = Spec { command: opening::editor(&app.settings.now.links.editor, &Reading { path: path.display().to_string(), line, column: None }).0, ..app.options.spec.clone() };
            let window = app.session.window(app.windows[at].id).context("The window was not found. It may have been closed.")?;
            let place = Place::Bar(window.id(), window.tabs().len());
            app.open(event_loop, place, &spec, None)?;
            Ok(Outcome::DONE)
        }).needs(&[Right::Processes]),
        act("settings.reload", "Reload settings file", "App", Effect::Arranges, none(), |app, _, _, _| {
            app.reload_settings();
            Ok(Outcome::DONE)
        }),
        act("settings.list", "Returns all settings with their current value, default, and allowed values", "Settings", Effect::Risks, read(none()), |app, _, _, given| {
            let (_, profile) = named(given);
            let all = app.registry.settings().map(|(_, s)| {
                let mut told = json!(s);
                told["value"] = app.settings.file.get(s, profile).clone();
                told["set"] = json!(app.settings.file.is_set(&s.id, profile));
                told
            });
            Ok(all.collect::<Value>().into())
        }).needs(&[Right::Processes]).unlisted(),
        act("settings.get", "Returns the current value of one setting", "Settings", Effect::Reads, read(id()), |app, _, _, given| {
            let (id, profile) = named(given);
            Ok(app.settings.file.get(app.setting(id)?, profile).clone().into())
        }).needs_for(what_is_read),
        act("settings.set", "Changes one setting and saves it to the settings file", "Settings", Effect::Risks, one().required("value", Kind::Any, "Value to set."), |app, _, _, given| app.set(given, Some(given["value"].clone()))).guarded(own_setting),
        act("settings.reset", "Removes one setting from the settings file and restores its default", "Settings", Effect::Risks, one(), |app, _, _, given| app.set(given, None)).guarded(own_setting),
        act("settings.file", "Returns the path of the settings file, its profiles, and any errors", "Settings", Effect::Reads, none(), |app, _, _, _| {
            let (store, all) = (&app.settings, app.tells_all());
            let one = |p: &ori_config::Problem| {
                let mut told = json!({ "file": p.file.as_ref().unwrap_or(&store.path).to_string_lossy(), "line": p.line, "column": p.column });
                // It may repeat what the person wrote there.
                if all { told["what"] = json!(p.what) } else { told["left_out"] = json!(true) }
                told
            };
            let problems: Vec<_> = store.problems.iter().map(one).collect();
            Ok(json!({ "path": store.path.to_string_lossy(), "exists": store.path.exists(), "profiles": store.profiles().collect::<Vec<_>>(), "problems": problems }).into())
        }).unlisted(),
        act("settings.defaults", "Returns a full example settings file with all defaults and explanations", "Settings", Effect::Reads, none(), |app, _, _, _| Ok(json!(ori_config::print(&app.registry)).into())).unlisted(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_is_found_in_the_file_however_it_is_written() {
        let line = |text: &str| line_of(text, "input.modes");
        assert_eq!(line("[input]\nkeypad = 'usual'\nmodes.resize = {}\n"), Some(3));
        assert_eq!(line("# [input.modes]\n\n[input.modes.resize]\nothers = 'usual'\n"), Some(3));
        assert_eq!(line("input.modes = {}"), Some(1));
        assert_eq!(line("[input]\nmodest = 1\n[input.modesty]\nmodes = 2\n"), None);
    }
}
