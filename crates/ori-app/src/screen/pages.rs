//! Which pages there are, what is on them, and how a setting and its values are called.

use super::Entry;
use super::values::written;
use crate::picker::{Choice, Item};
use crate::settings::{PAGES, Page};
use ori_core::{Kind, Later, Setting, SettingScope};
use serde_json::{Value, json};

/// A page that has something on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub under: String,
    /// All that is not as it comes, wherever else it stands.
    pub changed: bool,
    /// What was on that page since it was opened. It stays there when it is set back, or the
    /// rows below would come under the pointer.
    pub kept: Vec<String>,
}

const CHANGED: (&str, &str) = ("changed", "Changed");

impl Listed {
    pub fn has(&self, entry: &Entry) -> bool {
        if self.changed { entry.differs || self.kept.contains(&entry.setting.id) } else { page(&entry.setting) == self.id }
    }
}

/// Whether two values are the same. A number may be written with a fraction or without.
pub fn alike(a: &Value, b: &Value) -> bool {
    a == b || a.as_f64().is_some_and(|a| b.as_f64() == Some(a))
}

/// Ours if it is one, however a plugin wrote its capitals.
fn known(page: &str) -> Option<&'static Page> {
    PAGES.iter().find(|p| p.id.eq_ignore_ascii_case(page))
}

/// The id of the page that a setting is on. That of a plugin is what it is called.
pub fn page(setting: &Setting) -> &str {
    let page = setting.page.split('/').next().unwrap_or_default();
    known(page).map_or(page, |p| p.id)
}

/// What the page and the group of a setting are called.
pub fn headings(setting: &Setting) -> (&str, &str) {
    let (page, group) = setting.page.split_once('/').unwrap_or((&setting.page, ""));
    let Some(known) = known(page) else { return (page, group) };
    (known.name, known.groups.iter().find(|g| g.0.eq_ignore_ascii_case(group)).map_or(group, |g| g.1))
}

/// What a setting is called where its group does not stand over it. Its title is short, as
/// "Light" is, and says little without the group.
pub fn alone(setting: &Setting) -> String {
    let (group, title) = (headings(setting).1, &setting.title);
    if group.is_empty() || same(title).contains(&same(group)) { title.clone() } else { format!("{group}: {title}") }
}

/// On which systems a setting does something, if it does nothing on this one.
pub fn elsewhere(setting: &Setting) -> Option<String> {
    let names: Vec<_> = setting.systems.iter().map(|s| s.name()).collect();
    (!setting.counts()).then(|| format!("{} only", names.join(" and ")))
}

pub fn later(what: Later) -> &'static str {
    match what {
        Later::Shells => "Applies to new shells",
        Later::Windows => "Applies to new windows",
        Later::Start => "Applies after restart",
    }
}

/// Ours in their order, those of plugins, and what was changed, with what is `kept` there. For a profile only those
/// where something can differ in it, and none for what does nothing here.
pub fn listed(entries: &[Entry], profile: bool, kept: Vec<String>) -> Vec<Listed> {
    let own: Vec<&Entry> = entries.iter().filter(|e| !profile || e.setting.scope == SettingScope::Profile).collect();
    let there: Vec<&&Entry> = own.iter().filter(|e| e.counts()).collect();
    let ours = PAGES.iter().filter(|p| there.iter().any(|e| page(&e.setting) == p.id));
    let mut out: Vec<Listed> = ours.map(|p| Listed { id: p.id.into(), name: p.name.into(), under: p.under.into(), changed: false, kept: Vec::new() }).collect();
    for entry in &there {
        let name = page(&entry.setting);
        if !out.iter().any(|p| p.id == name) {
            out.push(Listed { id: name.into(), name: name.into(), under: "Plugin settings".into(), changed: false, kept: Vec::new() });
        }
    }
    // Last, so that the others stay where they are when it comes.
    if !kept.is_empty() || own.iter().any(|e| e.differs) {
        out.push(Listed { id: CHANGED.0.into(), name: CHANGED.1.into(), under: "Summary".into(), changed: true, kept });
    }
    out
}

/// Half of the world writes some words otherwise, plugins too.
pub fn same(text: &str) -> String {
    text.to_lowercase().replace("colou", "colo").replace("centre", "center").replace("imise", "imize")
}

/// The texts of a setting as they are searched, what counts most first. To make them takes far
/// longer than to look through them.
#[derive(Debug, Clone, PartialEq)]
pub struct Folded([String; 4]);

impl Folded {
    /// Whether two settings have the same texts here.
    pub fn is_shared(a: &Setting, b: &Setting) -> bool {
        let short = a.id == b.id && a.title == b.title && a.also == b.also && a.page == b.page;
        short && a.help == b.help && a.docs == b.docs && a.options == b.options
    }

    pub fn of(setting: &Setting) -> Self {
        let options = setting.options.iter().map(|o| o.title.as_str()).collect::<Vec<_>>().join(" ");
        let (page, group) = headings(setting);
        Self([setting.title.clone(), format!("{} {}", setting.id, setting.also), format!("{page} {group} {options}"), setting.about()].map(|t| same(&t)))
    }

    /// How far down a setting stands among what was searched for: nowhere if a word is not in
    /// it, and first if all are in its title. The words have to be the [`same`] too.
    pub fn place(&self, words: &[String]) -> Option<usize> {
        words.iter().map(|w| self.0.iter().position(|t| t.contains(w))).sum()
    }

    /// Whether a word stands where it is on show, and not only in the long texts.
    fn shows(&self, word: &str) -> bool {
        self.0[..3].iter().any(|t| t.contains(word))
    }
}

/// The most characters of a phrase that tells why a setting was found.
const PHRASE: usize = 60;

/// Where a setting has a word that nothing shown of it has: the phrase around that word in
/// its long texts. Without it nobody could tell why the search found it. The words have to be
/// the [`same`].
pub fn why(entry: &Entry, folded: &Folded, words: &[String]) -> Option<String> {
    let setting = &entry.setting;
    let mut hidden = words.iter().filter(|w| !folded.shows(w)).peekable();
    hidden.peek()?;
    let told = same(&told(entry));
    let word = hidden.find(|w| !told.contains(*w))?;
    let texts = std::iter::once(&setting.docs).chain(setting.options.iter().map(|o| &o.docs));
    texts.flat_map(|t| t.split_inclusive(". ")).find(|s| same(s).contains(word)).map(|s| around(s.trim(), word))
}

/// As much of a sentence around a word as is read at a glance.
fn around(sentence: &str, word: &str) -> String {
    let all: Vec<&str> = sentence.split_whitespace().collect();
    let long = |from: usize, to: usize| all[from..to].iter().map(|w| w.chars().count() + 1).sum::<usize>() > PHRASE - 6;
    if !long(0, all.len()) {
        return sentence.trim_end_matches('.').into();
    }
    let at = all.iter().position(|w| same(w).contains(word)).unwrap_or(0);
    let (mut from, mut to) = (at, at + 1);
    while from > 0 && !long(from - 1, to) && at - from < 3 {
        from -= 1;
    }
    while to < all.len() && !long(from, to + 1) {
        to += 1;
    }
    while from > 0 && !long(from - 1, to) {
        from -= 1;
    }
    let (before, after) = (if from > 0 { "... " } else { "" }, if to < all.len() { " ..." } else { "" });
    format!("{before}{}{after}", all[from..to].join(" ").trim_end_matches(['.', ',']))
}

/// Whether all there is to choose from stands side by side, for one click. More, or longer
/// names, are a list.
pub fn beside(setting: &Setting) -> bool {
    let Kind::Choice { options } = &setting.kind else { return false };
    let letters: usize = options.iter().map(|o| name_of(setting, o).chars().count()).sum();
    options.len() <= 4 && letters + 3 * options.len() <= 34
}

/// Whether it is too much to be set on a page, which then only leads to its place in the file.
pub fn is_filed(setting: &Setting) -> bool {
    setting.id == "input.modes"
}

pub const OPEN: &str = "Edit in settings file";

/// What a word of a choice is called.
pub fn name_of<'a>(setting: &'a Setting, word: &'a str) -> &'a str {
    setting.options.iter().find(|o| o.word == word).map_or(word, |o| &o.title)
}

/// All there is to choose from, with what each does.
pub fn choices(setting: &Setting) -> Vec<Item> {
    let Kind::Choice { options } = &setting.kind else { return Vec::new() };
    let help = |word: &str| setting.options.iter().find(|o| o.word == word).map_or(String::new(), |o| o.help.clone());
    options.iter().map(|word| Item { title: name_of(setting, word).into(), detail: help(word), keys: String::new(), also: word.clone(), choice: Choice::Value(json!(word)) }).collect()
}

/// The few words under the name of a setting. A list that takes only certain words says
/// which, by what is declared, unless it has something else to tell.
pub fn help(setting: &Setting) -> String {
    match &setting.kind {
        Kind::List { of } if setting.help.is_empty() => match &**of {
            Kind::Choice { options } => {
                let names = options.iter().map(|o| format!("`{o}`")).collect::<Vec<_>>().join(", ");
                format!("Allowed: {names}")
            }
            _ => String::new(),
        },
        _ => setting.help.clone(),
    }
}

/// What the choice that is made does.
pub fn meaning(entry: &Entry) -> Option<&str> {
    entry.setting.options.iter().find(|o| entry.value == json!(o.word)).map(|o| o.help.as_str()).filter(|h| !h.is_empty())
}

/// Why it does nothing here or not at once, what it is for, and what the choice that is made does.
pub fn told(entry: &Entry) -> String {
    let only = (!entry.counts()).then(|| format!("{}.", entry.idle));
    let note = (!entry.noted().is_empty()).then(|| format!("{}.", entry.noted()));
    let help = help(&entry.setting);
    [only.as_deref(), note.as_deref(), Some(help.as_str()), meaning(entry)].into_iter().flatten().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The same as [`named`], and what counts in its place where there is none.
pub fn shown(entry: &Entry, value: &Value) -> String {
    let none = value.as_array().is_some_and(Vec::is_empty);
    if none && !entry.unset.is_empty() { entry.unset.clone() } else { named(&entry.setting, value) }
}

/// A value in words for people.
pub fn named(setting: &Setting, value: &Value) -> String {
    let unit = |text: String| if setting.unit.is_empty() { text } else { format!("{text} {}", setting.unit) };
    match value {
        Value::Null => "none".into(),
        Value::Bool(on) => if *on { "on" } else { "off" }.into(),
        Value::String(text) if text.is_empty() => "none".into(),
        Value::String(word) if matches!(setting.kind, Kind::Choice { .. }) => name_of(setting, word).into(),
        Value::Number(_) => unit(written(value)),
        Value::Array(all) if all.is_empty() => "none".into(),
        Value::Array(all) => all.iter().map(written).collect::<Vec<_>>().join(", "),
        Value::Object(all) if all.is_empty() => "none".into(),
        other => written(other),
    }
}
