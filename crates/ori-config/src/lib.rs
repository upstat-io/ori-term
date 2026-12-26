//! The settings file. It belongs to the person: it is read with every problem
//! named by its place, and changed only where a setting was changed.
//!
//! Which settings there are, the registry says. `size` in the table `[text]` is
//! the setting `text.size`, and `[profiles.work.shell]` holds what differs in the
//! profile `work`.

#![cfg_attr(not(target_os = "macos"), forbid(unsafe_code))]
// One module there speaks with the system itself.
#![cfg_attr(target_os = "macos", deny(unsafe_code))]

mod edit;
pub mod file;
mod include;
mod watch;

pub use edit::{Change, change, print, save};
pub use include::{Gathered, gather, problem_among};
pub use watch::Watch;

use ori_core::{Id, Kind, Registry, Schema, Setting, SettingScope, Values};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};
use toml_edit::{Document, Item, TableLike};

/// The table that holds the profiles, which is no setting itself.
const PROFILES: &str = "profiles";

/// No file that a person writes is larger.
const MOST_BYTES: u64 = 4 << 20;
const TOO_LARGE: &str = "The settings file is too large to read. Make it smaller or check that it is the right file.";

/// What is wrong in a file, and where, both counted from one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Unless it is the settings file itself.
    pub file: Option<PathBuf>,
    pub line: usize,
    pub column: usize,
    pub what: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(file) = &self.file {
            write!(f, "{}, ", file.display())?;
        }
        write!(f, "line {}, column {}: {}", self.line, self.column, self.what)
    }
}

impl std::error::Error for Problem {}

impl Problem {
    fn new(text: &str, span: Option<Range<usize>>, what: impl Into<String>) -> Self {
        let before = text.get(..span.map_or(0, |s| s.start)).unwrap_or(text);
        let line = before.rsplit('\n').next().unwrap_or_default();
        Self { file: None, line: before.matches('\n').count() + 1, column: line.chars().count() + 1, what: what.into() }
    }
}

/// Says that something is wrong with what stands under a path of names, such as a
/// setting's parts, for those who look closer at a value than its type.
pub fn problem_at(text: &str, path: &[&str], what: impl Into<String>) -> Problem {
    let span = Document::parse(text).ok().and_then(|document| {
        let mut table: &dyn TableLike = document.as_table();
        let mut span = None;
        for name in path {
            // As far as it goes: what is wrong may be that the rest is missing.
            let Some((key, item)) = table.get_key_value(name) else { break };
            span = key.span().or_else(|| item.span()).or(span);
            let Some(inner) = item.as_table_like() else { break };
            table = inner;
        }
        span
    });
    Problem::new(text, span, what)
}

type Layer = BTreeMap<Id, Value>;

/// What the file sets. All else has its default.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settings {
    set: Layer,
    profiles: BTreeMap<String, Layer>,
}

impl Settings {
    /// The value for a profile, or without one: the profile's own, else the
    /// file's, else the default.
    pub fn get<'a>(&'a self, setting: &'a Setting, profile: Option<&str>) -> &'a Value {
        let own = profile.and_then(|p| self.profiles.get(p)?.get(&setting.id));
        own.or_else(|| self.set.get(&setting.id)).unwrap_or(&setting.default)
    }

    /// Whether the file says anything about a setting at that place.
    pub fn is_set(&self, id: &str, profile: Option<&str>) -> bool {
        match profile {
            Some(name) => self.profiles.get(name).is_some_and(|p| p.contains_key(id)),
            None => self.set.contains_key(id),
        }
    }

    /// Lays a value over what the file says.
    pub fn lay(&mut self, id: &str, value: Value) {
        self.set.insert(id.into(), value);
    }

    pub fn profiles(&self) -> impl Iterator<Item = &str> {
        self.profiles.keys().map(String::as_str)
    }
}

/// Reads a small file that is a table of a known kind as a whole.
pub fn table(text: &str, schema: &Schema) -> Result<Values, Problem> {
    let document = Document::parse(text).map_err(|e| Problem::new(text, e.span(), e.message()))?;
    let mut values: Values = document.iter().map(|(name, item)| (name.to_string(), json(item))).collect();
    schema.check(&mut values).map_err(|e| {
        let what = e.to_string();
        let name = what.split([':', '.']).next().unwrap_or_default().to_string();
        problem_at(text, &[&name], what)
    })?;
    Ok(values)
}

/// Reads the text of a settings file. One that is no TOML is an error as a whole.
/// Else what is wrong is left out and told, and the rest counts. Tables with the names
/// in `absent` belong to plugins that are not running, so nobody can say if they are right.
///
/// Other files that it names are left to [`gather`].
pub fn read<H>(text: &str, registry: &Registry<H>, absent: &[String]) -> Result<(Settings, Vec<Problem>), Problem> {
    let mut settings = Settings::default();
    let problems = read_over(text, registry, absent, &mut settings)?;
    Ok((settings, problems))
}

/// Lays what a text says over what is there.
fn read_over<H>(text: &str, registry: &Registry<H>, absent: &[String], settings: &mut Settings) -> Result<Vec<Problem>, Problem> {
    let document = Document::parse(text).map_err(|e| Problem::new(text, e.span(), e.message()))?;
    let mut reader = Reader { text, registry, problems: Vec::new() };
    let begins = |s: &Setting, name: &str| s.id.split_once('.').is_some_and(|(first, _)| first == name);
    let unknown = |name: &str| absent.iter().any(|a| a == name) && !registry.settings().any(|(_, s)| begins(s, name));
    for (name, item) in document.iter() {
        if unknown(name) || name == include::INCLUDE {
            continue;
        }
        if name != PROFILES {
            reader.item(document.as_table(), name, name, item, None, &mut settings.set);
            continue;
        }
        let Some(profiles) = item.as_table_like() else {
            reader.problem(item.span(), "`profiles` must be a table. Put each profile under a heading such as `[profiles.work]`.");
            continue;
        };
        for (profile, item) in profiles.iter() {
            let Some(table) = item.as_table_like() else {
                reader.problem(item.span(), format!("Profile `{profile}` must be a table. Put its settings under a heading such as `[profiles.{profile}]`."));
                continue;
            };
            let layer = settings.profiles.entry(profile.into()).or_default();
            table.iter().filter(|(name, _)| !unknown(name)).for_each(|(name, item)| reader.item(table, name, name, item, Some(profile), layer));
        }
    }
    reader.problems.sort_by_key(|p| (p.line, p.column));
    Ok(reader.problems)
}

/// Reads the file at a path. `None` means that there is none, which is no error.
pub fn load(path: &Path) -> Result<Option<String>, Problem> {
    let first = |what: String| Problem { file: None, line: 1, column: 1, what };
    let size = match std::fs::metadata(path) {
        Ok(found) if found.is_file() => found.len(),
        Ok(_) => return Err(first("The settings file cannot be read because something else, such as a folder, is in its place. Move or rename it.".into())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(first(e.to_string())),
    };
    if size > MOST_BYTES {
        return Err(first(TOO_LARGE.into()));
    }
    let bytes = std::fs::read(path).map_err(|e| first(e.to_string()))?;
    String::from_utf8(bytes).map(Some).map_err(|e| {
        let good = String::from_utf8_lossy(&e.as_bytes()[..e.utf8_error().valid_up_to()]).into_owned();
        Problem::new(&good, Some(good.len()..good.len()), "The settings file contains an unreadable character. Save it with UTF-8 encoding.")
    })
}

struct Reader<'a, H> {
    text: &'a str,
    registry: &'a Registry<H>,
    problems: Vec<Problem>,
}

impl<H> Reader<'_, H> {
    fn problem(&mut self, span: Option<Range<usize>>, what: impl Into<String>) {
        self.problems.push(Problem::new(self.text, span, what));
    }

    fn item(&mut self, parent: &dyn TableLike, key: &str, id: &str, item: &Item, profile: Option<&str>, layer: &mut Layer) {
        let place = || parent.key(key).and_then(|k| k.span()).or_else(|| item.span());
        if let Some((_, setting)) = self.registry.settings().find(|(_, s)| s.id == id) {
            if setting.scope == SettingScope::Hand {
                return self.problem(place(), format!("Setting `{id}` is ignored in the settings file for safety. Change it in the settings window instead."));
            }
            if profile.is_some() && setting.scope == SettingScope::Global {
                return self.problem(place(), format!("Setting `{id}` cannot be set per profile. Move it out of the profile."));
            }
            let mut value = json(item);
            match setting.kind.check(&mut value) {
                Ok(()) => match (layer.get_mut(id), value) {
                    // Keys of the person's own stand beside those of a file that was taken in.
                    (Some(Value::Object(there)), Value::Object(more)) if matches!(setting.kind, Kind::Map { .. }) => there.extend(more),
                    (_, value) => drop(layer.insert(id.into(), value)),
                },
                Err(error) => self.problem(item.span().or_else(place), format!("`{id}`: {error}")),
            }
            return;
        }
        let inside = format!("{id}.");
        if let Some(table) = item.as_table_like()
            && self.registry.settings().any(|(_, s)| s.id.starts_with(&inside))
        {
            return table.iter().for_each(|(key, item)| self.item(table, key, &format!("{id}.{key}"), item, profile, layer));
        }
        let wrong = match self.nearest(id) {
            Some(near) => format!("Unknown setting `{id}`. Check the spelling, or try `{near}`."),
            None => format!("Unknown setting `{id}`. Check the spelling or remove it."),
        };
        self.problem(place(), wrong);
    }

    /// The setting, or group of them, whose name is closest to one that is not there.
    fn nearest(&self, id: &str) -> Option<String> {
        let depth = id.matches('.').count() + 1;
        let names = self.registry.settings().filter(|(_, s)| s.id.split('.').count() >= depth);
        let near = names.map(|(_, s)| s.id.split('.').take(depth).collect::<Vec<_>>().join("."));
        near.map(|name| (steps(id, &name), name)).filter(|(steps, _)| *steps <= 1 + id.chars().count() / 5).min().map(|(_, name)| name)
    }
}

/// How many letters have to be put in, taken out or changed to get from one to the other.
fn steps(from: &str, to: &str) -> usize {
    let to: Vec<char> = to.chars().collect();
    let mut row: Vec<usize> = (0..=to.len()).collect();
    // A name of any length may stand in the file.
    for (i, a) in from.chars().take(100).enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, b) in to.iter().enumerate() {
            let changed = corner + usize::from(a != *b);
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    row[to.len()]
}

fn json(item: &Item) -> Value {
    if let Some(table) = item.as_table_like() {
        return table.iter().map(|(k, v)| (k.to_string(), json(v))).collect::<Map<_, _>>().into();
    }
    match item {
        Item::ArrayOfTables(tables) => tables.iter().map(|t| json(&Item::Table(t.clone()))).collect(),
        Item::Value(value) => plain(value),
        _ => Value::Null,
    }
}

fn plain(value: &toml_edit::Value) -> Value {
    use toml_edit::Value as Toml;
    match value {
        Toml::String(s) => s.value().as_str().into(),
        Toml::Integer(n) => (*n.value()).into(),
        // JSON has no word for infinity, and no setting takes it.
        Toml::Float(n) => (*n.value()).into(),
        Toml::Boolean(b) => (*b.value()).into(),
        Toml::Datetime(d) => d.value().to_string().into(),
        Toml::Array(items) => items.iter().map(plain).collect(),
        Toml::InlineTable(table) => table.iter().map(|(k, v)| (k.to_string(), plain(v))).collect::<Map<_, _>>().into(),
    }
}
