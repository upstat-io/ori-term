//! What the settings screen looks like.

use super::keys::Row;
use super::pages::{OPEN, beside, headings, help, is_filed, meaning, name_of, named, shown};
use super::values::{items, written};
use super::{Awaited, CANCEL, FILE, Part, REVERT, SAVE, Screen, Spot, label, preview, tool};
use crate::chrome::Area;
use crate::theme::Chrome;
use ori_core::Kind;
use ori_render::quad::Rgba;
use ori_render::ori_font::Font;
use ori_ui::{Border, Field, Icon, Length, Line, Ruler, View, wrapped};
use serde_json::json;

pub const SIZE: (f64, f64) = (960.0, 720.0);
const SIDEBAR: f64 = 200.0;
const EDGE: f64 = 2.0;
const PADDING: f64 = 24.0;
const CONTROL: f64 = 272.0;
/// With less room than this a control stands below its words.
pub const NARROW: f64 = 500.0;
pub const HIGH: f64 = 28.0;
/// The room for a switch and its word.
const SWITCH: f64 = 72.0;
/// Above and below each row, with help and without.
const LOOSE: f64 = 9.0;
const CLOSE: f64 = 6.0;
pub const SMALL: f64 = 11.0;
const PLAIN: f64 = 13.0;

pub fn border(width: f64, color: Rgba) -> Option<Border> {
    Some(Border { width, color })
}

/// What the views are made with.
pub struct Pen<'a> {
    pub c: &'a Chrome,
    pub hover: Option<Spot>,
    preedit: &'a str,
}

/// The settings that hold for every profile.
pub const GLOBAL: &str = "Global";

impl Screen {
    /// Whose settings these are, as the button for it says and as it is read out.
    pub fn whose(&self) -> String {
        self.profile.as_deref().map_or(GLOBAL.into(), |p| format!("Profile: {p}"))
    }

    /// The whole of it.
    pub fn view(&self, c: &Chrome, hover: Option<Area>, preedit: &str, width: f64, ruler: &mut Ruler) -> View<Area> {
        let hover = if let Some(Area::Setting(spot)) = hover { Some(spot) } else { None };
        // What is typed goes to the list, if one is open.
        let pen = Pen { c, hover, preedit: if self.pick.is_some() { "" } else { preedit } };
        let side = SIDEBAR.min(width * 0.3);
        let room = width - side - 2.0 * PADDING - 2.0 * EDGE;
        let page = self.pages.get(self.page);
        let title = match page {
            _ if self.typed() => "Search results".into(),
            Some(page) => page.name.clone(),
            None => String::new(),
        };
        let shown = self.whose();
        let title = View::text(title.to_uppercase(), 18.0, c.text_bright).bold().length(Length::Share(1.0));
        let title = View::row(vec![title, self.opener(&pen, Spot::Profile, &shown).length(Length::Fixed(190.0_f64.min(room * 0.45))), self.sign(&pen, Spot::Close, Icon::Cross)]).gap(12.0).length(Length::Fixed(32.0));
        let head = View::column(vec![title]).padding([14.0, PADDING, 12.0, PADDING]);
        let part = self.part();
        let mut rows = Vec::new();
        let mut group = String::new();
        let changed = page.is_some_and(|p| p.changed);
        // What a row without help leaves out above and below, which a heading beside it has.
        let spare = |i: usize| if self.is_bare(i) { LOOSE - CLOSE } else { 0.0 };
        let mut before = 0.0;
        for i in self.shown() {
            let setting = &self.facts.entries[i].setting;
            let (on, own) = headings(setting);
            let own = if self.typed() || changed { format!("{on} / {own}") } else { own.into() };
            if own != group && part != Part::List {
                group = own;
                let line = View::column(vec![View::empty().length(Length::Share(1.0)), View::empty().fill(c.border).length(Length::Fixed(EDGE)), View::empty().length(Length::Share(1.0))]);
                let words = View::text(format!("// {}", group.trim_end_matches([' ', '/']).to_uppercase()), SMALL, c.text_muted);
                let (above, below) = (if rows.is_empty() { 0.0 } else { 14.0 + before }, spare(i));
                rows.push(View::row(vec![words, line.length(Length::Share(1.0))]).gap(10.0).padding([above, 0.0, below, 0.0]).length(Length::Fixed(above + 24.0 + below)));
            }
            before = spare(i);
            rows.push(self.row(&pen, i, room, ruler));
        }
        if rows.is_empty() {
            rows.push(View::text("No matching settings", PLAIN, c.text_muted).length(Length::Fixed(40.0)));
        }
        let body = View::column(rows).padding([0.0, PADDING, PADDING, PADDING]);
        let reveal = self.reveal.then_some(Area::Setting(self.at));
        let mut main = vec![head];
        if let Some(sample) = self.facts.sample.as_ref().filter(|_| !self.typed() && page.is_some_and(|p| preview::is_for(&p.id))) {
            main.push(View::column(vec![sample.view(c, room, ruler)]).padding([0.0, PADDING, 14.0, PADDING]));
        }
        if part != Part::All {
            main.push(View::column(vec![self.finder(&pen, room, ruler)]).padding([0.0, PADDING, 12.0, PADDING]));
        }
        main.push(View::scroll(body, self.offset, reveal).barred(c.border_strong).length(Length::Share(1.0)));
        if let Some(problem) = &self.facts.problem {
            // The reason stands at its end, often after a long path.
            let lines = wrapped(problem, room, |t| ruler.wide(t, SMALL)).into_iter().take(4).map(|l| View::text(l, SMALL, c.danger).length(Length::Fixed(17.0))).collect::<Vec<_>>();
            let high = lines.len() as f64 * 17.0 + 9.0;
            main.push(View::column(lines).padding([4.0, PADDING, 4.0, PADDING]).borders([border(1.0, c.border), None, None, None]).length(Length::Fixed(high)));
        }
        main.push(self.footer(&pen, room));
        let main = View::column(main).length(Length::Share(1.0));
        let whole = View::row(vec![self.sidebar(&pen).length(Length::Fixed(side)), main]);
        View { id: Some(Area::Panel), ..whole }.fill(c.surface).borders([border(EDGE, c.border_strong); 4])
    }

    /// Takes the places where the list of pages and the settings ended up.
    pub fn painted(&mut self, offsets: &[f64]) {
        if let [down, offset] = *offsets {
            (self.down, self.offset) = (down, offset);
            self.brought = Some(self.pointed());
        }
    }

    pub(super) fn line(&self, pen: &Pen, field: &Field, hint: &str) -> View<Area> {
        let c = pen.c;
        View::line(Line { field: field.clone(), preedit: pen.preedit.into(), hint: hint.into(), font: Font::Interface, size: 12.0, color: c.text_bright, muted: c.text_muted, selection: c.border_strong, cursor: c.accent })
    }

    pub(super) fn edge(&self, pen: &Pen, spot: Spot) -> [Option<Border>; 4] {
        let c = pen.c;
        let color = if self.at == spot { c.accent } else if pen.hover == Some(spot) { c.text_muted } else { c.border };
        [border(EDGE, color); 4]
    }

    pub(super) fn button(&self, pen: &Pen, spot: Spot, text: &str, width: f64) -> View<Area> {
        let c = pen.c;
        let label = View::text(text, 12.0, if pen.hover == Some(spot) { c.text_bright } else { c.text }).centered().length(Length::Share(1.0));
        let inner = View::row(vec![label]).padding([0.0, 8.0, 0.0, 8.0]).fill(c.base).borders(self.edge(pen, spot)).id(Area::Setting(spot)).length(Length::Fixed(HIGH));
        middle(inner).length(Length::Fixed(width))
    }

    /// The one thing that is done most here.
    fn main_button(&self, pen: &Pen, spot: Spot, text: &str, width: f64) -> View<Area> {
        let c = pen.c;
        let lit = self.at == spot || pen.hover == Some(spot);
        let label = View::text(text, 12.0, c.base).bold().centered().length(Length::Share(1.0));
        let inner = View::row(vec![label]).fill(if lit { c.text_bright } else { c.accent }).id(Area::Setting(spot)).length(Length::Fixed(HIGH));
        middle(inner).length(Length::Fixed(width))
    }

    /// A button in its place that cannot be used now.
    fn idle_button(&self, pen: &Pen, text: &str, width: f64) -> View<Area> {
        let c = pen.c;
        let label = View::text(text, 12.0, c.border_strong).centered().length(Length::Share(1.0));
        middle(View::row(vec![label]).borders([border(EDGE, c.border); 4]).length(Length::Fixed(HIGH))).length(Length::Fixed(width))
    }

    /// A box that opens a list, with the row of it that counts now.
    fn opener(&self, pen: &Pen, spot: Spot, text: &str) -> View<Area> {
        let c = pen.c;
        let ink = if pen.hover == Some(spot) || self.at == spot { c.text_bright } else { c.text };
        let parts = vec![View::text(text, 12.0, ink).length(Length::Share(1.0)), View::icon(Icon::Arrow, 9.0, c.text_muted)];
        middle(View::row(parts).gap(8.0).padding([0.0, 8.0, 0.0, 8.0]).fill(c.base).borders(self.edge(pen, spot)).id(Area::Setting(spot)).length(Length::Fixed(HIGH)))
    }

    /// All there is to choose from, side by side.
    fn segments(&self, pen: &Pen, i: usize, ruler: &mut Ruler) -> View<Area> {
        let (c, entry) = (pen.c, &self.facts.entries[i]);
        let Kind::Choice { options } = &entry.setting.kind else { return View::empty() };
        let framed = self.at == Spot::Value(i);
        let mut parts = Vec::new();
        for (n, word) in options.iter().enumerate() {
            let (on, spot, title) = (entry.value == json!(word), Spot::Option(i, n), name_of(&entry.setting, word));
            let ink = if on { c.accent } else if pen.hover == Some(spot) { c.text_bright } else { c.text_muted };
            let label = View::text(title, 12.0, ink).centered().length(Length::Share(1.0));
            // A line of the frame's color right beside it would make one thick edge of both.
            let line = border(EDGE, if on && !framed { c.accent } else if on || pen.hover == Some(spot) { c.hover } else { c.base });
            let between = if n > 0 { border(1.0, c.border) } else { None };
            // Longer names get more of the room.
            let part = View::row(vec![label]).fill(if on || pen.hover == Some(spot) { c.hover } else { c.base }).borders([None, None, line, between]).id(Area::Setting(spot));
            parts.push(part.length(Length::Share(ruler.wide(title, 12.0) + 20.0)));
        }
        let color = if framed { c.accent } else { c.border };
        middle(View::row(parts).borders([border(EDGE, color); 4]).id(Area::Setting(Spot::Value(i))).length(Length::Fixed(HIGH)))
    }

    /// A number between two others as a line that is filled so far.
    fn slider(&self, pen: &Pen, i: usize, part: f64) -> View<Area> {
        let (c, spot) = (pen.c, Spot::Slide(i));
        let lit = pen.hover == Some(spot) || self.at == Spot::Value(i);
        let share = |s: f64| Length::Share(s.max(0.0001));
        let line = |color, length| middle(View::empty().fill(color).length(Length::Fixed(4.0))).length(length);
        let knob = middle(View::empty().fill(if lit { c.accent } else { c.text_muted }).length(Length::Fixed(16.0))).length(Length::Fixed(8.0));
        View::row(vec![line(c.accent, share(part)), knob, line(c.border_strong, share(1.0 - part))]).id(Area::Setting(spot)).length(Length::Share(1.0))
    }

    fn sign(&self, pen: &Pen, spot: Spot, icon: Icon) -> View<Area> {
        let c = pen.c;
        let icon = View::icon(icon, 9.0, if pen.hover == Some(spot) { c.text_bright } else { c.text_muted }).length(Length::Share(1.0));
        let inner = View::row(vec![icon]).fill(c.base).borders(self.edge(pen, spot)).id(Area::Setting(spot)).length(Length::Fixed(HIGH));
        middle(inner).length(Length::Fixed(HIGH))
    }

    /// A box with the text of a value, or with the line in which it is being typed.
    fn value(&self, pen: &Pen, spot: Spot, text: &str, none: &str, unit: &str) -> View<Area> {
        let c = pen.c;
        let edit = self.edit.as_ref().filter(|e| e.item.map_or(Spot::Value(e.entry), |n| Spot::Item(e.entry, n)) == spot);
        let what = match edit {
            Some(edit) => self.line(pen, &edit.field, none),
            None if text.is_empty() => View::text(none, 12.0, c.text_muted),
            None => View::text(text, 12.0, c.text),
        };
        let wrong = edit.is_some_and(|e| e.problem.is_some());
        let edge = if wrong { [border(EDGE, c.danger); 4] } else { self.edge(pen, spot) };
        let mut parts = vec![what.length(Length::Share(1.0))];
        if !unit.is_empty() {
            parts.push(View::text(unit, 12.0, c.text_muted));
        }
        let inner = View::row(parts).gap(6.0).padding([0.0, 8.0, 0.0, 8.0]).fill(c.base).borders(edge).id(Area::Setting(spot)).length(Length::Fixed(HIGH));
        middle(inner).length(Length::Share(1.0))
    }

    fn sidebar(&self, pen: &Pen) -> View<Area> {
        let c = pen.c;
        let field = if self.edit.is_none() && self.pick.is_none() && self.at == Spot::Search {
            self.line(pen, &self.search, "Search settings")
        } else if self.search.text().is_empty() {
            View::text("Search settings", 12.0, c.text_muted)
        } else {
            View::text(self.search.text(), 12.0, c.text)
        };
        let search = View::row(vec![field.length(Length::Share(1.0))]).padding([0.0, 8.0, 0.0, 8.0]).fill(c.surface).borders(self.edge(pen, Spot::Search)).id(Area::Setting(Spot::Search));
        let mut rows = vec![View::column(vec![search.length(Length::Fixed(30.0))]).padding([14.0, 10.0, 12.0, 10.0])];
        let search = rows.remove(0);
        let mut under = "";
        for (p, page) in self.pages.iter().enumerate() {
            if page.under != under {
                under = &page.under;
                rows.push(View::text(format!("// {}", under.to_uppercase()), 10.0, c.text_muted).padding([0.0, 16.0, 0.0, 16.0]).length(Length::Fixed(if p == 0 { 20.0 } else { 32.0 })));
            }
            let (spot, active) = (Spot::Page(p), p == self.page && !self.typed());
            let ink = if active { c.accent } else if pen.hover == Some(spot) || self.at == spot { c.text_bright } else { c.text };
            let mut parts = vec![View::text(page.name.clone(), PLAIN, ink).length(Length::Share(1.0))];
            let mut own = self.facts.entries.iter().filter(|e| page.has(e));
            if page.changed {
                parts.push(View::text(own.filter(|e| e.differs).count().to_string(), SMALL, c.text_muted));
            } else if own.any(|e| e.unsaved) {
                parts.push(View::icon(Icon::Dot, 6.0, c.accent));
            }
            let bar = border(3.0, if active { c.accent } else if pen.hover == Some(spot) { c.hover } else { c.base });
            let mut view = View::row(parts).padding([0.0, 16.0, 0.0, 13.0]).borders([None, None, None, bar]).id(Area::Setting(spot)).length(Length::Fixed(25.0));
            if self.at == spot {
                // An even frame in place of the bar, which would run into it. The name stays where it is.
                view = view.padding([0.0, 15.0, 0.0, 15.0]).borders([border(1.0, c.accent); 4]);
            }
            rows.push(if active || pen.hover == Some(spot) { view.fill(c.hover) } else { view });
        }
        let bring = Some(self.pointed()).filter(|p| self.brought != Some(*p)).map(|p| Area::Setting(Spot::Page(p)));
        let list = View::scroll(View::column(rows), self.down, bring).barred(c.border_strong).id(Area::Pages);
        let mut rows = vec![search, list.length(Length::Share(1.0)), View::empty().length(Length::Fixed(8.0))];
        let small = |text: String| View::text(text, 10.0, c.text_muted).padding([0.0, 16.0, 4.0, 16.0]);
        rows.push(small(concat!(env!("ORI_NAME"), " ", env!("CARGO_PKG_VERSION")).into()));
        rows.push(small(self.facts.path.clone()).fixed().padding([0.0, 16.0, 12.0, 16.0]));
        View::column(rows).fill(c.base).borders([None, border(EDGE, c.border), None, None])
    }

    fn footer(&self, pen: &Pen, room: f64) -> View<Area> {
        let c = pen.c;
        let said = match self.facts.unsaved {
            0 => String::new(),
            1 => "1 unsaved change".into(),
            n => format!("{n} unsaved changes"),
        };
        let said = View::text(said, 12.0, c.accent);
        let edge = [border(EDGE, c.border), None, None, None];
        let mut buttons = vec![self.button(pen, Spot::Command(FILE), label(FILE), 130.0)];
        // Always there, so that one sees that a change waits for them.
        buttons.extend(if self.facts.unsaved > 0 {
            [self.button(pen, Spot::Command(CANCEL), label(CANCEL), 90.0), self.main_button(pen, Spot::Command(SAVE), label(SAVE), 90.0)]
        } else {
            [CANCEL, SAVE].map(|id| self.idle_button(pen, label(id), 90.0))
        });
        // It stands apart from the others, so that none comes under a pointer that still clicks.
        let back = self.facts.revert.filter(|_| self.facts.unsaved == 0).is_some();
        let said = if back {
            View::row(vec![self.button(pen, Spot::Command(REVERT), self.label(REVERT), 110.0), View::empty().length(Length::Share(1.0))])
        } else {
            said
        };
        if room >= NARROW {
            buttons.insert(0, said.length(Length::Share(1.0)));
            return View::row(buttons).gap(8.0).padding([0.0, PADDING, 0.0, PADDING]).borders(edge).length(Length::Fixed(48.0));
        }
        // The buttons share what room there is, and the words stand above them.
        let shares = [130.0, 90.0, 90.0].map(Length::Share);
        let buttons = View::row(buttons.into_iter().zip(shares).map(|(b, share)| b.length(share)).collect()).gap(8.0).length(Length::Fixed(HIGH + 8.0));
        let words = if back { HIGH + 4.0 } else if self.facts.unsaved > 0 { 20.0 } else { 0.0 };
        View::column(vec![said.length(Length::Fixed(words)), buttons]).padding([4.0, PADDING, 4.0, PADDING]).borders(edge).length(Length::Fixed(words + HIGH + 18.0))
    }

    /// What a setting is for, with the words between back-ticks brighter.
    fn words(&self, pen: &Pen, text: &str, room: f64, ruler: &mut Ruler) -> Vec<View<Area>> {
        let c = pen.c;
        let mut code = false;
        let lines = wrapped(text, room, |t| ruler.wide(&t.replace('`', ""), SMALL)).into_iter().map(|line| {
            let (mut plain, mut marks) = (String::new(), Vec::new());
            for sign in line.chars() {
                if sign == '`' {
                    code = !code;
                    continue;
                }
                if code {
                    marks.push(plain.chars().count());
                }
                plain.push(sign);
            }
            let view = View::text(plain, SMALL, c.text_muted).length(Length::Fixed(17.0));
            if marks.is_empty() { view } else { view.marked(marks, c.text) }
        });
        lines.collect()
    }

    /// Whether nothing is said of a setting but its name.
    fn is_bare(&self, i: usize) -> bool {
        let entry = &self.facts.entries[i];
        (help(&entry.setting).is_empty() || is_filed(&entry.setting)) && entry.counts() && entry.noted().is_empty() && entry.setting.options.iter().all(|o| o.help.is_empty()) && self.why(entry).is_none()
    }

    fn row(&self, pen: &Pen, i: usize, room: f64, ruler: &mut Ruler) -> View<Area> {
        if self.part() == Part::List {
            return self.commands(pen, room, ruler);
        }
        let (c, entry) = (pen.c, &self.facts.entries[i]);
        let setting = &entry.setting;
        let listed = self.is_listed(i);
        let bare = self.is_bare(i);
        // A switch is so small that it has room beside its words in any window.
        let control = if setting.kind == Kind::Bool { SWITCH } else { CONTROL };
        let below = listed || room < NARROW && control == CONTROL;
        let wide = if below { room } else { room - control - 24.0 };
        let mut name = vec![View::text(setting.title.clone(), PLAIN, c.text_bright)];
        if entry.unsaved {
            name.push(View::icon(Icon::Dot, 6.0, c.accent));
        }
        // It stands beside the name, since a line of its own would push the rows below away.
        if entry.set {
            let (spot, was) = (Spot::Reset(i), format!("Reset ({})", shown(entry, &setting.default)));
            let free = wide - ruler.wide(&setting.title, PLAIN) - 32.0;
            let text = if ruler.wide(&was, SMALL) <= free { was } else { "Reset".into() };
            let long = ruler.wide(&text, SMALL).ceil() + 1.0;
            if long > free {
                name[0] = View::text(setting.title.clone(), PLAIN, c.text_bright).length(Length::Share(1.0));
            } else {
                name.push(View::empty().length(Length::Share(1.0)));
            }
            let lit = self.at == spot || pen.hover == Some(spot);
            let under = border(1.0, if lit { c.text_bright } else { c.surface });
            let text = View::text(text, SMALL, if lit { c.text_bright } else { c.accent });
            let text = View::row(vec![text]).borders([None, None, under, None]).id(Area::Setting(spot)).length(Length::Fixed(19.0));
            name.push(middle(text).length(Length::Fixed(long)));
        } else {
            name.push(View::empty().length(Length::Share(1.0)));
        }
        // By itself it stands at the middle of its control, and else where its words begin.
        let mut words = vec![View::row(name).gap(8.0).length(Length::Fixed(if bare && !below { HIGH } else { 20.0 }))];
        if !entry.counts() {
            words.push(View::text(entry.idle.clone(), SMALL, c.accent).length(Length::Fixed(17.0)));
        }
        let line = || View::empty().length(Length::Fixed(17.0));
        let note: Vec<_> = wrapped(entry.noted(), wide, |t| ruler.wide(t, SMALL)).into_iter().filter(|l| !l.is_empty()).map(|l| View::text(l, SMALL, c.accent).length(Length::Fixed(17.0))).collect();
        let help = help(setting);
        let help = if help.is_empty() || is_filed(setting) { Vec::new() } else { self.words(pen, &help, wide, ruler) };
        // One that comes and goes with other settings takes the room of the help.
        let (noted, high) = (note.len(), help.len());
        words.extend(note);
        if entry.note.is_empty() {
            words.extend(help);
        } else {
            words.extend((noted..high).map(|_| line()));
        }
        // As much room as the longest of them needs, whichever is chosen.
        let most = setting.options.iter().filter(|o| !o.help.is_empty()).map(|o| self.words(pen, &o.help, wide, ruler).len()).max().unwrap_or(0);
        let meaning = meaning(entry).map_or(Vec::new(), |m| self.words(pen, m, wide, ruler));
        let left = most - meaning.len();
        words.extend(meaning);
        words.extend((0..left).map(|_| line()));
        if let Some(why) = self.why(entry) {
            words.extend(self.words(pen, &why, wide, ruler));
        }
        let words = View::column(words);
        let mut out = Vec::new();
        if listed {
            out.push(words);
            let ordered = matches!(setting.kind, Kind::List { .. });
            let mut all = items(&entry.value);
            if self.edit.as_ref().is_some_and(|e| e.entry == i && e.item == Some(all.len())) {
                all.push(String::new());
            }
            // The keys are told by what they run, below; only one that is being written stands here.
            let from = if self.records(i) { items(&entry.value).len() } else { 0 };
            for (n, item) in all.iter().enumerate().skip(from) {
                let mut parts = vec![self.value(pen, Spot::Item(i, n), item, if ordered { "" } else { "Name=value" }, "")];
                if ordered && n > 0 {
                    parts.push(self.sign(pen, Spot::Up(i, n), Icon::Up));
                }
                parts.push(self.sign(pen, Spot::Remove(i, n), Icon::Minus));
                out.push(View::row(parts).gap(6.0).length(Length::Fixed(HIGH + 4.0)));
            }
            let mut buttons = Vec::new();
            if self.records(i) {
                let text = if self.recording == Some(Awaited::Setting(i)) { "Press key..." } else { "Record" };
                buttons.push(self.button(pen, Spot::Record(i), text, 150.0));
            }
            buttons.push(self.button(pen, Spot::Add(i), if self.records(i) { "Type key" } else { "Add" }, if self.records(i) { 100.0 } else { 64.0 }));
            if all.is_empty() && !self.records(i) {
                buttons.push(View::text(shown(entry, &entry.value), 12.0, c.text_muted).padding([0.0, 0.0, 0.0, 6.0]));
            }
            buttons.push(View::empty().length(Length::Share(1.0)));
            out.push(View::row(buttons).gap(6.0).length(Length::Fixed(HIGH + 6.0)));
            if self.records(i) && self.part() == Part::All {
                out.push(self.commands(pen, room, ruler));
            }
        } else {
            let unit = setting.unit.as_str();
            let parts = match &setting.kind {
                Kind::Bool => {
                    let on = entry.value == json!(true);
                    vec![View::empty().length(Length::Share(1.0)), View::text(if on { "On" } else { "Off" }, 12.0, c.text_muted), self.switch(pen, i, on)]
                }
                Kind::Integer { min: 0..=100, max: max @ ..=200 } if unit == "%" => {
                    let Kind::Integer { min, .. } = setting.kind else { return View::empty() };
                    let part = (entry.value.as_i64().unwrap_or(min) - min) as f64 / (max - min).max(1) as f64;
                    vec![self.slider(pen, i, part), self.value(pen, Spot::Value(i), &written(&entry.value), "", unit).length(Length::Fixed(72.0))]
                }
                Kind::Integer { .. } | Kind::Number { .. } => vec![self.sign(pen, Spot::Less(i), Icon::Minus), self.value(pen, Spot::Value(i), &written(&entry.value), "", unit), self.sign(pen, Spot::More(i), Icon::Plus)],
                Kind::Choice { .. } if beside(setting) => vec![self.segments(pen, i, ruler).length(Length::Share(1.0))],
                Kind::Choice { .. } => vec![self.opener(pen, Spot::Value(i), &named(setting, &entry.value)).length(Length::Share(1.0))],
                _ if !entry.offers.is_empty() => vec![self.opener(pen, Spot::Value(i), &named(setting, &entry.value)).length(Length::Share(1.0))],
                // Too much for a line of text, so the names that are in it, and the way to the file.
                _ if is_filed(setting) => {
                    let names = entry.value.as_object().filter(|a| !a.is_empty()).map_or("none".into(), |a| a.keys().cloned().collect::<Vec<_>>().join(", "));
                    let button = self.button(pen, Spot::Value(i), OPEN, ruler.wide(OPEN, 12.0) + 24.0);
                    vec![View::text(names, 12.0, c.text_muted).length(Length::Share(1.0)), button]
                }
                _ => vec![self.value(pen, Spot::Value(i), &written(&entry.value), "none", unit)],
            };
            let parts = View::row(parts).gap(6.0);
            if below {
                out.extend([words, parts.length(Length::Fixed(HIGH + 4.0))]);
            } else {
                // At the height of the name, so that all stand in one column.
                let control = View::column(vec![parts.length(Length::Fixed(HIGH)), View::empty().length(Length::Share(1.0))]).length(Length::Fixed(control));
                out.push(View::row(vec![words.length(Length::Share(1.0)), control]).gap(24.0));
            }
        }
        if let Some(command) = tool(&setting.id) {
            let button = self.button(pen, Spot::Command(command), label(command), 130.0);
            out.push(View::row(vec![View::empty().length(Length::Share(1.0)), button]).length(Length::Fixed(HIGH)));
        }
        // The room is there for both themes, whichever of them counts.
        if self.typed() && matches!(setting.id.as_str(), "colors.scheme" | "colors.light_scheme") {
            let colors = entry.swatches.iter().map(|color| View::empty().fill(*color).length(Length::Share(1.0))).collect();
            out.push(View::row(colors).length(Length::Fixed(14.0)));
        }
        if let Some(problem) = self.edit.as_ref().filter(|e| e.entry == i).and_then(|e| e.problem.clone()) {
            out.push(View::text(problem, SMALL, c.danger).length(Length::Fixed(18.0)));
        }
        let apart = if bare { CLOSE } else { LOOSE };
        View::column(out).gap(4.0).padding([apart, 0.0, apart, 0.0])
    }

    /// Every command with its keys, under the headings of the palette.
    fn commands(&self, pen: &Pen, room: f64, ruler: &mut Ruler) -> View<Area> {
        let c = pen.c;
        let mut out = Vec::new();
        let mut category = "";
        for n in self.keyed() {
            let row = &self.facts.keys[n];
            if row.category != category {
                category = &row.category;
                out.push(View::text(category, SMALL, c.text_muted).length(Length::Fixed(if out.is_empty() { 26.0 } else { 36.0 })));
            }
            out.push(self.command(pen, n, row, room, ruler));
            if let Some((_, note)) = self.note.as_ref().filter(|(at, _)| *at == n) {
                out.push(View::text(note, SMALL, c.accent).padding([0.0, 0.0, 0.0, 10.0]).length(Length::Fixed(20.0)));
            }
        }
        View::column(out)
    }

    fn command(&self, pen: &Pen, n: usize, row: &Row, room: f64, ruler: &mut Ruler) -> View<Area> {
        let c = pen.c;
        let give = Spot::Give(n);
        let waits = self.recording == Some(Awaited::Command(n));
        let lit = waits || self.at == give || pen.hover == Some(give) || matches!((self.at, pen.hover), (Spot::Take(at, _), _) | (_, Some(Spot::Take(at, _))) if at == n);
        let title = View::text(row.title.clone(), 12.0, if lit { c.text_bright } else { c.text }).length(Length::Share(1.0));
        let mut keys = Vec::new();
        for (k, key) in row.keys.iter().enumerate() {
            let spot = Spot::Take(n, k);
            let near = self.at == spot || pen.hover == Some(spot);
            let ink = if near { c.danger } else if key.own { c.accent } else { c.text };
            // What a click does shows as soon as the pointer is there.
            let mut inner = vec![View::text(key.shown.clone(), SMALL, ink).fixed()];
            inner.push(View::icon(Icon::Cross, 7.0, if near { c.danger } else { c.text_muted }));
            let edge = border(1.0, if near { c.danger } else { c.border_strong });
            let wide = (ruler.fixed(&key.shown, SMALL) + 27.0).ceil();
            keys.push((wide, middle(View::row(inner).gap(6.0).padding([0.0, 6.0, 0.0, 6.0]).fill(c.base).borders([edge; 4]).id(Area::Setting(spot)).length(Length::Fixed(22.0)))));
        }
        let width = if waits { 140.0_f64.min(room * 0.5) } else { 26.0 };
        let ink = if waits { c.accent } else if lit { c.text_bright } else { c.text_muted };
        let edge = border(1.0, if waits || self.at == give { c.accent } else if pen.hover == Some(give) { c.text_muted } else { c.border });
        let label = if waits { View::text("Press key", SMALL, ink).centered() } else { View::icon(Icon::Plus, 9.0, ink) }.length(Length::Share(1.0));
        let plus = middle(View::row(vec![label]).fill(c.base).borders([edge; 4]).id(Area::Setting(give)).length(Length::Fixed(22.0))).length(Length::Fixed(width));
        let (inside, line) = (room - 14.0, [None, None, border(1.0, c.border), None]);
        // Waiting for a key changes no line of the list.
        let taken: f64 = 32.0 + keys.iter().map(|k| k.0 + 6.0).sum::<f64>();
        let view = if ruler.wide(&row.title, 12.0) + taken <= inside {
            let keys = keys.into_iter().map(|(wide, view)| view.length(Length::Fixed(wide)));
            View::row(std::iter::once(title).chain(keys).chain([plus]).collect()).gap(6.0).padding([0.0, 4.0, 0.0, 10.0]).borders(line).length(Length::Fixed(31.0))
        } else {
            // A key that is cut says nothing, so all of them go below, in as many lines as it takes.
            let mut lines: Vec<(f64, Vec<View<Area>>)> = Vec::new();
            for (wide, view) in keys {
                if lines.last().is_none_or(|l| l.0 + wide > inside) {
                    lines.push((0.0, vec![View::empty().length(Length::Share(1.0))]));
                }
                let last = lines.last_mut().expect("there is one now");
                last.0 += wide + 6.0;
                last.1.push(view.length(Length::Fixed(wide)));
            }
            let words = wrapped(&row.title, inside - 32.0, |t| ruler.wide(t, 12.0));
            let high = if words.len() > 1 { 18.0 * words.len() as f64 } else { 26.0 };
            let ink = if lit { c.text_bright } else { c.text };
            let words = View::column(words.into_iter().map(|w| View::text(w, 12.0, ink).length(Length::Share(1.0))).collect());
            let first = View::row(vec![words.length(Length::Share(1.0)), plus]).gap(6.0).length(Length::Fixed(high));
            let whole = high + 26.0 * lines.len() as f64 + 7.0;
            let lines = lines.into_iter().map(|l| View::row(l.1).gap(6.0).length(Length::Fixed(26.0)));
            View::column(std::iter::once(first).chain(lines).collect()).padding([2.0, 4.0, 4.0, 10.0]).borders(line).length(Length::Fixed(whole))
        };
        if lit { view.fill(c.hover) } else { view }
    }

    fn switch(&self, pen: &Pen, i: usize, on: bool) -> View<Area> {
        let (c, spot) = (pen.c, Spot::Value(i));
        let thumb = View::empty().fill(if on { c.accent } else { c.text_muted }).length(Length::Fixed(12.0));
        let rest = View::empty().length(Length::Share(1.0));
        let parts = if on { vec![rest, thumb] } else { vec![thumb, rest] };
        let inner = View::row(parts).padding([3.0; 4]).fill(if on { c.hover } else { c.base }).borders(self.edge(pen, spot)).id(Area::Setting(spot)).length(Length::Fixed(22.0));
        middle(inner).length(Length::Fixed(40.0))
    }
}

/// A view of its own height in the middle of a taller row.
pub fn middle(view: View<Area>) -> View<Area> {
    View::column(vec![View::empty().length(Length::Share(1.0)), view, View::empty().length(Length::Share(1.0))])
}
