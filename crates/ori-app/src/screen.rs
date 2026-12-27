//! The settings screen. What is on it comes from the registry: a setting that is
//! declared, by the app or a plugin, has its page, its row and its controls here
//! without another word. It only holds state; [`Act`] says what a click or key means.

mod finder;
mod keys;
mod look;
mod pages;
mod preview;
mod values;

use crate::keys::Chord;
use crate::picker::{Did, Item, Picker};
use ori_core::{Kind, Setting, SettingScope, Values};
use ori_mux::ContentId;
use ori_render::quad::Rgba;
use ori_ui::{Field, find};
use ori_vt::input::{Key, Mods, Named};
use serde_json::{Value, json};
use std::cell::OnceCell;
use finder::Finder;
use pages::{Folded, Listed, is_filed, listed, same};
use values::{items, read, step, with_item};

pub use keys::{Bound, Row, plain};
pub use look::SIZE;
pub use pages::{alike, elsewhere};
pub use preview::Sample;
pub use values::written;

/// A setting with what it is at the moment.
#[derive(Debug, Clone)]
pub struct Entry {
    pub setting: Setting,
    pub value: Value,
    /// The file or an unsaved change says something about it here.
    pub set: bool,
    /// It is not what it would be without that.
    pub differs: bool,
    pub unsaved: bool,
    /// What there is to choose from, where that is known.
    pub offers: Vec<Item>,
    /// Colours to show beneath it.
    pub swatches: Vec<Rgba>,
    /// What counts as long as nothing is in it, if there is more to say than that.
    pub unset: String,
    /// Why it does nothing here, in a few words. Empty where it does something.
    pub idle: String,
    /// Why one may see nothing of it as things are.
    pub note: &'static str,
}

impl Entry {
    /// Why one may see nothing of a change.
    fn noted(&self) -> &str {
        if self.note.is_empty() { self.setting.later.map_or("", pages::later) } else { self.note }
    }

    fn counts(&self) -> bool {
        self.idle.is_empty()
    }
}

/// All that the screen shows of the app.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub entries: Vec<Entry>,
    pub profiles: Vec<String>,
    pub path: String,
    pub problem: Option<String>,
    pub unsaved: usize,
    /// There is a save to take back, or if true one to do again.
    pub revert: Option<bool>,
    /// What the text of a pane looks like now.
    pub sample: Option<Sample>,
    /// Every command with its keys.
    pub keys: Vec<Row>,
}

/// A place that can be pointed at or reached with the keys. Numbers are places among
/// all settings, and among the items of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    Search,
    Page(usize),
    Profile,
    Close,
    Value(usize),
    Less(usize),
    More(usize),
    /// One of the few there are to choose from.
    Option(usize, usize),
    /// A number as a place along a line.
    Slide(usize),
    Item(usize, usize),
    Up(usize, usize),
    Remove(usize, usize),
    Add(usize),
    /// Adds an entry named by the next key pressed.
    Record(usize),
    /// Gives a command the next key pressed.
    Give(usize),
    /// The words that are looked for in the list of keys.
    Find,
    /// Has the next key looked for in it.
    Press,
    /// All of the list again.
    Clear,
    /// The list, or with true the other settings of its page.
    Half(bool),
    /// A key of a command, which a click takes away.
    Take(usize, usize),
    Reset(usize),
    Command(&'static str),
}

/// What was asked for, and has to wait until it is said what becomes of changes.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    Run(String, Values),
    /// A pane goes whose program has ended. With it, whether the system ended that.
    End(ContentId, bool),
}

/// What is to be done about it.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Nothing,
    Shown,
    Close,
    /// A setting, by its id, and none to take it out of the file.
    Set(String, Option<Value>),
    /// Another profile is looked at.
    Turn,
    Run(&'static str),
    /// Saves what waits or throws it away, closes the screen, and does this.
    Leave(bool, Option<Next>),
    /// The file at the place of a setting.
    File(String),
}

/// What of the page with the list of keys is on show. Of others, and of what was searched, it is all.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    All,
    List,
    More,
}

struct Edit {
    entry: usize,
    /// The item of a list or map; without it, the value as a whole.
    item: Option<usize>,
    field: Field,
    problem: Option<String>,
}

/// What a list that is open is for.
enum Pick {
    Value(usize),
    Item(usize, usize),
    /// The command for a key.
    Named(usize, String),
    Profile,
    /// What becomes of changes, with what is to be done after that.
    Leave(Option<Next>),
}

/// What the next key is for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Awaited {
    /// To be named in this setting.
    Setting(usize),
    /// To run this command.
    Command(usize),
    /// To see what runs by it.
    Finding,
}

pub struct Screen {
    facts: Facts,
    /// The texts of each entry as they are searched, once somebody does.
    folded: OnceCell<Vec<Folded>>,
    pages: Vec<Listed>,
    page: usize,
    profile: Option<String>,
    search: Field,
    finder: Finder,
    at: Spot,
    edit: Option<Edit>,
    pick: Option<(Pick, Picker)>,
    recording: Option<Awaited>,
    /// What a key did until it was given to this command.
    note: Option<(usize, String)>,
    offset: f64,
    /// Whether the place with the keyboard has to be on show, which it need not be
    /// after the wheel turned.
    reveal: bool,
    /// How far down the list of pages is.
    down: f64,
    /// The page that this list was last brought to. It is left alone until that is another.
    brought: Option<usize>,
}

pub const SAVE: &str = "settings.save";
pub const CANCEL: &str = "settings.cancel";
pub const REVERT: &str = "settings.revert";
const MAKE: &str = "theme.make";
pub const FILE: &str = "settings.edit";

fn chosen(offers: &[Item], hint: &str) -> Picker {
    Picker::new(hint, offers.to_vec())
}

impl Screen {
    pub fn new(profile: Option<String>, facts: Facts) -> Self {
        let mut screen = Self {
            facts: Facts::default(),
            folded: OnceCell::new(),
            pages: Vec::new(),
            page: 0,
            profile,
            search: Field::default(),
            finder: Finder::default(),
            at: Spot::Search,
            edit: None,
            pick: None,
            recording: None,
            note: None,
            offset: 0.0,
            reveal: true,
            down: 0.0,
            brought: None,
        };
        screen.update(facts);
        screen
    }

    /// Takes on what is so now.
    pub fn update(&mut self, facts: Facts) {
        let name = self.pages.get(self.page).map(|p| p.name.clone());
        // What is on the page of changes when it is looked at stays there until it is left.
        let kept = match self.pages.get(self.page).filter(|p| p.changed) {
            Some(page) => self.facts.entries.iter().filter(|e| page.has(e)).map(|e| e.setting.id.clone()).collect(),
            None => Vec::new(),
        };
        self.pages = listed(&facts.entries, self.profile.is_some(), kept);
        self.page = name.and_then(|n| self.pages.iter().position(|p| p.name == n)).unwrap_or(0);
        // What a setting is called is declared once. A value that changes, as while a number is
        // pulled along its line, leaves it as it was.
        let alike = self.facts.entries.len() == facts.entries.len() && self.facts.entries.iter().zip(&facts.entries).all(|(a, b)| Folded::is_shared(&a.setting, &b.setting));
        if !alike {
            self.folded.take();
        }
        self.facts = facts;
        if !self.spots().contains(&self.at) {
            self.at = match self.at {
                Spot::Item(e, _) | Spot::Up(e, _) | Spot::Remove(e, _) => Spot::Add(e),
                Spot::Reset(e) => Spot::Value(e),
                Spot::Take(row, _) if self.keyed().contains(&row) => Spot::Give(row),
                _ if self.part() == Part::List => Spot::Find,
                _ => Spot::Search,
            };
        }
    }

    pub fn profile(&self) -> Option<&str> {
        self.profile.as_deref()
    }

    /// The list that is open over the screen.
    pub fn picker(&self) -> Option<&Picker> {
        self.pick.as_ref().map(|p| &p.1)
    }

    pub fn picker_mut(&mut self) -> Option<&mut Picker> {
        self.pick.as_mut().map(|p| &mut p.1)
    }

    /// The line that is typed into.
    pub fn field(&self) -> &Field {
        self.edit.as_ref().map_or(if self.at == Spot::Find { &self.finder.field } else { &self.search }, |e| &e.field)
    }

    /// Whether what has the keyboard is a line.
    pub fn types(&self) -> bool {
        self.edit.is_some() || matches!(self.at, Spot::Search | Spot::Find)
    }

    fn part(&self) -> Part {
        let listed = |p: &Listed| !p.changed && (0..self.facts.entries.len()).any(|i| self.records(i) && p.has(&self.facts.entries[i]));
        if self.typed() || !self.pages.get(self.page).is_some_and(listed) {
            return Part::All;
        }
        if self.finder.more { Part::More } else { Part::List }
    }

    fn searched(&self) -> Vec<String> {
        self.search.text().split_whitespace().map(str::to_lowercase).collect()
    }

    /// The texts of the entry at this place, as they are searched.
    fn folded(&self, entry: usize) -> &Folded {
        &self.folded.get_or_init(|| self.facts.entries.iter().map(|e| Folded::of(&e.setting)).collect())[entry]
    }

    /// Why the search found a setting, if nothing else on its row tells.
    fn why(&self, entry: &Entry) -> Option<String> {
        if !self.typed() {
            return None;
        }
        let at = self.facts.entries.iter().position(|e| e.setting.id == entry.setting.id)?;
        pages::why(entry, self.folded(at), &self.sought())
    }

    /// The words that settings are searched for.
    fn sought(&self) -> Vec<String> {
        self.search.text().split_whitespace().map(same).collect()
    }

    fn typed(&self) -> bool {
        !self.search.text().trim().is_empty()
    }

    /// The settings on show, by their places: those of the page, or what was searched. One that
    /// does nothing here is there only for who searches it, or to be taken back.
    fn shown(&self) -> Vec<usize> {
        let page = self.pages.get(self.page);
        // Of a profile only what can differ in it.
        let there = |e: &&Entry| self.profile.is_none() || e.setting.scope == SettingScope::Profile;
        let all = self.facts.entries.iter().enumerate().filter(|(_, e)| there(e));
        if !self.typed() {
            let list = self.part() == Part::List;
            return all.filter(|(i, e)| page.is_some_and(|p| p.has(e) && (p.changed || e.counts())) && (!list || self.records(*i))).map(|(i, _)| i).collect();
        }
        // Beginnings of words fit nearly anything in a long text, so there words count.
        let words = self.sought();
        let mut found: Vec<_> = all.clone().filter_map(|(i, _)| Some((self.folded(i).place(&words)?, i))).collect();
        if found.is_empty() {
            found = all.filter_map(|(i, e)| find(self.search.text(), &e.setting.title, &[&e.setting.id]).map(|_| (0, i))).collect();
        }
        // Commands and their keys are found by the same words, after what is found itself.
        if !self.keyed().is_empty()
            && let Some(i) = (0..self.facts.entries.len()).find(|i| self.records(*i))
            && !found.iter().any(|f| f.1 == i)
        {
            found.push((usize::MAX, i));
        }
        // Among equals the list of keys is what people mean who look for keys.
        found.sort_by_key(|&(place, i)| (place, !self.records(i), i));
        found.into_iter().map(|f| f.1).collect()
    }

    /// The commands on show with their keys: all, or those that were searched for.
    fn keyed(&self) -> Vec<usize> {
        let words = self.searched();
        if self.profile.is_some() {
            return Vec::new();
        }
        match self.part() {
            Part::List => return (0..self.facts.keys.len()).filter(|i| self.finder.has(&self.facts.keys[*i])).collect(),
            Part::More => return Vec::new(),
            Part::All => {}
        }
        let found: Vec<_> = self.facts.keys.iter().enumerate().filter(|(_, r)| r.has(&words)).map(|(i, _)| i).collect();
        // Whoever looks for keys as such means all of them.
        let meant = || (0..self.facts.entries.len()).any(|i| self.records(i) && self.folded(i).place(&self.sought()).is_some());
        if found.is_empty() && meant() { (0..self.facts.keys.len()).collect() } else { found }
    }

    fn is_listed(&self, entry: usize) -> bool {
        let setting = &self.facts.entries[entry].setting;
        matches!(setting.kind, Kind::List { .. } | Kind::Map { .. }) && !is_filed(setting)
    }

    /// Every place the keys go through, in order.
    fn spots(&self) -> Vec<Spot> {
        let mut out = vec![Spot::Search];
        out.extend((0..self.pages.len()).map(Spot::Page));
        out.extend([Spot::Profile, Spot::Close]);
        let part = self.part();
        if part == Part::List {
            out.extend([Spot::Find, Spot::Press]);
        }
        if part != Part::All {
            out.extend([Spot::Half(false), Spot::Half(true)]);
        }
        if self.finding().is_some() && self.finder.is_used() && !self.seeks() {
            out.push(Spot::Clear);
        }
        for i in self.shown() {
            let entry = &self.facts.entries[i];
            if self.is_listed(i) {
                let ordered = matches!(entry.setting.kind, Kind::List { .. });
                for item in if self.records(i) { 0..0 } else { 0..items(&entry.value).len() } {
                    out.push(Spot::Item(i, item));
                    if ordered && item > 0 {
                        out.push(Spot::Up(i, item));
                    }
                    out.push(Spot::Remove(i, item));
                }
                if self.records(i) && part != Part::List {
                    out.push(Spot::Record(i));
                }
                if part != Part::List {
                    out.push(Spot::Add(i));
                }
                for row in if self.records(i) { self.keyed() } else { Vec::new() } {
                    out.extend((0..self.facts.keys[row].keys.len()).map(|n| Spot::Take(row, n)));
                    out.push(Spot::Give(row));
                }
            } else {
                out.push(Spot::Value(i));
            }
            out.extend(tool(&entry.setting.id).map(Spot::Command));
            if entry.set && part != Part::List {
                out.push(Spot::Reset(i));
            }
        }
        out.push(Spot::Command(FILE));
        if self.facts.unsaved > 0 {
            out.extend([Spot::Command(CANCEL), Spot::Command(SAVE)]);
        } else if self.facts.revert.is_some() {
            out.push(Spot::Command(REVERT));
        }
        out
    }

    /// Whether the names in it are keys, which are pressed rather than spelled.
    fn records(&self, entry: usize) -> bool {
        self.facts.entries[entry].setting.id == "input.keys"
    }

    fn go(&mut self, by: isize) {
        let spots = self.spots();
        let now = spots.iter().position(|s| *s == self.at).unwrap_or(0) as isize;
        self.at = spots[(now + by).rem_euclid(spots.len() as isize) as usize];
        self.reveal = true;
    }

    fn edit(&mut self, entry: usize, item: Option<usize>) {
        let value = &self.facts.entries[entry].value;
        let text = item.map_or_else(|| written(value), |i| items(value).get(i).cloned().unwrap_or_default());
        let mut field = Field::default();
        field.insert(&text);
        field.select_all();
        self.edit = Some(Edit { entry, item, field, problem: None });
    }

    fn set(&self, entry: usize, value: Value) -> Act {
        Act::Set(self.facts.entries[entry].setting.id.clone(), Some(value))
    }

    /// Takes what was typed as the value, or says what is wrong with it.
    fn finish(&mut self) -> Act {
        let Some(edit) = &mut self.edit else { return Act::Nothing };
        let entry = &self.facts.entries[edit.entry];
        let kind = &entry.setting.kind;
        let value = match edit.item {
            Some(item) => with_item(kind, &entry.value, item, edit.field.text()),
            None => read(kind, edit.field.text()),
        };
        match value {
            Ok(value) => {
                let (entry, same) = (edit.entry, value == entry.value);
                self.edit = None;
                if same { Act::Shown } else { self.set(entry, value) }
            }
            Err(problem) => {
                edit.problem = Some(problem);
                Act::Shown
            }
        }
    }

    /// Does what a place is for. Leaves a line that is typed into first.
    pub fn click(&mut self, spot: Spot) -> Act {
        let sought = self.seeks();
        (self.recording, self.note) = (None, None);
        let editing = self.edit.as_ref().map(|e| e.item.map_or(Spot::Value(e.entry), |i| Spot::Item(e.entry, i)));
        if editing == Some(spot) {
            return Act::Shown;
        }
        if self.edit.is_some() {
            // The value counts, and the next click finds the places as they are then.
            let act = self.finish();
            if act != Act::Shown || self.edit.is_some() {
                return act;
            }
        }
        self.at = spot;
        self.reveal = true;
        match spot {
            Spot::Search => {}
            Spot::Page(page) => {
                (self.page, self.offset) = (page, 0.0);
                if !self.pages[page].changed {
                    self.pages = listed(&self.facts.entries, self.profile.is_some(), Vec::new());
                }
                (self.search, self.finder) = (Field::default(), Finder::default());
                if self.part() == Part::List {
                    self.at = Spot::Find;
                }
            }
            Spot::Find => {}
            // The same button gives it up.
            Spot::Press if sought => {}
            Spot::Press => {
                self.finder.key = None;
                self.recording = Some(Awaited::Finding);
            }
            Spot::Clear => {
                self.finder.clear();
                (self.at, self.offset) = (Spot::Find, 0.0);
            }
            Spot::Half(more) => (self.finder.more, self.offset) = (more, 0.0),
            Spot::Profile => {
                let every = Item { title: look::GLOBAL.into(), detail: "Default for all profiles".into(), keys: String::new(), also: String::new(), choice: crate::picker::Choice::Value(Value::Null) };
                let own = self.facts.profiles.iter().map(|p| Item { title: p.clone(), detail: "Profile".into(), choice: crate::picker::Choice::Value(json!(p)), ..every.clone() });
                let list: Vec<_> = std::iter::once(every.clone()).chain(own).collect();
                self.pick = Some((Pick::Profile, chosen(&list, "Search or create profile")));
            }
            Spot::Value(i) => {
                let entry = &self.facts.entries[i];
                match &entry.setting.kind {
                    _ if is_filed(&entry.setting) => return Act::File(entry.setting.id.clone()),
                    Kind::Bool => return self.set(i, json!(entry.value != json!(true))),
                    Kind::Choice { .. } if pages::beside(&entry.setting) => return step(&entry.setting.kind, &entry.value, true).map_or(Act::Shown, |v| self.set(i, v)),
                    Kind::Choice { .. } => {
                        let mut list = chosen(&pages::choices(&entry.setting), &pages::alone(&entry.setting));
                        list.point_at(|c| *c == crate::picker::Choice::Value(entry.value.clone()));
                        self.pick = Some((Pick::Value(i), list));
                    }
                    _ if !entry.offers.is_empty() => self.pick = Some((Pick::Value(i), chosen(&entry.offers, &pages::alone(&entry.setting)))),
                    _ => self.edit(i, None),
                }
            }
            Spot::Less(i) | Spot::More(i) => {
                let entry = &self.facts.entries[i];
                self.at = Spot::Value(i);
                return step(&entry.setting.kind, &entry.value, matches!(spot, Spot::More(_))).map_or(Act::Shown, |v| self.set(i, v));
            }
            Spot::Option(i, n) => {
                self.at = Spot::Value(i);
                if let Kind::Choice { options } = &self.facts.entries[i].setting.kind
                    && let Some(word) = options.get(n)
                {
                    return self.set(i, json!(word));
                }
            }
            // It goes by where on it the pointer is, which `slide` is told.
            Spot::Slide(i) => self.at = Spot::Value(i),
            Spot::Item(i, item) => self.edit(i, Some(item)),
            Spot::Add(i) => {
                let entry = &self.facts.entries[i];
                let end = items(&entry.value).len();
                if entry.offers.is_empty() || self.records(i) {
                    self.edit(i, Some(end));
                } else {
                    let mut list = chosen(&entry.offers, &pages::alone(&entry.setting));
                    // What a plugin may do is read before it is let in.
                    list.whole = entry.setting.id == "plugins.enabled";
                    self.pick = Some((Pick::Item(i, end), list));
                }
            }
            Spot::Up(i, item) => {
                if let Some(mut all) = self.facts.entries[i].value.as_array().cloned().filter(|a| item < a.len() && item > 0) {
                    all.swap(item - 1, item);
                    self.at = if item > 1 { Spot::Up(i, item - 1) } else { Spot::Item(i, 0) };
                    return self.set(i, Value::Array(all));
                }
            }
            Spot::Remove(i, item) => {
                let entry = &self.facts.entries[i];
                if let Ok(value) = with_item(&entry.setting.kind, &entry.value, item, "") {
                    return self.set(i, value);
                }
            }
            Spot::Record(i) => self.recording = Some(Awaited::Setting(i)),
            Spot::Give(row) => self.recording = Some(Awaited::Command(row)),
            Spot::Take(row, n) => {
                if let Some(key) = self.facts.keys.get(row).and_then(|r| r.keys.get(n)) {
                    self.at = Spot::Give(row);
                    return self.change_keys(|own| keys::take(own, key));
                }
            }
            Spot::Reset(i) => return Act::Set(self.facts.entries[i].setting.id.clone(), None),
            Spot::Command(id) => return Act::Run(id),
            Spot::Close => return Act::Close,
        }
        Act::Shown
    }

    fn change_keys(&self, change: impl FnOnce(&Value) -> Value) -> Act {
        let Some(i) = (0..self.facts.entries.len()).find(|i| self.records(*i)) else { return Act::Nothing };
        self.set(i, change(&self.facts.entries[i].value))
    }

    /// Has a number follow the pointer along its line, `part` of the way from its least to
    /// its most.
    pub fn slide(&mut self, i: usize, part: f64) -> Act {
        self.edit = None;
        self.at = Spot::Value(i);
        let Some(entry) = self.facts.entries.get(i) else { return Act::Nothing };
        match values::along(&entry.setting.kind, part) {
            Some(value) if value != entry.value => self.set(i, value),
            _ => Act::Shown,
        }
    }

    /// The row that was chosen in the open list.
    pub fn choose(&mut self) -> Act {
        let Some((what, picker)) = self.pick.take() else { return Act::Nothing };
        let Some(crate::picker::Choice::Value(value)) = picker.chosen().map(|i| i.choice.clone()) else {
            self.pick = Some((what, picker));
            return Act::Nothing;
        };
        match what {
            Pick::Value(i) => self.set(i, value),
            Pick::Item(i, item) => {
                let entry = &self.facts.entries[i];
                with_item(&entry.setting.kind, &entry.value, item, &written(&value)).map_or(Act::Shown, |v| self.set(i, v))
            }
            Pick::Named(i, name) => {
                let mut all = self.facts.entries[i].value.as_object().cloned().unwrap_or_default();
                self.set(i, keys::give(&Value::Object(std::mem::take(&mut all)), &name, &value))
            }
            Pick::Profile => {
                self.profile = value.as_str().map(String::from);
                // What was changed for one says nothing of another.
                self.pages.iter_mut().for_each(|p| p.kept.clear());
                self.facts.entries.iter_mut().for_each(|e| e.differs = false);
                self.offset = 0.0;
                Act::Turn
            }
            Pick::Leave(next) => value.as_bool().map_or(Act::Shown, |save| Act::Leave(save, next)),
        }
    }

    /// Whether that question is open.
    pub fn asks_to_leave(&self) -> bool {
        matches!(self.pick, Some((Pick::Leave(_), _)))
    }

    /// Asks what is to become of the changes before it closes.
    pub fn ask_to_leave(&mut self, next: Option<Next>) {
        (self.recording, self.edit) = (None, None);
        self.pick = Some((Pick::Leave(next), crate::settings::asks()));
    }

    pub fn insert(&mut self, text: &str) {
        if let Some((_, picker)) = &mut self.pick {
            return picker.insert(text);
        }
        if let Some(edit) = &mut self.edit {
            edit.problem = None;
            return edit.field.insert(text);
        }
        if self.recording.is_some() {
            return;
        }
        // Whatever has the keyboard, letters search, and beside the list of keys they search that.
        if self.part() == Part::List && self.at != Spot::Search {
            self.at = Spot::Find;
            self.finder.field.insert(text);
        } else {
            self.at = Spot::Search;
            self.search.insert(text);
        }
        self.offset = 0.0;
    }

    /// `pages` if the pointer is on the list of those and not on the settings.
    pub fn wheel(&mut self, rows: isize, pages: bool) {
        let by = rows as f64 * 20.0;
        match &mut self.pick {
            Some((_, picker)) => picker.scroll(rows),
            None if pages => self.down = (self.down + by).max(0.0),
            None => {
                self.offset = (self.offset + by).max(0.0);
                self.reveal = false;
            }
        }
    }

    /// The page to have on show in the list.
    fn pointed(&self) -> usize {
        if let Spot::Page(p) = self.at { p } else { self.page }
    }

    pub fn press(&mut self, chord: Chord) -> Act {
        if let Some((Pick::Profile, picker)) = &self.pick
            && chord.key() == Some(Key::Named(Named::Enter))
            && picker.chosen().is_none()
        {
            // It is in the file as soon as something differs in it.
            let name = picker.field.text().trim().to_string();
            if !name.is_empty() {
                (self.profile, self.offset, self.pick) = (Some(name), 0.0, None);
                return Act::Turn;
            }
        }
        if let Some((_, picker)) = &mut self.pick {
            return match picker.press(chord) {
                Did::Nothing => Act::Nothing,
                Did::Something => Act::Shown,
                Did::Chose => self.choose(),
                Did::Close => {
                    self.pick = None;
                    Act::Shown
                }
            };
        }
        // A button of the mouse is pressed on something, and never comes here.
        let (Some(key), mods) = (chord.key(), chord.mods()) else { return Act::Nothing };
        let escape = key == Key::Named(Named::Escape) && mods == Mods::default();
        self.note = None;
        if self.seeks() {
            self.seek(&[chord]);
            return Act::Shown;
        }
        if let Some(what) = self.recording {
            // The key of the drop-down window never reaches a command.
            if matches!(key, Key::Named(named) if named.is_modifier()) || self.taken(chord).is_some() {
                return Act::Shown;
            }
            self.recording = None;
            match what {
                _ if escape => {}
                Awaited::Finding => {}
                Awaited::Setting(i) => {
                    let list = chosen(&self.facts.entries[i].offers, &format!("Action for {chord}"));
                    self.pick = Some((Pick::Named(i, chord.written()), list));
                }
                Awaited::Command(row) => {
                    let (written, Some(to)) = (chord.written(), self.facts.keys.get(row)) else { return Act::Shown };
                    if to.keys.iter().any(|k| plain(&k.written) == written) {
                        return Act::Shown;
                    }
                    let run = to.run.clone();
                    self.note = keys::did(&self.facts.keys, &written, row).map(|title| (row, format!("{chord} no longer runs {title}")));
                    return self.change_keys(|own| keys::give(own, &written, &run));
                }
            }
            return Act::Shown;
        }
        if escape {
            if self.edit.take().is_some() {
                return Act::Shown;
            }
            if self.typed() {
                self.search = Field::default();
                return Act::Shown;
            }
            if self.part() == Part::List && self.finder.is_used() {
                return self.click(Spot::Clear);
            }
            return Act::Close;
        }
        let editing = self.edit.is_some();
        match key {
            Key::Named(Named::Enter) if editing => return self.finish(),
            Key::Named(Named::Tab) if editing => {
                let act = self.finish();
                if self.edit.is_none() {
                    self.go(if mods.has(Mods::SHIFT) { -1 } else { 1 });
                }
                return act;
            }
            Key::Named(Named::Up | Named::Down) if editing => return Act::Shown,
            Key::Named(Named::Up) => self.go(-1),
            Key::Named(Named::Down) => self.go(1),
            Key::Named(Named::Tab) => self.go(if mods.has(Mods::SHIFT) { -1 } else { 1 }),
            Key::Named(Named::PageUp) if !editing => self.wheel(-20, false),
            Key::Named(Named::PageDown) if !editing => self.wheel(20, false),
            Key::Named(Named::Enter) if self.at == Spot::Search => {
                // To what was found first.
                let first = self.shown().first().copied();
                let Some(first) = first else { return Act::Shown };
                self.at = if self.is_listed(first) { Spot::Add(first) } else { Spot::Value(first) };
                self.reveal = true;
            }
            Key::Named(Named::Enter) if self.at == Spot::Find => {
                self.at = self.keyed().first().map_or(Spot::Find, |row| Spot::Give(*row));
                self.reveal = true;
            }
            Key::Named(Named::Enter) => return self.click(self.at),
            Key::Char(' ') if mods == Mods::default() && !self.types() => return self.click(self.at),
            Key::Char('s') if mods == Mods::CTRL || mods == Mods::SUPER => return Act::Run(SAVE),
            Key::Named(Named::Left | Named::Right) if !editing && matches!(self.at, Spot::Value(_)) => {
                let Spot::Value(i) = self.at else { return Act::Nothing };
                let entry = &self.facts.entries[i];
                let up = key == Key::Named(Named::Right);
                if entry.setting.kind == Kind::Bool {
                    return if entry.value == json!(up) { Act::Shown } else { self.set(i, json!(up)) };
                }
                return step(&entry.setting.kind, &entry.value, up).filter(|v| *v != entry.value).map_or(Act::Shown, |v| self.set(i, v));
            }
            _ => {
                if !self.types() {
                    return Act::Nothing;
                }
                let line = if self.at == Spot::Find { &mut self.finder.field } else { &mut self.search };
                let field = self.edit.as_mut().map_or(line, |e| &mut e.field);
                if !crate::picker::line::typed(field, chord) {
                    return Act::Nothing;
                }
                self.offset = if editing { self.offset } else { 0.0 };
            }
        }
        Act::Shown
    }

    /// Text on what a place is, for those who do not see it: its name, more about it,
    /// and whether it is on, if it can be.
    pub fn told(&self) -> Vec<(Spot, String, String, Option<bool>)> {
        let tell = |spot| {
            let entry = |i: usize| &self.facts.entries[i];
            let item = |i: usize, n: usize| items(&entry(i).value).get(n).cloned().unwrap_or_default();
            // What stands over a row is not read out with it.
            let title = |i: usize| pages::alone(&entry(i).setting);
            let plain = |text: String| (text, String::new(), None);
            match spot {
                Spot::Search => plain("Search settings".into()),
                Spot::Find => plain(finder::HINT.into()),
                Spot::Press => (if self.seeks() { finder::WAITS } else { finder::PRESS }.into(), self.finding().unwrap_or_default(), None),
                Spot::Clear => plain(finder::CLEAR.into()),
                Spot::Half(more) => (finder::half(more).into(), String::new(), Some(more == self.finder.more)),
                Spot::Page(p) => (self.pages[p].name.clone(), String::new(), Some(p == self.page && !self.typed())),
                Spot::Profile => plain(self.whose()),
                Spot::Value(i) if entry(i).setting.kind == Kind::Bool => (title(i), entry(i).setting.help.clone(), Some(entry(i).value == json!(true))),
                Spot::Value(i) if is_filed(&entry(i).setting) => (format!("{}: {}", title(i), pages::OPEN), entry(i).setting.help.clone(), None),
                Spot::Value(i) => (format!("{}: {}", title(i), pages::shown(entry(i), &entry(i).value)), self.why(entry(i)).map_or_else(|| pages::told(entry(i)), |why| format!("{} {why}", pages::told(entry(i))).trim().into()), None),
                Spot::Option(i, n) => {
                    let Kind::Choice { options } = &entry(i).setting.kind else { return plain(title(i)) };
                    let word = options.get(n).map_or("", String::as_str);
                    let help = entry(i).setting.options.iter().find(|o| o.word == word).map_or(String::new(), |o| o.help.clone());
                    (format!("{}: {}", title(i), pages::name_of(&entry(i).setting, word)), help, Some(entry(i).value == json!(word)))
                }
                Spot::Slide(i) => plain(title(i)),
                Spot::Item(i, n) => (format!("{}: {}", title(i), item(i, n)), entry(i).setting.help.clone(), None),
                Spot::Up(i, n) => plain(format!("Move {} up", item(i, n))),
                Spot::Remove(i, n) => plain(format!("Remove {}", item(i, n))),
                Spot::Add(i) => (format!("Add to {}", title(i)), entry(i).setting.help.clone(), None),
                Spot::Record(i) => plain(format!("Record key for {}", title(i))),
                Spot::Give(row) => {
                    let row = &self.facts.keys[row];
                    let now = row.keys.iter().map(|k| k.shown.as_str()).collect::<Vec<_>>().join(", ");
                    (format!("Add shortcut for {}", row.title), if now.is_empty() { "No shortcut set".into() } else { format!("Current: {now}") }, None)
                }
                Spot::Take(row, n) => {
                    let row = &self.facts.keys[row];
                    plain(format!("Remove shortcut {} from {}", row.keys.get(n).map_or("", |k| &k.shown), row.title))
                }
                Spot::Reset(i) => plain(format!("Reset {} to default: {}", title(i), pages::shown(entry(i), &entry(i).setting.default))),
                Spot::Less(i) => plain(format!("Decrease {}", title(i))),
                Spot::More(i) => plain(format!("Increase {}", title(i))),
                Spot::Command(id) => plain(self.label(id).into()),
                Spot::Close => plain("Close settings".into()),
            }
        };
        // The keys go to a choice as a whole, but each part of it can be pressed.
        let parts = |spot| match spot {
            Spot::Value(i) if pages::beside(&self.facts.entries[i].setting) => match &self.facts.entries[i].setting.kind {
                Kind::Choice { options } => options.len(),
                _ => 0,
            },
            _ => 0,
        };
        let all = self.spots().into_iter().flat_map(|s| {
            let of = if let Spot::Value(i) = s { i } else { 0 };
            std::iter::once(s).chain((0..parts(s)).map(move |n| Spot::Option(of, n)))
        });
        all.map(|s| (s, tell(s))).map(|(s, (name, more, on))| (s, name, more, on)).collect()
    }

    fn label(&self, command: &str) -> &'static str {
        if command == REVERT && self.facts.revert == Some(true) { AGAIN } else { label(command) }
    }

    pub fn focus(&self) -> Spot {
        self.at
    }

    pub fn state(&self) -> Value {
        let row = |i: usize| {
            let e = &self.facts.entries[i];
            json!({ "id": e.setting.id, "number": i, "value": e.value, "set": e.set, "unsaved": e.unsaved })
        };
        let command = |i: usize| {
            let r = &self.facts.keys[i];
            json!({ "number": i, "id": r.id, "title": r.title, "keys": r.keys.iter().map(|k| &k.shown).collect::<Vec<_>>() })
        };
        json!({
            "pages": self.pages.iter().map(|p| &p.id).collect::<Vec<_>>(), "page": self.pages.get(self.page).map(|p| &p.id), "profile": self.profile, "search": self.search.text(), "focus": name(self.at),
            "editing": self.edit.as_ref().map(|e| e.field.text()), "problem": self.edit.as_ref().and_then(|e| e.problem.clone()), "recording": self.recording.is_some(), "find": { "text": self.finder.field.text(), "key": self.finder.key.map(|k| k.to_string()), "more": self.finder.more, "said": self.finding() }, "note": self.note.as_ref().map(|n| &n.1),
            "commands": if self.shown().into_iter().any(|i| self.records(i)) { self.keyed() } else { Vec::new() }.into_iter().map(command).collect::<Vec<_>>(),
            "unsaved": self.facts.unsaved, "revert": self.facts.revert, "offset": self.offset, "rows": self.shown().into_iter().map(row).collect::<Vec<_>>(), "list": self.picker().map(Picker::state),
        })
    }

    /// The same for somebody who may not know what is in some settings.
    pub fn state_but(&self, kept: impl Fn(&str) -> bool) -> Value {
        let mut state = self.state();
        for row in state["rows"].as_array_mut().into_iter().flatten().filter(|r| r["id"].as_str().is_some_and(&kept)) {
            row["value"] = Value::Null;
            row["left_out"] = json!(true);
        }
        // What is wrong with it may repeat what was typed.
        if self.edit.as_ref().is_some_and(|e| kept(&self.facts.entries[e.entry].setting.id)) {
            state["editing"] = Value::Null;
            state["problem"] = Value::Null;
            state["left_out"] = json!(true);
        }
        state
    }
}

/// The command that a setting has a button for, beside what it can be set to.
fn tool(setting: &str) -> Option<&'static str> {
    (setting == "colors.scheme").then_some(MAKE)
}

const AGAIN: &str = "Redo last save";

fn label(command: &str) -> &'static str {
    match command {
        SAVE => "Save",
        CANCEL => "Cancel",
        REVERT => "Undo last save",
        MAKE => "Customize",
        _ => "Settings file",
    }
}

/// How a place is called from outside.
pub fn name(spot: Spot) -> String {
    match spot {
        Spot::Search => "setting search".into(),
        Spot::Page(p) => format!("setting page {p}"),
        Spot::Profile => "setting profile".into(),
        Spot::Close => "setting close".into(),
        Spot::Value(i) => format!("setting {i}"),
        Spot::Less(i) => format!("setting {i} less"),
        Spot::More(i) => format!("setting {i} more"),
        Spot::Option(i, n) => format!("setting {i} option {n}"),
        Spot::Slide(i) => format!("setting {i} slide"),
        Spot::Item(i, n) => format!("setting {i} item {n}"),
        Spot::Up(i, n) => format!("setting {i} up {n}"),
        Spot::Remove(i, n) => format!("setting {i} remove {n}"),
        Spot::Add(i) => format!("setting {i} add"),
        Spot::Record(i) => format!("setting {i} record"),
        Spot::Reset(i) => format!("setting {i} reset"),
        Spot::Give(row) => format!("setting command {row} add"),
        Spot::Find => "setting find".into(),
        Spot::Press => "setting find key".into(),
        Spot::Clear => "setting find all".into(),
        Spot::Half(more) => format!("setting keys {}", if more { "more" } else { "list" }),
        Spot::Take(row, n) => format!("setting command {row} key {n}"),
        Spot::Command(id) => id.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chrome::Area;
    use crate::commands::registry;
    use crate::picker::Choice;
    use ori_render::quad::Rect;
    use ori_render::text::{Text, TextOptions};
    use ori_ui::{Painted, Ruler, paint};
    use std::collections::BTreeMap;

    /// The screen with a file that is no more than a list of values.
    struct Stage {
        screen: Screen,
        set: BTreeMap<String, Value>,
    }

    impl Stage {
        fn new() -> Self {
            let mut stage = Self { screen: Screen::new(None, Facts::default()), set: BTreeMap::new() };
            stage.update();
            stage
        }

        fn update(&mut self) {
            let offer = |v: &str| Item { title: v.into(), detail: String::new(), keys: String::new(), also: String::new(), choice: Choice::Value(json!(v)) };
            let registry = registry();
            let entries = registry.settings_as_declared().into_iter().map(|s| Entry {
                idle: pages::elsewhere(s).unwrap_or_default(),
                setting: s.clone(),
                value: self.set.get(&s.id).unwrap_or(&s.default).clone(),
                set: self.set.contains_key(&s.id),
                differs: self.set.get(&s.id).is_some_and(|v| !alike(v, &s.default)),
                unsaved: self.set.contains_key(&s.id),
                offers: if s.id == "input.keys" { vec![offer("tab.new"), offer("tab.close")] } else { vec![] },
                swatches: vec![],
                unset: String::new(),
                note: "",
            });
            self.screen.update(Facts { entries: entries.collect(), unsaved: self.set.len(), ..Facts::default() });
        }

        /// What the app would do.
        fn done(&mut self, act: Act) -> Act {
            if let Act::Set(id, value) = &act {
                match value {
                    Some(value) => {
                        registry().check_setting(id, &mut value.clone()).unwrap();
                        self.set.insert(id.clone(), value.clone());
                    }
                    None => drop(self.set.remove(id)),
                }
                self.update();
            }
            act
        }

        fn keys(&mut self, keys: &str) {
            for key in keys.split(' ') {
                let act = self.screen.press(Chord::parse(key).unwrap());
                self.done(act);
            }
        }

        fn click(&mut self, spot: Spot) -> Act {
            let act = self.screen.click(spot);
            self.done(act)
        }

        fn entry(&self, id: &str) -> usize {
            self.screen.facts.entries.iter().position(|e| e.setting.id == id).unwrap()
        }

        /// The place of a setting, whose page is opened.
        fn open(&mut self, id: &str) -> usize {
            let i = self.entry(id);
            let page = pages::page(&self.screen.facts.entries[i].setting).to_string();
            self.click(Spot::Page(self.screen.pages.iter().position(|p| p.id == page).unwrap()));
            i
        }

        fn areas(&self, width: i32) -> Painted<Area> {
            self.within(width, 20_000)
        }

        fn within(&self, width: i32, height: i32) -> Painted<Area> {
            let colors = crate::theme::Theme::built_in().chrome;
            let mut text = Text::new(TextOptions::default(), 2048);
            let view = self.screen.view(&colors, None, "", width as f64, &mut Ruler { text: &mut text, scale: 1.0 });
            let mut out = Painted::default();
            paint(&view, Rect { x: 0, y: 0, width, height }, colors.surface, 1.0, &mut text, &mut out);
            out
        }
    }

    #[test]
    fn the_wheel_moves_the_list_of_pages_or_the_settings_and_a_chosen_page_is_brought_there() {
        let mut stage = Stage::new();
        // The pages in sight, of a window that has no room for all, and how far down both parts are.
        let shown = |stage: &mut Stage, height| {
            let out = stage.within(700, height);
            stage.screen.painted(&out.offsets);
            let seen: Vec<_> = out.areas.iter().filter_map(|a| if let Area::Setting(Spot::Page(p)) = a.0 { Some(p) } else { None }).collect();
            (seen, out.offsets)
        };
        let last = stage.screen.pages.len() - 1;
        let (seen, offsets) = shown(&mut stage, 300);
        assert!(seen.contains(&0) && !seen.contains(&last) && offsets == [0.0, 0.0], "{seen:?}");
        stage.screen.wheel(1000, true);
        let (seen, offsets) = shown(&mut stage, 300);
        assert!(seen.contains(&last) && !seen.contains(&0) && offsets[0] > 0.0 && offsets[1] == 0.0, "{seen:?} {offsets:?}");
        let end = offsets[0];
        stage.screen.wheel(3, false);
        assert_eq!(shown(&mut stage, 300).1, [end, 60.0], "the list stays");
        stage.screen.wheel(-1, true);
        assert_eq!(shown(&mut stage, 300).1, [end - 20.0, 60.0], "no turn is lost at its end");
        stage.click(Spot::Page(1));
        assert!(shown(&mut stage, 300).0.contains(&1));
        assert_eq!(shown(&mut stage, 20_000).1, [0.0, 0.0], "there is room for all");
    }

    /// Something else that a setting may be, as it would be typed.
    fn other(kind: &Kind, now: &Value) -> String {
        match kind {
            Kind::Integer { min, max } => if now.as_i64() == Some(*min) { max } else { min }.to_string(),
            Kind::Number { min, max } => if now.as_f64() == Some(*min) { max } else { min }.to_string(),
            Kind::Optional { of } => other(of, now),
            Kind::Choice { options } => options[0].clone(),
            Kind::List { of } => other(of, &Value::Null),
            Kind::Map { of } => format!("abcd = {}", other(of, &Value::Null)),
            Kind::Color => "#a0b0c0".into(),
            _ => "other".into(),
        }
    }

    #[test]
    fn every_setting_can_be_seen_changed_and_reset() {
        let mut s = Stage::new();
        let mut seen = 0;
        for page in 0..s.screen.pages.len() {
            s.click(Spot::Page(page));
            // The list of keys is tried by itself.
            if s.screen.part() == Part::List {
                s.click(Spot::Half(true));
            }
            for i in s.screen.shown() {
                seen += 1;
                let Entry { setting, value: before, .. } = s.screen.facts.entries[i].clone();
                let spot = if s.screen.is_listed(i) { Spot::Add(i) } else { Spot::Value(i) };
                for width in [860, 400] {
                    assert!(s.areas(width).areas.iter().any(|(a, r)| *a == Area::Setting(spot) && r.width > 8 && r.height > 8), "{} is not on show", setting.id);
                }
                if is_filed(&setting) {
                    assert_eq!(s.click(spot), Act::File(setting.id.clone()));
                    s.set.insert(setting.id.clone(), json!({ "resize": {} }));
                    s.update();
                    s.click(Spot::Reset(i));
                    assert!(!s.set.contains_key(&setting.id));
                    continue;
                }
                // One click is enough for these.
                if setting.kind == Kind::Bool || pages::beside(&setting) {
                    s.click(spot);
                } else if matches!(setting.kind, Kind::Choice { .. }) {
                    s.click(spot);
                    s.keys("down enter");
                } else {
                    s.click(spot);
                    s.screen.insert(&other(&setting.kind, &before));
                    s.keys("enter");
                }
                assert!(s.set.contains_key(&setting.id) && s.set[&setting.id] != before, "{} cannot be changed: {:?}", setting.id, s.screen.state());
                assert!(s.areas(860).areas.iter().any(|(a, _)| *a == Area::Setting(Spot::Reset(i))));
                s.click(Spot::Reset(i));
                assert!(!s.set.contains_key(&setting.id) && s.screen.facts.entries[i].value == before, "{} cannot be reset", setting.id);
            }
        }
        assert_eq!(seen, registry().settings().filter(|(_, s)| s.counts()).count());
    }

    #[test]
    fn what_does_nothing_on_this_system_is_only_for_who_looks_for_it_or_has_set_it() {
        let registry = registry();
        let shown = |s: &Stage, id: &str| s.screen.shown().contains(&s.entry(id));
        for (_, setting) in registry.settings().filter(|(_, s)| !s.counts()) {
            let mut s = Stage::new();
            let i = s.open(&setting.id);
            assert!(!shown(&s, &setting.id), "{} is on its page", setting.id);
            s.set.insert(setting.id.clone(), json!("something else"));
            s.update();
            assert!(!shown(&s, &setting.id));
            s.click(Spot::Page(s.screen.pages.iter().position(|p| p.changed).unwrap()));
            assert!(shown(&s, &setting.id), "{} cannot be taken back", setting.id);
            s.click(Spot::Reset(i));
            s.click(Spot::Search);
            s.screen.insert(&setting.id);
            assert!(shown(&s, &setting.id), "{} is not found", setting.id);
            assert!(pages::told(&s.screen.facts.entries[i]).contains(" only"));
        }
    }

    #[test]
    fn what_this_copy_cannot_do_says_why_to_who_looks_for_it() {
        let mut s = Stage::new();
        let i = s.open(crate::updates::SETTING);
        assert!(s.screen.shown().contains(&i));
        let mut facts = s.screen.facts.clone();
        facts.entries[i].idle = "There is a reason".into();
        s.screen.update(facts);
        assert!(!s.screen.shown().contains(&i), "it is on its page");
        s.click(Spot::Search);
        s.screen.insert(crate::updates::SETTING);
        assert!(s.screen.shown().contains(&i));
        assert!(pages::told(&s.screen.facts.entries[i]).starts_with("There is a reason."));
    }

    #[test]
    fn every_place_is_reached_with_the_keys_and_has_a_name() {
        let mut s = Stage::new();
        s.set.insert("text.family".into(), json!(["A", "B"]));
        s.update();
        let spots = s.screen.spots();
        for spot in &spots {
            assert_eq!(s.screen.focus(), *spot);
            s.keys("tab");
        }
        assert_eq!(s.screen.focus(), Spot::Search);
        let told = s.screen.told();
        let keyed = told.iter().map(|t| t.0).filter(|s| !matches!(s, Spot::Option(..)));
        assert!(keyed.eq(spots.iter().copied()) && told.iter().all(|t| !t.1.is_empty()));
        let painted = s.areas(860);
        assert!(spots.iter().all(|s| painted.areas.iter().any(|a| a.0 == Area::Setting(*s))), "some place is not painted");
    }

    #[test]
    fn numbers_step_and_what_is_wrong_is_said() {
        let mut s = Stage::new();
        let size = s.open("text.size");
        let default = s.screen.facts.entries[size].setting.default.clone();
        s.click(Spot::More(size));
        assert!(s.set["text.size"].as_f64() > default.as_f64());
        s.keys("right left left");
        assert_eq!(s.set["text.size"].as_f64(), default.as_f64());
        s.click(Spot::Value(size));
        s.screen.insert("9000");
        s.keys("enter");
        assert!(s.screen.state()["problem"].is_string() && s.set["text.size"] == default);
        // Leaving it is no way around that, and Escape is.
        assert_eq!(s.click(Spot::Page(1)), Act::Shown);
        assert!(s.screen.edit.is_some());
        s.keys("escape");
        assert!(s.screen.edit.is_none() && s.set["text.size"] == default);
        let step = |now: i64| step(&Kind::Integer { min: 0, max: 1_000_000 }, &json!(now), true).unwrap();
        assert_eq!([0, 34, 400, 10_000].map(step), [json!(1), json!(35), json!(410), json!(11_000)]);
    }

    #[test]
    fn lists_are_reordered_and_shortened() {
        let mut s = Stage::new();
        s.set.insert("text.family".into(), json!(["A", "B", "C"]));
        s.update();
        let i = s.open("text.family");
        s.click(Spot::Up(i, 2));
        assert_eq!(s.set["text.family"], json!(["A", "C", "B"]));
        s.keys("enter");
        assert_eq!(s.set["text.family"], json!(["C", "A", "B"]));
        s.click(Spot::Remove(i, 1));
        s.click(Spot::Item(i, 0));
        s.screen.insert("D");
        s.keys("enter");
        assert_eq!(s.set["text.family"], json!(["D", "B"]));
    }

    #[test]
    fn a_key_is_pressed_and_its_command_chosen() {
        let mut s = Stage::new();
        let i = s.open("input.keys");
        s.click(Spot::Record(i));
        s.keys("ctrl+shift+f5");
        s.screen.insert("close");
        s.keys("enter");
        assert_eq!(s.set["input.keys"], json!({ "ctrl+shift+f5": "tab.close" }));
        // Escape gives up, and is no key to bind.
        s.click(Spot::Record(i));
        s.keys("escape");
        assert!(s.screen.recording.is_none() && s.screen.pick.is_none());
        let kind = Kind::Map { of: Box::new(Kind::Any) };
        assert_eq!(with_item(&kind, &json!({ "a": "x", "b": 1 }), 0, "ctrl+= = {\"run\": \"y\"}").unwrap(), json!({ "ctrl+=": { "run": "y" }, "b": 1 }));
        assert!(with_item(&kind, &json!({}), 0, "nothing").is_err());
    }

    #[test]
    fn what_is_kept_in_a_setting_is_left_out_for_those_who_may_not_know_it() {
        let mut s = Stage::new();
        s.set.insert("input.keys".into(), json!({ "f5": { "run": "edit.paste", "text": "no-secret" } }));
        s.update();
        let i = s.open("input.keys");
        s.click(Spot::Half(true));
        s.click(Spot::Item(i, 0));
        assert!(s.screen.state()["editing"].as_str().unwrap().contains("no-secret"));
        assert_eq!(s.screen.state_but(|_| false), s.screen.state(), "whoever may know has all of it");
        let told = s.screen.state_but(|id| id == "input.keys");
        assert!(!told.to_string().contains("no-secret"), "{told}");
        let row = |id: &str| told["rows"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap().clone();
        assert_eq!((&row("input.keys")["left_out"], &told["left_out"]), (&json!(true), &json!(true)));
        assert!(row("input.keypad").get("left_out").is_none() && !row("input.keypad")["value"].is_null());
    }

    #[test]
    fn a_profile_begins_with_its_name() {
        let mut s = Stage::new();
        let told = |s: &Stage| s.screen.told().into_iter().find(|t| t.0 == Spot::Profile).unwrap().1;
        assert_eq!(told(&s), "Global");
        s.click(Spot::Profile);
        assert_eq!(s.screen.pick.as_ref().unwrap().1.chosen().unwrap().title, "Global");
        s.screen.insert("remote");
        assert_eq!(s.screen.press(Chord::parse("enter").unwrap()), Act::Turn);
        assert_eq!(s.screen.profile(), Some("remote"));
        assert_eq!(told(&s), "Profile: remote");
        let shown = s.screen.shown();
        assert!(!shown.is_empty() && shown.iter().all(|i| s.screen.facts.entries[*i].setting.scope == SettingScope::Profile));
    }

    #[test]
    fn words_find_what_people_look_for() {
        let mut s = Stage::new();
        let mut first = |typed: &str| {
            s.screen.search = Field::default();
            s.screen.insert(typed);
            s.screen.shown().iter().map(|i| s.screen.facts.entries[*i].setting.id.clone()).collect::<Vec<_>>()
        };
        for (typed, id) in [("font size", "text.size"), ("theme", "colors.scheme"), ("color scheme", "colors.scheme"), ("colour scheme", "colors.scheme"), ("transparency", "window.opacity"), ("quake", "dropdown.key"), ("shortcuts", "input.keys"), ("wallpaper", "window.picture"), ("cursor blink", "cursor.blink"), ("size font", "text.size"), ("scrollback", "scrollback.lines"), ("bold", "colors.bold"), ("lh", "text.line_height")] {
            assert_eq!(first(typed).first().map(String::as_str), Some(id), "{typed}");
        }
        assert!(first("bold").iter().any(|id| id == "text.bold_weight"));
        assert!(first("zzqx").is_empty());
    }

    #[test]
    fn the_search_goes_by_the_texts_there_are_now() {
        let mut s = Stage::new();
        s.screen.insert("zebra");
        assert!(s.screen.shown().is_empty() && s.screen.folded.get().is_some());
        let mut facts = s.screen.facts.clone();
        facts.entries[3].value = json!("another");
        s.screen.update(facts.clone());
        assert!(s.screen.folded.get().is_some(), "a value changes no text");
        facts.entries[3].setting.docs = "It is about zebras.".into();
        s.screen.update(facts.clone());
        assert_eq!(s.screen.shown(), [3]);
        facts.entries.remove(0);
        s.screen.update(facts);
        assert_eq!(s.screen.shown(), [2], "what a plugin brings and takes moves the others");
    }

    #[test]
    fn a_setting_has_its_group_beside_it_where_nothing_stands_over_it() {
        let mut s = Stage::new();
        let mut names = std::collections::HashMap::new();
        for entry in &s.screen.facts.entries {
            let on = pages::page(&entry.setting).to_string();
            if let Some(other) = names.insert((on, pages::alone(&entry.setting)), entry.setting.id.clone()) {
                panic!("{other} and {} are called the same", entry.setting.id);
            }
        }
        let light = s.open("colors.light_scheme");
        assert!(s.screen.told().iter().any(|t| t.0 == Spot::Value(light) && t.1.starts_with("Scheme: Light: ")));
        let mut setting = s.screen.facts.entries[light].setting.clone();
        setting.title = "Light scheme".into();
        assert_eq!(pages::alone(&setting), "Light scheme", "nothing is said twice");
    }

    #[test]
    fn a_setting_found_by_its_long_text_alone_says_why() {
        let mut s = Stage::new();
        let entry = &mut s.screen.facts.entries[0];
        entry.setting.docs = "Short. It goes on for a good while about many things before it speaks of zebras, and then for a while more.".into();
        let title = entry.setting.title.to_lowercase();
        let entry = &s.screen.facts.entries[0];
        let why = |words: &str| pages::why(entry, &Folded::of(&entry.setting), &words.split(' ').map(same).collect::<Vec<_>>());
        let told = why("zebra").unwrap();
        assert!(told.contains("zebras") && told.chars().count() <= 60, "{told}");
        assert_eq!(why("short").as_deref(), Some("Short"));
        assert_eq!((why(&title), why("nowhere")), (None, None));
    }

    #[test]
    fn letters_search_everywhere_and_escape_goes_back_step_by_step() {
        let mut s = Stage::new();
        s.click(Spot::Page(1));
        s.screen.insert("ligat");
        assert_eq!(s.screen.shown(), [s.entry("text.ligatures"), s.entry("text.letter_spacing")]);
        s.keys("enter space");
        assert_eq!(s.set["text.ligatures"], json!(false));
        s.keys("escape");
        assert!(!s.screen.typed() && s.screen.page == 1);
        assert!(s.screen.pages.last().unwrap().changed, "what was changed has no page");
        assert_eq!(s.screen.press(Chord::parse("escape").unwrap()), Act::Close);
    }

    #[test]
    fn who_leaves_with_changes_answers_first_and_escape_goes_on() {
        let mut s = Stage::new();
        let next = Some(Next::Run("app.quit".into(), Values::new()));
        for (keys, meant) in [("enter", Act::Leave(true, next.clone())), ("down enter", Act::Leave(false, next.clone())), ("down down enter", Act::Shown), ("escape", Act::Shown)] {
            s.screen.ask_to_leave(next.clone());
            let act = keys.split(' ').map(|k| s.screen.press(Chord::parse(k).unwrap())).last();
            assert_eq!((act, s.screen.picker().is_none()), (Some(meant), true), "{keys}");
        }
    }

    #[test]
    fn no_button_of_the_footer_takes_the_place_of_another() {
        let mut s = Stage::new();
        let place = |s: &Stage, width: i32, id| s.areas(width).areas.iter().find(|a| a.0 == Area::Setting(Spot::Command(id))).map(|a| a.1);
        for width in [860, 400] {
            s.set.insert("text.ligatures".into(), json!(false));
            s.update();
            let (cancel, save) = (place(&s, width, CANCEL).unwrap(), place(&s, width, SAVE).unwrap());
            assert!(place(&s, width, REVERT).is_none());
            s.set.clear();
            s.update();
            s.screen.facts.revert = Some(false);
            let back = place(&s, width, REVERT).unwrap();
            assert!(place(&s, width, CANCEL).is_none() && place(&s, width, SAVE).is_none());
            let apart = |r: Rect| back.x + back.width <= r.x || back.y + back.height <= r.y;
            assert!(apart(cancel) && apart(save), "{width}: {back:?} {cancel:?} {save:?}");
        }
    }

    #[test]
    fn a_choice_is_one_click_or_a_list_and_says_what_it_does() {
        let mut s = Stage::new();
        let i = s.open("panes.arrangement");
        s.click(Spot::Value(i));
        assert_eq!(s.screen.picker().unwrap().chosen().unwrap().title, "Manual", "the list does not begin where it is");
        s.keys("down enter");
        assert_eq!(s.set["panes.arrangement"], json!("columns"));
        let i = s.open("app.restore");
        s.click(Spot::Option(i, 1));
        assert_eq!(s.set["app.restore"], json!("text"));
        assert!(pages::told(&s.screen.facts.entries[i]).contains("to disk"));
        let i = s.open("colors.mode");
        s.click(Spot::Option(i, 2));
        assert_eq!(s.set["colors.mode"], json!("light"));
        assert!(s.screen.told().iter().any(|t| t.0 == Spot::Option(i, 2) && t.3 == Some(true)) && s.screen.told().iter().any(|t| t.1 == "Reset Scheme: Appearance to default: System"));
    }

    #[test]
    fn a_command_is_given_a_key_that_is_pressed_and_says_what_that_did() {
        let mut s = Stage::new();
        let key = |shown: &str, written: &str| Bound { shown: shown.into(), written: written.into(), own: false };
        let row = |title: &str, id: &str, keys| Row { title: title.into(), category: "Tabs".into(), id: id.into(), run: json!(id), keys };
        s.screen.facts.keys = vec![row("Open new tab", "tab.new", vec![key("Ctrl+Shift+T", "ctrl+shift+t")]), row("Close pane", "pane.close", vec![key("Ctrl+Shift+W", "ctrl+shift+w")])];
        let press = |s: &mut Stage, keys: &str| s.screen.press(Chord::parse(keys).unwrap());
        s.screen.insert("close pane");
        assert!(s.screen.spots().contains(&Spot::Give(1)) && !s.screen.spots().contains(&Spot::Give(0)));
        s.screen.click(Spot::Give(1));
        assert_eq!(press(&mut s, "escape"), Act::Shown);
        s.screen.click(Spot::Give(1));
        assert_eq!(press(&mut s, "ctrl+shift+w"), Act::Shown, "it has that key already");
        s.screen.click(Spot::Give(1));
        assert_eq!(press(&mut s, "ctrl+shift+t"), Act::Set("input.keys".into(), Some(json!({ "ctrl+shift+t": "pane.close" }))));
        assert!(s.screen.state()["note"].as_str().unwrap().contains("Open new tab"));
        assert_eq!(s.screen.click(Spot::Take(1, 0)), Act::Set("input.keys".into(), Some(json!({ "ctrl+shift+w": false }))));
        assert!(s.screen.note.is_none() && s.screen.told().iter().all(|t| !t.1.is_empty()));
    }

    /// On the page of keys, with a few commands.
    fn listing() -> Stage {
        let mut s = Stage::new();
        s.open("input.keys");
        let key = |written: &str| Bound { shown: Chord::parse(written.split(' ').next().unwrap()).unwrap().to_string(), written: written.into(), own: false };
        let row = |title: &str, id: &str, keys: &[&str]| Row { title: title.into(), category: "Tabs".into(), id: id.into(), run: json!(id), keys: keys.iter().map(|k| key(k)).collect() };
        s.screen.facts.keys = vec![
            row("New tab", "tab.new", &["ctrl+shift+t"]),
            row("Close the pane", "pane.close", &["ctrl+shift+w", "f4"]),
            row("Go to the next tab in this window", "tab.go", &["ctrl+tab", "ctrl+page_down", "ctrl+alt+shift+page_down", "ctrl+alt+shift+f12"]),
        ];
        s
    }

    #[test]
    fn the_list_of_keys_has_its_page_to_itself_and_its_own_search() {
        let mut s = listing();
        let keys = s.entry("input.keys");
        assert_eq!((s.screen.focus(), s.screen.shown()), (Spot::Find, vec![keys]));
        s.screen.insert("close");
        assert_eq!((s.screen.keyed(), s.screen.search.text()), (vec![1], ""));
        s.keys("enter");
        assert_eq!(s.screen.focus(), Spot::Give(1));
        s.keys("escape");
        assert_eq!((s.screen.keyed().len(), s.screen.focus()), (3, Spot::Find));
        // The others are one click away, and the list is not below them.
        s.click(Spot::Half(true));
        assert!(s.screen.shown().len() > 2 && s.screen.keyed().is_empty() && s.screen.spots().contains(&Spot::Add(keys)));
        s.click(Spot::Half(false));
        // The big search finds all, whatever is on show here.
        s.click(Spot::Search);
        s.screen.insert("number pad");
        assert!(s.screen.shown().contains(&s.entry("input.keypad")));
    }

    #[test]
    fn a_key_is_pressed_to_see_what_it_does() {
        let mut s = listing();
        s.click(Spot::Press);
        assert!(s.screen.seeks());
        // Not even what the screen itself does with it.
        for (key, found) in [("ctrl+s", 0), ("tab", 0), ("f4", 1), ("ctrl+page_down", 1)] {
            s.click(Spot::Press);
            if !s.screen.seeks() {
                s.click(Spot::Press);
            }
            assert_eq!(s.screen.press(Chord::parse(key).unwrap()), Act::Shown);
            assert_eq!((s.screen.seeks(), s.screen.keyed().len()), (false, found), "{key}");
        }
        // One action takes back both the words and the key.
        s.screen.insert("nothing like it");
        assert!(s.screen.keyed().is_empty() && s.screen.spots().contains(&Spot::Clear));
        s.click(Spot::Clear);
        assert!(s.screen.keyed().len() == 3 && !s.screen.finder.is_used());
        // Shift by itself is the beginning of a key.
        s.click(Spot::Press);
        s.screen.press(Chord::new(Mods::SHIFT, Key::Named(Named::LeftShift)));
        assert!(s.screen.seeks());
        s.screen.insert("x");
        s.keys("escape");
        assert!(!s.screen.seeks() && !s.screen.finder.is_used());
        s.click(Spot::Press);
        s.click(Spot::Press);
        assert!(!s.screen.seeks());
        s.click(Spot::Press);
        assert!(s.screen.stop() && !s.screen.stop());
        // A shortcut that is recorded waits for a key as well, and ends the same way.
        s.click(Spot::Give(0));
        assert!(s.screen.waits() && !s.screen.seeks());
        assert!(s.screen.stop() && !s.screen.waits());
        // Of several ways to say it the one that something runs by.
        s.click(Spot::Press);
        s.screen.seek(&["ctrl+shift+τ", "ctrl+shift+t"].map(|k| Chord::parse(k).unwrap()));
        assert_eq!(s.screen.keyed(), [0]);
        s.set.insert("dropdown.key".into(), json!("f12"));
        let keys = std::mem::take(&mut s.screen.facts.keys);
        s.update();
        s.screen.facts.keys = keys;
        s.click(Spot::Press);
        s.keys("f12");
        let title = &s.screen.facts.entries[s.entry("dropdown.key")].setting.title;
        assert!(s.screen.finding().unwrap().ends_with(title.as_str()));
        let toggle = Row { title: "Show it".into(), category: "Windows".into(), id: "dropdown.toggle".into(), run: json!("dropdown.toggle"), keys: Vec::new() };
        s.screen.facts.keys.push(toggle);
        assert!(s.screen.finding().unwrap().ends_with(": Show it"), "it says what the key does");
        s.screen.facts.keys.pop();
        // Nor can a command have it, and the page goes on waiting for one that it can.
        s.click(Spot::Clear);
        s.click(Spot::Give(0));
        s.keys("f12");
        assert!(s.screen.waits());
    }

    #[test]
    fn no_key_is_cut_in_any_window() {
        let s = listing();
        let mut text = Text::new(TextOptions::default(), 2048);
        for width in [860, 480, 400] {
            let painted = s.areas(width);
            for (n, row) in s.screen.facts.keys.iter().enumerate() {
                for (k, key) in row.keys.iter().enumerate() {
                    let needs = Ruler { text: &mut text, scale: 1.0 }.fixed(&key.shown, 11.0) + 25.0;
                    let area = painted.areas.iter().find(|a| a.0 == Area::Setting(Spot::Take(n, k))).unwrap().1;
                    assert!(area.width as f64 >= needs - 1.0 && area.x + area.width as i32 <= width, "{} at {width}", key.shown);
                }
            }
        }
    }

    #[test]
    fn the_places_of_the_page_of_keys_have_names_and_are_painted() {
        for more in [false, true] {
            let mut s = listing();
            s.click(Spot::Half(more));
            s.screen.finder.field.insert("tab");
            for width in [860, 400] {
                let painted = s.areas(width);
                for (spot, name, ..) in s.screen.told().into_iter().filter(|t| !matches!(t.0, Spot::Page(_))) {
                    assert!(!name.is_empty() && painted.areas.iter().any(|a| a.0 == Area::Setting(spot) && a.1.width > 8 && a.1.height > 8), "{spot:?} at {width}");
                }
            }
        }
    }

    #[test]
    fn a_number_follows_the_pointer_along_its_line() {
        let mut s = Stage::new();
        let i = s.open("window.opacity");
        for (part, is) in [(0.5, 50), (-1.0, 0), (0.846, 85)] {
            let act = s.screen.slide(i, part);
            s.done(act);
            assert_eq!(s.set["window.opacity"], json!(is));
        }
        assert_eq!(s.screen.slide(i, 0.85), Act::Shown);
        assert!(s.areas(860).areas.iter().any(|a| a.0 == Area::Setting(Spot::Slide(i))));
    }

    #[test]
    fn what_was_changed_is_together_on_one_page() {
        let mut s = Stage::new();
        assert!(!s.screen.pages.iter().any(|p| p.changed));
        s.set.insert("text.size".into(), json!(20));
        s.set.insert("tabs.side".into(), json!("left"));
        s.update();
        s.click(Spot::Page(s.screen.pages.len() - 1));
        assert_eq!(s.screen.shown(), [s.entry("text.size"), s.entry("tabs.side")]);
        // It stays under the pointer, but is no longer counted, and goes with the page.
        s.click(Spot::Reset(s.entry("text.size")));
        assert_eq!(s.screen.shown(), [s.entry("text.size"), s.entry("tabs.side")]);
        s.click(Spot::Page(0));
        let last = s.screen.pages.len() - 1;
        s.click(Spot::Page(last));
        assert_eq!(s.screen.shown(), [s.entry("tabs.side")]);
        // The file may say what counts anyway.
        s.set.insert("tabs.side".into(), registry().setting("tabs.side").unwrap().default.clone());
        s.set.insert("text.size".into(), json!(registry().setting("text.size").unwrap().default.as_f64()));
        s.update();
        assert_eq!(s.screen.shown(), [s.entry("tabs.side")]);
        s.click(Spot::Page(0));
        assert!(!s.screen.pages.iter().any(|p| p.changed), "what is as it comes is told as changed");
    }

    #[test]
    fn no_row_moves_when_a_setting_is_changed() {
        let mut s = Stage::new();
        let rows = |s: &Stage, width: i32| -> BTreeMap<String, i32> {
            let all = s.areas(width).areas;
            all.into_iter().filter_map(|(a, r)| match a {
                Area::Setting(Spot::Reset(_) | Spot::Command(_) | Spot::Page(_)) => None,
                Area::Setting(spot) => Some((name(spot), r.y)),
                _ => None,
            }).collect()
        };
        for page in 0..s.screen.pages.len() {
            s.click(Spot::Page(page));
            if s.screen.part() == Part::List {
                s.click(Spot::Half(true));
            }
            let before = [860, 400].map(|width| rows(&s, width));
            for i in s.screen.shown() {
                let setting = s.screen.facts.entries[i].setting.clone();
                // A list grows by what is added to it.
                if s.screen.is_listed(i) || is_filed(&setting) {
                    continue;
                }
                let values = match &setting.kind {
                    Kind::Choice { options } => options.iter().map(|o| json!(o)).collect(),
                    Kind::Bool => vec![json!(true), json!(false)],
                    Kind::Integer { min, max } => vec![json!(min), json!(max)],
                    Kind::Number { min, max } => vec![json!(min), json!(max)],
                    _ => vec![json!("other")],
                };
                for value in values {
                    s.set.insert(setting.id.clone(), value.clone());
                    s.update();
                    assert_eq!([860, 400].map(|width| rows(&s, width)), before, "{} as {value}", setting.id);
                }
                s.set.clear();
                s.update();
            }
        }
    }
}
