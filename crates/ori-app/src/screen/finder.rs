//! Looking through the commands on the page of keys: by words, by the names of keys, and by
//! pressing one. The other settings of that page are beside the list, not below it.

use super::keys::{Row, plain};
use super::look::{HIGH, NARROW, Pen, SMALL, border, middle};
use super::{Awaited, Part, Screen, Spot, pages};
use crate::chrome::Area;
use crate::keys::Chord;
use ori_ui::{Field, Icon, Length, Ruler, View};
use ori_vt::input::{Key, Mods, Named};

#[derive(Debug, Default)]
pub struct Finder {
    pub field: Field,
    /// Pressed to see what it does.
    pub key: Option<Chord>,
    /// The other settings are on show, and not the list.
    pub more: bool,
}

impl Finder {
    pub fn is_used(&self) -> bool {
        self.key.is_some() || !self.field.text().trim().is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self { more: self.more, ..Self::default() };
    }

    pub fn has(&self, row: &Row) -> bool {
        let words: Vec<String> = self.field.text().split_whitespace().map(str::to_lowercase).collect();
        self.key.is_none_or(|key| row.runs_by(key)) && row.has(&words)
    }
}

impl Screen {
    /// Whether the next key is only looked for.
    pub fn seeks(&self) -> bool {
        self.recording == Some(Awaited::Finding)
    }

    /// Looks for what a key does, which may be one of several, as another alphabet has it and
    /// as the keyboard does. Escape ends it.
    pub fn seek(&mut self, chords: &[Chord]) {
        let is = |c: &Chord, name| c.key() == Some(Key::Named(name));
        let Some(first) = chords.first().filter(|c| !matches!(c.key(), Some(Key::Named(n)) if n.is_modifier())) else { return };
        self.recording = None;
        if is(first, Named::Escape) && first.mods() == Mods::default() {
            return;
        }
        let known = chords.iter().find(|c| self.facts.keys.iter().any(|r| r.runs_by(**c)) || self.taken(**c).is_some());
        self.finder.key = Some(*known.unwrap_or(first));
        self.offset = 0.0;
    }

    /// Whether the next key is meant for this page, to be looked for or to be given to a command.
    pub fn waits(&self) -> bool {
        self.recording.is_some()
    }

    /// Nobody waits for a key any more. Whether somebody did.
    pub fn stop(&mut self) -> bool {
        self.recording.take().is_some()
    }

    /// What this key does if the desktop hands it to us, where it is a setting and no shortcut.
    pub(super) fn taken(&self, key: Chord) -> Option<String> {
        let entry = self.facts.entries.iter().find(|e| e.setting.id == "dropdown.key")?;
        entry.value.as_str().filter(|v| plain(v) == key.written())?;
        let does = self.facts.keys.iter().find(|r| r.id == "dropdown.toggle").map(|r| r.title.clone());
        Some(does.unwrap_or_else(|| pages::alone(&entry.setting)))
    }

    /// What is said between the search and the list, if anything has to be.
    pub fn finding(&self) -> Option<String> {
        if self.part() != Part::List {
            return None;
        }
        if self.seeks() {
            return Some(WAITS.into());
        }
        let none = self.keyed().is_empty();
        match self.finder.key {
            Some(key) if none => Some(match self.taken(key) {
                Some(title) => format!("{key}: {title}"),
                None if self.finder.field.text().trim().is_empty() => format!("No action uses {key}"),
                None => format!("No matching action uses {key}"),
            }),
            Some(key) => Some(key.to_string()),
            None => none.then(|| "No matching actions".into()),
        }
    }

    /// The search, the button for a key and the two halves of the page. It stays while the
    /// list is scrolled.
    pub(super) fn finder(&self, pen: &Pen, room: f64, ruler: &mut Ruler) -> View<Area> {
        let c = pen.c;
        let list = self.part() == Part::List;
        let mut parts = Vec::new();
        if list {
            let (hint, text) = (HINT, self.finder.field.text());
            let types = self.at == Spot::Find && self.edit.is_none() && self.pick.is_none() && !self.seeks();
            let what = match text {
                _ if types => self.line(pen, &self.finder.field, hint),
                "" => View::text(hint, 12.0, c.text_muted),
                text => View::text(text, 12.0, c.text),
            };
            let search = View::row(vec![what.length(Length::Share(1.0))]).padding([0.0, 8.0, 0.0, 8.0]).fill(c.base).borders(self.edge(pen, Spot::Find)).id(Area::Setting(Spot::Find));
            parts.push(middle(search.length(Length::Fixed(HIGH))).length(Length::Share(1.0)));
            let lit = self.seeks() || self.finder.key.is_some();
            let ink = if lit { c.accent } else if pen.hover == Some(Spot::Press) { c.text_bright } else { c.text };
            let name = PRESS;
            let (label, width) = if room < NARROW { (View::icon(Icon::Keyboard, 11.0, ink), HIGH) } else { (View::text(name, 12.0, ink).centered(), ruler.wide(name, 12.0) + 24.0) };
            let edge = if self.seeks() { [border(2.0, c.accent); 4] } else { self.edge(pen, Spot::Press) };
            let press = View::row(vec![label.length(Length::Share(1.0))]).fill(c.base).borders(edge).id(Area::Setting(Spot::Press));
            parts.push(middle(press.length(Length::Fixed(HIGH))).length(Length::Fixed(width)));
        }
        let framed = matches!(self.at, Spot::Half(_));
        let mut halves = Vec::new();
        let mut width = 4.0;
        for more in [false, true] {
            let (on, spot, name) = (more == self.finder.more, Spot::Half(more), half(more));
            let (near, focus) = (pen.hover == Some(spot), self.at == spot);
            let ink = if on { c.accent } else if near || focus { c.text_bright } else { c.text_muted };
            // A line of the frame's color right beside it would make one thick edge of both.
            let ground = if on || near || focus { c.hover } else { c.base };
            let line = border(2.0, if on && !framed { c.accent } else { ground });
            let between = if more { border(1.0, c.border) } else { None };
            let wide = ruler.wide(name, 12.0) + 20.0;
            width += wide;
            let label = View::text(name, 12.0, ink).centered().length(Length::Share(1.0));
            halves.push(View::row(vec![label]).fill(ground).borders([None, None, line, between]).id(Area::Setting(spot)).length(Length::Share(wide)));
        }
        let edge = if framed { c.accent } else { c.border };
        let halves = middle(View::row(halves).borders([border(2.0, edge); 4]).length(Length::Fixed(HIGH)));
        // They stay where they are whichever is on show. A narrow window has no room beside them.
        let mut lines = if room < NARROW {
            vec![View::row(vec![halves.length(Length::Share(1.0))])]
        } else {
            if !list {
                parts.push(View::empty().length(Length::Share(1.0)));
            }
            parts.push(halves.length(Length::Fixed(width)));
            Vec::new()
        };
        if !parts.is_empty() {
            lines.push(View::row(parts).gap(6.0));
        }
        let mut lines: Vec<_> = lines.into_iter().map(|l| l.length(Length::Fixed(HIGH))).collect();
        if let Some(said) = self.finding() {
            let mut parts = vec![View::text(said, SMALL, if self.seeks() { c.accent } else { c.text }).length(Length::Share(1.0))];
            if self.finder.is_used() && !self.seeks() {
                parts.push(self.button(pen, Spot::Clear, CLEAR, ruler.wide(CLEAR, 12.0) + 24.0));
            }
            lines.push(View::row(parts).gap(8.0).length(Length::Fixed(HIGH)));
        }
        View::column(lines).gap(6.0)
    }
}

pub const HINT: &str = "Action or shortcut";
pub const PRESS: &str = "Filter by key";
pub const WAITS: &str = "Press a key (Esc to cancel)";
pub const CLEAR: &str = "Clear filters";

pub fn half(more: bool) -> &'static str {
    if more { "Keyboard" } else { "Shortcuts" }
}
