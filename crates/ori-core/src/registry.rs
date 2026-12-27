//! Declarations by id, each with the owner that added it.

use crate::schema::{Invalid, Kind, Schema, Values};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

pub type Id = String;

/// Who declared something: the app itself, or a plugin by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    App,
    Plugin(String),
}

/// What a plugin may do beyond arranging things, once the person has agreed. The gravest come
/// first, as whoever is asked reads them in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Right {
    /// Type and click as the person would.
    Input,
    /// Run programs.
    Processes,
    Network,
    Files,
    Clipboard,
    /// Read what terminals show.
    Screens,
}

/// What running a command may do, for those that ask the person before some. The
/// later ones may do more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Changes nothing, and tells only of the app and of what its windows show.
    Reads,
    /// Changes how things look or lie, and can be taken back.
    Arranges,
    /// Runs, types, closes or overwrites something, or gives out what the person keeps:
    /// files, and the variables of their programs.
    Risks,
}

/// `H` is how the host runs a command. The registry never looks inside it.
#[derive(Debug, Clone, Serialize)]
pub struct Command<H> {
    pub id: Id,
    pub title: String,
    /// Groups commands in the palette and the documentation.
    pub category: String,
    pub effect: Effect,
    pub arguments: Schema,
    #[serde(skip)]
    pub handler: H,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingScope {
    /// One value for the whole app.
    Global,
    /// May differ between profiles.
    Profile,
    /// Changed by a person's hand alone, and forgotten when the app ends. It is never in
    /// the file, which any program can write.
    Hand,
}

/// What has to be new to go by a changed setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Later {
    Shells,
    Windows,
    /// The app itself.
    Start,
}

/// A system that the app runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum System {
    Linux,
    Macos,
    Windows,
}

impl System {
    /// The one that this is. Whatever is not one of the others does as Linux.
    pub const HERE: Self = if cfg!(target_os = "macos") {
        Self::Macos
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::Linux
    };

    /// Whether this is one of some.
    pub const fn is_among(some: &[Self]) -> bool {
        let mut at = 0;
        while at < some.len() {
            if some[at] as u8 == Self::HERE as u8 {
                return true;
            }
            at += 1;
        }
        false
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Linux => "Linux",
            Self::Macos => "macOS",
            Self::Windows => "Windows",
        }
    }
}

/// All that a front end needs to show a setting, and to check a value for it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Setting {
    pub id: Id,
    pub title: String,
    /// The few words under its title on the settings screen. Empty where title and choices say it.
    #[serde(default)]
    pub help: String,
    /// What it is for at length, for the settings file, the search and the documentation, if
    /// `help` does not say it all.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub docs: String,
    /// The settings page and group it appears under, such as `text/font`.
    pub page: String,
    pub scope: SettingScope,
    pub kind: Kind,
    pub default: Value,
    /// What a number counts, such as `px`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// What there is to choose from, in words for people. A word without one is shown as it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Meaning>,
    /// Other words that people look for it by.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub also: String,
    /// The systems on which it does something, if not on all. It may be set on the others too:
    /// one file can serve several machines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub systems: Vec<System>,
    /// What a change of it counts for, if nothing that is open goes by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub later: Option<Later>,
    /// Whether passwords may stand in it. Then what it is set to is told only to those who may
    /// start programs, and to the plugin that it belongs to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
}

/// What one of the words that a setting may be stands for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meaning {
    pub word: String,
    /// A name of a word or two.
    pub title: String,
    /// The few words that the settings screen shows while it is chosen.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// What it does at length, if `help` does not say it all.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub docs: String,
    /// The word that it had before. That is still taken from files and scripts, and shown to nobody.
    #[serde(skip)]
    pub earlier: Option<String>,
}

/// The long text if there is one, and else the short one.
fn longer<'a>(docs: &'a str, help: &'a str) -> &'a str {
    if docs.is_empty() { help } else { docs }
}

impl Setting {
    /// Whether it does something on this system.
    pub fn counts(&self) -> bool {
        self.systems.is_empty() || System::is_among(&self.systems)
    }

    /// Checks a value for it, and puts the present word in the place of an earlier one.
    pub fn check(&self, value: &mut Value) -> Result<(), Invalid> {
        if let Some(now) = self.options.iter().find(|o| o.earlier.as_ref().is_some_and(|word| *value == *word)) {
            *value = now.word.as_str().into();
        }
        self.kind.check(value)
    }

    /// What it is for and what each choice does at length, in one text.
    pub fn about(&self) -> String {
        let told = self.options.iter().map(|o| (&o.word, longer(&o.docs, &o.help))).filter(|(_, told)| !told.is_empty()).map(|(word, told)| format!("`{word}`: {told}"));
        std::iter::once(longer(&self.docs, &self.help).to_string()).filter(|t| !t.is_empty()).chain(told).collect::<Vec<_>>().join(" ")
    }
}

/// News that plugins can ask to hear.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: Id,
    pub help: String,
    pub payload: Schema,
    #[serde(default, skip_serializing_if = "Hears::is_anybody")]
    pub hears: Hears,
}

/// Who may hear an event. It stands with the event, so that whoever tells it knows none by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hears {
    #[default]
    Anybody,
    /// It repeats what stands on a screen. A plugin that may not read those hears it without these
    /// fields, and not at all if there are none to leave out.
    Screens { without: Vec<String> },
    /// The plugin that has what it is about, as it tells what the person types there.
    Owner,
}

impl Hears {
    fn is_anybody(&self) -> bool {
        *self == Self::Anybody
    }

    /// The right that it takes to be told all of it, for whoever is not its owner.
    pub fn right(&self) -> Option<Right> {
        match self {
            Self::Anybody => None,
            Self::Screens { .. } => Some(Right::Screens),
            Self::Owner => Some(Right::Input),
        }
    }
}

impl Event {
    pub fn new(id: &str, help: &str, payload: Schema) -> Self {
        Self { id: id.into(), help: help.into(), payload, hears: Hears::Anybody }
    }

    pub fn on_screens(self, without: &[&str]) -> Self {
        Self { hears: Hears::Screens { without: without.iter().map(|f| f.to_string()).collect() }, ..self }
    }

    pub fn for_its_owner(self) -> Self {
        Self { hears: Hears::Owner, ..self }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RegistryError {
    Malformed(Id),
    Taken { id: Id, by: Owner },
    /// A plugin may only declare ids under its own name.
    Foreign { id: Id, owner: String },
    Unknown(Id),
    Invalid { id: Id, error: Invalid },
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(id) => write!(f, "The ID {id} has the wrong format. Use lowercase words joined by dots."),
            Self::Taken { id, by: Owner::App } => write!(f, "The ID {id} belongs to the app and cannot be used by a plugin. Choose a different ID."),
            Self::Taken { id, by: Owner::Plugin(name) } => write!(f, "The ID {id} is already used by the plugin {name}. Choose a different ID."),
            Self::Foreign { id, owner } => write!(f, "The ID {id} does not start with the plugin name. Begin it with `{owner}.` instead."),
            Self::Unknown(id) => write!(f, "The ID {id} was not found. Check the spelling."),
            Self::Invalid { id, error } => write!(f, "`{id}`: {error}"),
        }
    }
}

impl std::error::Error for RegistryError {}

struct Table<T> {
    /// With how many were declared before.
    entries: BTreeMap<Id, (Owner, T, usize)>,
    declared: usize,
    /// How often something came or went.
    changed: u64,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self { entries: BTreeMap::new(), declared: 0, changed: 0 }
    }
}

impl<T> Table<T> {
    fn add(&mut self, owner: &Owner, id: Id, entry: T) -> Result<(), RegistryError> {
        let segment = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !id.contains('.') || !id.split('.').all(segment) {
            return Err(RegistryError::Malformed(id));
        }
        if let Owner::Plugin(name) = owner
            && !id.strip_prefix(name.as_str()).is_some_and(|rest| rest.starts_with('.'))
        {
            return Err(RegistryError::Foreign { id, owner: name.clone() });
        }
        if let Some((by, ..)) = self.entries.get(&id) {
            return Err(RegistryError::Taken { by: by.clone(), id });
        }
        self.entries.insert(id, (owner.clone(), entry, self.declared));
        self.declared += 1;
        self.changed += 1;
        Ok(())
    }

    fn remove(&mut self, id: &str) {
        if self.entries.remove(id).is_some() {
            self.changed += 1;
        }
    }

    fn take(&mut self, owner: &Owner) -> Self {
        self.changed += 1;
        let entries = self.entries.extract_if(.., |_, (o, ..)| o == owner).collect();
        Self { entries, declared: self.declared, changed: 0 }
    }

    fn take_in(&mut self, other: Self) {
        let before = self.declared;
        self.entries.extend(other.entries.into_iter().map(|(id, (owner, entry, at))| (id, (owner, entry, before + at))));
        self.declared += other.declared;
        self.changed += 1;
    }

    fn get(&self, id: &str) -> Result<&T, RegistryError> {
        self.entries.get(id).map(|(_, e, _)| e).ok_or_else(|| RegistryError::Unknown(id.into()))
    }

    fn iter(&self) -> impl Iterator<Item = (&Owner, &T)> {
        self.entries.values().map(|(o, e, _)| (o, e))
    }
}

/// Everything that can be run, set or heard. Whoever lists or checks these asks here and keeps
/// no list. `H` is what a command does, of which nothing is known here.
pub struct Registry<H> {
    commands: Table<Command<H>>,
    settings: Table<Setting>,
    events: Table<Event>,
}

impl<H> Default for Registry<H> {
    fn default() -> Self {
        Self { commands: Table::default(), settings: Table::default(), events: Table::default() }
    }
}

impl<H> Registry<H> {
    pub fn add_command(&mut self, owner: &Owner, command: Command<H>) -> Result<(), RegistryError> {
        self.commands.add(owner, command.id.clone(), command)
    }

    /// Refuses a setting whose own default is not allowed.
    pub fn add_setting(&mut self, owner: &Owner, mut setting: Setting) -> Result<(), RegistryError> {
        let invalid = |error| RegistryError::Invalid { id: setting.id.clone(), error };
        setting.kind.check(&mut setting.default).map_err(invalid)?;
        self.settings.add(owner, setting.id.clone(), setting)
    }

    pub fn add_event(&mut self, owner: &Owner, event: Event) -> Result<(), RegistryError> {
        self.events.add(owner, event.id.clone(), event)
    }

    /// Takes out everything an owner declared, so that it can be loaded again.
    pub fn take_owner(&mut self, owner: &Owner) -> Self {
        Self { commands: self.commands.take(owner), settings: self.settings.take(owner), events: self.events.take(owner) }
    }

    /// Takes in all of another one, in the place of what has the same ids.
    pub fn take_in(&mut self, other: Self) {
        self.commands.take_in(other.commands);
        self.settings.take_in(other.settings);
        self.events.take_in(other.events);
    }

    pub fn remove_setting(&mut self, id: &str) {
        self.settings.remove(id);
    }

    /// Another number once any command came or went, for whoever keeps what it made of them.
    pub fn commands_changed(&self) -> u64 {
        self.commands.changed
    }

    pub fn command(&self, id: &str) -> Result<&Command<H>, RegistryError> {
        self.commands.get(id)
    }

    pub fn commands(&self) -> impl Iterator<Item = (&Owner, &Command<H>)> {
        self.commands.iter()
    }

    pub fn setting(&self, id: &str) -> Result<&Setting, RegistryError> {
        self.settings.get(id)
    }

    pub fn settings(&self) -> impl Iterator<Item = (&Owner, &Setting)> {
        self.settings.iter()
    }

    /// In the order they were declared in, which is that for people.
    pub fn settings_as_declared(&self) -> Vec<&Setting> {
        let mut all: Vec<_> = self.settings.entries.values().collect();
        all.sort_by_key(|e| e.2);
        all.into_iter().map(|e| &e.1).collect()
    }

    pub fn event(&self, id: &str) -> Result<&Event, RegistryError> {
        self.events.get(id)
    }

    pub fn events(&self) -> impl Iterator<Item = (&Owner, &Event)> {
        self.events.iter()
    }

    /// Finds a command and checks its arguments, filling in defaults. Every
    /// front end runs commands through here.
    pub fn prepare(&self, id: &str, arguments: &mut Values) -> Result<&Command<H>, RegistryError> {
        let command = self.commands.get(id)?;
        command.arguments.check(arguments).map_err(|error| RegistryError::Invalid { id: id.into(), error })?;
        Ok(command)
    }

    pub fn check_setting(&self, id: &str, value: &mut Value) -> Result<&Setting, RegistryError> {
        let setting = self.settings.get(id)?;
        setting.check(value).map_err(|error| RegistryError::Invalid { id: id.into(), error })?;
        Ok(setting)
    }

    pub fn check_event(&self, id: &str, payload: &mut Values) -> Result<&Event, RegistryError> {
        let event = self.events.get(id)?;
        event.payload.check(payload).map_err(|error| RegistryError::Invalid { id: id.into(), error })?;
        Ok(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn command(id: &str) -> Command<u8> {
        let arguments = Schema::default().with_default("count", Kind::Integer { min: 1, max: 9 }, 1, "");
        Command { id: id.into(), title: id.into(), category: "Test".into(), effect: Effect::Arranges, arguments, handler: 7 }
    }

    #[test]
    fn plugins_stay_in_their_namespace_and_unload_whole() {
        let mut r = Registry::default();
        let plugin = Owner::Plugin("clock".into());
        r.add_command(&Owner::App, command("tab.new")).unwrap();
        r.add_command(&plugin, command("clock.show")).unwrap();
        for (owner, id) in [(&plugin, "tab.close"), (&plugin, "clockwork.show"), (&plugin, "clock.show"), (&Owner::App, "tab.new"), (&Owner::App, "Tab.New"), (&Owner::App, "tab")] {
            assert!(r.add_command(owner, command(id)).is_err(), "{id}");
        }
        let taken = r.take_owner(&plugin);
        assert_eq!(taken.commands().count() + taken.settings().count() + taken.events().count(), 1);
        assert_eq!(r.commands().map(|(_, c)| c.id.as_str()).collect::<Vec<_>>(), ["tab.new"]);
        r.add_command(&plugin, command("clock.hide")).unwrap();
        r.take_owner(&plugin);
        r.take_in(taken);
        assert_eq!(r.commands().map(|(_, c)| c.id.as_str()).collect::<Vec<_>>(), ["clock.show", "tab.new"]);
    }

    #[test]
    fn preparing_a_command_checks_and_completes_its_arguments() {
        let mut r = Registry::default();
        r.add_command(&Owner::App, command("tab.new")).unwrap();
        let mut arguments = Values::new();
        assert_eq!(r.prepare("tab.new", &mut arguments).unwrap().handler, 7);
        assert_eq!(arguments["count"], 1);
        arguments.insert("count".into(), json!(10));
        assert_eq!(r.prepare("tab.new", &mut arguments).unwrap_err().to_string(), "`tab.new`: count: value 10 is out of range; use a number from 1 to 9");
        assert!(r.prepare("tab.gone", &mut Values::new()).is_err());
    }

    #[test]
    fn a_setting_counts_on_all_systems_unless_it_names_some() {
        let on = |systems: &[System]| {
            let told = json!({ "id": "a.b", "title": "", "help": "", "page": "", "scope": "global", "kind": { "type": "bool" }, "default": false, "systems": systems });
            serde_json::from_value::<Setting>(told).unwrap()
        };
        let others: Vec<_> = [System::Linux, System::Macos, System::Windows].into_iter().filter(|s| *s != System::HERE).collect();
        assert!(on(&[]).counts() && on(&[System::HERE]).counts() && !on(&others).counts());
        assert!(!serde_json::to_string(&on(&[])).unwrap().contains("systems"));
    }

    #[test]
    fn a_setting_with_a_bad_default_is_refused() {
        let setting = |default| Setting {
            id: "window.opacity".into(),
            title: "Opacity".into(),
            help: String::new(),
            docs: String::new(),
            page: "Appearance".into(),
            scope: SettingScope::Profile,
            kind: Kind::Number { min: 0.0, max: 1.0 },
            default,
            unit: String::new(),
            options: Vec::new(),
            also: String::new(),
            systems: Vec::new(),
            later: None,
            secret: false,
        };
        let mut r = Registry::<()>::default();
        assert!(r.add_setting(&Owner::App, setting(json!(2))).is_err());
        r.add_setting(&Owner::App, setting(json!(1))).unwrap();
        assert!(r.check_setting("window.opacity", &mut json!("x")).is_err());
        // One that goes is news as one that comes, and one that was never there is none.
        let before = r.settings.changed;
        r.remove_setting("window.gone");
        assert_eq!(r.settings.changed, before);
        r.remove_setting("window.opacity");
        assert!(r.settings.changed > before && r.setting("window.opacity").is_err());
    }
}
