//! Something to choose from, found by typing a few letters: the palette, and
//! whatever else needs one. It only holds state; what a choice does is up to
//! whoever opened it.

pub mod line;

use crate::chrome::Area;
use crate::keys::Chord;
use crate::theme::Chrome;
use crate::views::Preview;
use ori_core::Values;
use ori_mux::ContentId;
pub use line::typed;
use ori_render::ori_font::Font;
use ori_ui::{Border, Field, Length, Line, List, Ruler, View, find, wrapped};
use ori_vt::input::{Key, Mods, Named};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    Command(String, Values),
    /// The same for an answer: it is neither asked about again nor remembered.
    Sure(String, Values),
    /// Text for these panes, whatever is in it.
    Paste(Vec<ContentId>, String),
    /// Goes back to whoever asked.
    Value(Value),
    /// The same with what was typed.
    Typed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub title: String,
    /// Beside the title, and searched too.
    pub detail: String,
    /// The keys that do the same.
    pub keys: String,
    /// Searched but not shown.
    pub also: String,
    pub choice: Choice,
}

#[derive(Debug)]
pub struct Picker {
    pub hint: String,
    pub field: Field,
    items: Vec<Item>,
    /// Those that fit what was typed, the best first, with the letters that did.
    found: Vec<(usize, Vec<usize>)>,
    list: List,
    /// The argument of the only item that what is typed goes to, for a question that has
    /// no answers to choose from.
    answers: Option<&'static str>,
    /// Something is asked, and nothing is typed.
    asks: bool,
    /// What is typed is for nobody to see.
    hides: bool,
    /// What whoever opened it calls it, to hear of it while it is open.
    pub id: Option<String>,
    actions: Vec<Action>,
    /// The one whose key was pressed.
    pub took: Option<usize>,
    /// False if whoever opened it finds what fits.
    filters: bool,
    /// Has room for a preview beside the rows, and that once it is there.
    beside: Option<Option<Preview>>,
    /// The place in the window that it is a menu of. It has nothing but its rows.
    pub place: Option<(f64, f64)>,
    /// Lines between the question and its answers, which nobody can choose.
    above: Vec<String>,
    /// The details stand below their titles in as many lines as they need, for what has to be
    /// read to its end before one chooses.
    pub whole: bool,
    tall: Tall,
}

/// Where rows of different height are, in pixels of the screen.
#[derive(Debug, Default)]
struct Tall {
    /// The detail of each row in lines, and where the row ends.
    rows: Vec<(Vec<String>, i32)>,
    /// How far down the list is, how much of it is seen, and one line of it.
    offset: i32,
    seen: i32,
    line: i32,
}

impl Tall {
    fn scroll(&mut self, lines: isize) {
        let end = self.rows.last().map_or(0, |r| r.1) - self.seen;
        self.offset = (self.offset + lines as i32 * self.line).clamp(0, end.max(0));
    }

    fn row(&self, row: usize) -> (i32, i32) {
        let end = |row: usize| self.rows.get(row).map_or(0, |r| r.1);
        (row.checked_sub(1).map_or(0, end), end(row))
    }

    /// About as many rows as are seen at once.
    fn page(&self) -> isize {
        let all = self.rows.last().map_or(1, |r| r.1);
        (self.rows.len() as i32 * self.seen / all).max(2) as isize
    }

    /// Goes on by a line, or by all that is seen for a longer step, within a row that is higher
    /// than the list. False once its end is seen.
    fn within(&mut self, row: usize, by: isize) -> bool {
        let ((top, bottom), before) = (self.row(row), self.offset);
        if bottom - top > self.seen {
            let far = if by.abs() == 1 { self.line } else { (self.seen - self.line).max(self.line) };
            self.offset = (before + by.signum() as i32 * far).clamp(top, bottom - self.seen);
        }
        self.offset != before
    }

    /// Brings a row into view, a higher one with the end that one comes from.
    fn reveal(&mut self, row: usize, by: isize) {
        let (top, bottom) = self.row(row);
        let (one, other) = (top.min(bottom - self.seen), top.max(bottom - self.seen));
        self.offset = if bottom - top <= self.seen { self.offset.clamp(one, other) } else if by > 0 { top } else { bottom - self.seen };
    }
}

/// Something else than Enter that a key does with the selected row.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub chord: Chord,
    pub name: String,
    pub title: String,
}

/// What a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Did {
    Something,
    Chose,
    Close,
    /// It means nothing here.
    Nothing,
}

const FIELD: f64 = 40.0;
const ROW: f64 = 26.0;
/// A line of a detail below its title, and the room after the last.
const LINE: f64 = 16.0;
const AFTER: f64 = 6.0;
const SIDE: f64 = 14.0;
const EDGE: f64 = 2.0;
const WIDTH: f64 = 600.0;
/// With a preview, and how much of it that takes.
const WIDE: f64 = 920.0;
const PREVIEW: f64 = 500.0;
/// A menu has short words and a key beside them.
const MENU: f64 = 380.0;
const FOOT: f64 = 24.0;
/// More rows are no easier to look through than a longer word is to type.
const MOST_ROWS: usize = 12;

/// How much of a row its detail may take, as the title comes first. A long title leaves it some.
fn aside(row: f64, others: f64, detail: f64) -> f64 {
    detail.min((row - others).max(row / 3.0))
}

impl Picker {
    /// Items keep their order until something is typed.
    pub fn new(hint: impl Into<String>, items: Vec<Item>) -> Self {
        let mut picker = Self { hint: hint.into(), field: Field::default(), items, found: Vec::new(), list: List::new(0, MOST_ROWS), answers: None, asks: false, hides: false, id: None, actions: Vec::new(), took: None, filters: true, beside: None, place: None, above: Vec::new(), whole: false, tall: Tall::default() };
        picker.search();
        picker
    }

    /// Asks something that a few items answer.
    pub fn question(question: impl Into<String>, answers: Vec<Item>) -> Self {
        Self { asks: true, ..Self::new(question, answers) }
    }

    /// The same with lines to read before one answers. They break nowhere by themselves.
    pub fn telling(question: impl Into<String>, above: Vec<String>, answers: Vec<Item>) -> Self {
        Self { above, ..Self::question(question, answers) }
    }

    /// What can be done at a place in the window.
    pub fn menu(place: (f64, f64), items: Vec<Item>) -> Self {
        Self { place: Some(place), ..Self::question("", items) }
    }

    /// Asks for a line that is not shown, copied or told.
    pub fn secret(hint: impl Into<String>, items: Vec<Item>) -> Self {
        Self { hides: true, filters: false, ..Self::new(hint, items) }
    }

    /// The line as others may know it.
    pub fn line(&self) -> std::borrow::Cow<'_, Field> {
        if self.hides { std::borrow::Cow::Owned(self.field.masked()) } else { std::borrow::Cow::Borrowed(&self.field) }
    }

    /// Asks for a line, which goes to this argument of the command that is chosen.
    pub fn ask(hint: impl Into<String>, text: &str, items: Vec<Item>, argument: &'static str) -> Self {
        let mut picker = Self::new(hint, items);
        picker.answers = Some(argument);
        picker.field.insert(text);
        picker.field.select_all();
        picker.search();
        picker
    }

    /// One that whoever opened it follows.
    pub fn followed(self, id: Option<String>, actions: Vec<Action>, filters: bool, previews: bool) -> Self {
        let mut picker = Self { id, actions, filters, beside: previews.then_some(None), ..self };
        picker.search();
        picker
    }

    pub fn width(&self) -> f64 {
        match self.beside {
            _ if self.place.is_some() => MENU,
            Some(_) => WIDE,
            None => WIDTH,
        }
    }

    /// Other rows. The one that was selected stays so if it is still there.
    pub fn change(&mut self, items: Vec<Item>) {
        let chosen = self.chosen().map(|i| i.choice.clone());
        self.items = items;
        self.search();
        if let Some(chosen) = chosen {
            self.point_at(|c| *c == chosen);
        }
    }

    /// False if there is no room for one.
    pub fn show_beside(&mut self, preview: Preview) -> bool {
        self.beside.as_mut().map(|b| *b = Some(preview)).is_some()
    }

    pub fn has_actions(&self) -> bool {
        !self.actions.is_empty()
    }

    pub fn action(&self) -> Option<&str> {
        self.took.map(|t| self.actions[t].name.as_str())
    }

    /// What stands above the rows, and the keys that do more than choose, for those who do
    /// not see them.
    pub fn told(&self) -> String {
        let keys = self.actions.iter().map(|a| format!("{}: {}", a.chord, a.title)).collect::<Vec<_>>().join(", ");
        let beside = self.beside.iter().flatten().map(Preview::words).collect::<String>();
        [self.above.join(" "), keys, beside].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(". ")
    }

    pub fn search(&mut self) {
        let typed = if self.filters { self.field.text() } else { "" };
        if let Some(argument) = self.answers {
            for item in &mut self.items {
                if let Choice::Sure(_, given) = &mut item.choice {
                    given.insert(argument.into(), json!(self.field.text()));
                }
            }
            self.found = (0..self.items.len()).map(|i| (i, Vec::new())).collect();
            self.list = List::new(self.found.len(), self.list.room());
            return;
        }
        let fits = |(i, item): (usize, &Item)| Some((i, find(typed, &item.title, &[&item.detail, &item.also])?));
        let mut found: Vec<_> = self.items.iter().enumerate().filter_map(fits).collect();
        if !typed.trim().is_empty() {
            // Of equals the shorter is nearer to what was typed.
            found.sort_by_key(|(i, fit)| (-fit.score, self.items[*i].title.chars().count()));
        }
        self.found = found.into_iter().map(|(i, fit)| (i, fit.marks)).collect();
        self.list = List::new(self.found.len(), self.list.room());
        self.tall.offset = 0;
    }

    pub fn chosen(&self) -> Option<&Item> {
        self.found.get(self.list.selected()?).map(|f| &self.items[f.0])
    }

    pub fn count(&self) -> usize {
        self.found.len()
    }

    /// The rows on show, and whether each is the selected one.
    pub fn shown(&self) -> impl Iterator<Item = (usize, &Item, bool)> {
        self.list.shown().map(|row| (row, &self.items[self.found[row].0], self.list.selected() == Some(row)))
    }

    /// Points at a row that is on show.
    pub fn select(&mut self, row: usize) -> bool {
        let before = self.list;
        self.list.select(row);
        self.list != before
    }

    /// Selects the item that is meant, wherever it is.
    pub fn point_at(&mut self, meant: impl Fn(&Choice) -> bool) {
        if let Some(row) = self.found.iter().position(|f| meant(&self.items[f.0].choice)) {
            self.list.step(row as isize);
        }
    }

    /// By rows, or by lines where the rows have several.
    pub fn scroll(&mut self, rows: isize) {
        if self.whole { self.tall.scroll(rows) } else { self.list.scroll(rows) }
    }

    fn step(&mut self, by: isize) {
        let before = self.list.selected();
        if self.whole && before.is_some_and(|row| self.tall.within(row, by)) {
            return;
        }
        self.list.step(by);
        // A page beyond the last row stays at its end.
        if let Some(row) = self.list.selected().filter(|row| self.whole && (by.abs() == 1 || before != Some(*row))) {
            self.tall.reveal(row, by);
        }
    }

    pub fn insert(&mut self, text: &str) {
        if self.asks {
            return;
        }
        self.field.insert(text);
        self.search();
    }

    pub fn press(&mut self, chord: Chord) -> Did {
        let (key, mods) = (chord.key(), chord.mods());
        let extend = mods.has(Mods::SHIFT);
        let page = if self.whole { self.tall.page() } else { self.list.room() as isize };
        self.took = self.actions.iter().position(|a| a.chord == chord);
        if self.took.is_some() {
            return Did::Chose;
        }
        match key {
            Some(Key::Named(Named::Escape)) => return Did::Close,
            Some(Key::Named(Named::Enter)) => return Did::Chose,
            Some(Key::Named(Named::Up)) => self.step(-1),
            Some(Key::Named(Named::Down)) => self.step(1),
            Some(Key::Named(Named::Tab)) => self.step(if extend { -1 } else { 1 }),
            // As in shells and editors.
            Some(Key::Char('p')) if mods == Mods::CTRL => self.step(-1),
            Some(Key::Char('n')) if mods == Mods::CTRL => self.step(1),
            Some(Key::Named(Named::PageUp)) => self.step(-page),
            Some(Key::Named(Named::PageDown)) => self.step(page),
            _ => {
                let before = self.field.text().len();
                if !typed(&mut self.field, chord) {
                    return Did::Nothing;
                }
                if self.field.text().len() != before {
                    self.search();
                }
            }
        }
        Did::Something
    }

    /// Its height for the width it has and the room there is, all in pixels of the screen. Each
    /// part is drawn as so many whole ones, and those add up to more or less than all of it would
    /// by itself.
    pub fn fit(&mut self, (width, room): (i32, i32), ruler: &mut Ruler) -> i32 {
        let scale = ruler.scale;
        let whole = |length: f64| (length * scale).round() as i32;
        let row = whole(ROW).max(1);
        let around = if self.place.is_some() { 0 } else { whole(FIELD) } + 2 * whole(EDGE) + if self.actions.is_empty() { 0 } else { whole(FOOT) } + row * self.above.len() as i32;
        if self.whole {
            // A little less than there is, as a line is measured in parts and drawn as one.
            let across = width as f64 / scale - 2.0 * (EDGE + SIDE) - 2.0;
            let mut end = 0;
            let lines = self.found.iter().map(|f| wrapped(&self.items[f.0].detail, across, |t| ruler.wide(t, 11.0)));
            let rows = lines.map(|lines| {
                end += row + lines.len() as i32 * whole(LINE) + whole(AFTER);
                (lines, end)
            });
            self.tall.rows = rows.collect();
            let before = self.tall.seen;
            (self.tall.seen, self.tall.line) = (end.max(row).min((room - around).max(row)).min(row * MOST_ROWS as i32), whole(LINE));
            self.list.resize(self.found.len());
            // The window may have changed.
            if let Some(row) = self.list.selected().filter(|_| before != self.tall.seen) {
                self.tall.reveal(row, 1);
            }
            self.tall.scroll(0);
            return around + self.tall.seen;
        }
        let rows = (((room - around) / row).max(1) as usize).min(MOST_ROWS);
        self.list.resize(rows);
        // One row is left to say that there is nothing. What stands beside them would jump
        // if the rows came and went.
        let shown = if self.beside.is_some() { rows } else { self.list.shown().len().max(1) };
        around + row * shown as i32
    }

    pub fn view(&self, c: &Chrome, preedit: &str, ruler: &mut Ruler) -> View<Area> {
        let line = |width, color| Some(Border { width, color });
        let field = Line {
            field: self.line().into_owned(),
            preedit: if self.hides { String::new() } else { preedit.into() },
            hint: self.hint.clone(),
            font: Font::Interface,
            size: 13.0,
            color: c.text_bright,
            muted: c.text_muted,
            selection: c.border_strong,
            cursor: c.accent,
        };
        let field = if self.asks { View::text(self.hint.clone(), 13.0, c.text_bright) } else { View::line(field) };
        let field = View::column(vec![field.length(Length::Share(1.0))]).padding([0.0, 14.0, 0.0, 14.0]).borders([None, None, line(1.0, c.border), None]);
        let mut rows = Vec::new();
        for row in self.list.shown() {
            let (index, marks) = &self.found[row];
            let (item, selected) = (&self.items[*index], self.list.selected() == Some(row));
            let ink = if selected { c.text_bright } else { c.text };
            let title = View::text(item.title.clone(), 12.0, ink).marked(marks.clone(), c.accent).length(Length::Share(1.0));
            let width = if self.beside.is_some() { WIDE - PREVIEW } else { WIDTH };
            let mut parts = vec![title];
            let keys = View::text(item.keys.clone(), 11.0, c.text_muted).fixed();
            if self.place.is_none() && !item.detail.is_empty() && !self.whole {
                // The space around the parts and between them.
                let others = ruler.wide(&item.title, 12.0) + ori_ui::width(&keys, ruler.scale, ruler.text) + 2.0;
                let room = aside(width - 64.0, others, ruler.wide(&item.detail, 11.0).ceil() + 1.0);
                // Paths differ at their end, and what is told in words begins with what matters.
                let detail = View::text(item.detail.clone(), 11.0, c.text_muted).ending(item.detail.contains(['/', '\\']));
                parts.push(detail.length(Length::Fixed(room)));
            }
            if !item.keys.is_empty() {
                parts.push(keys);
            }
            let bar = line(EDGE, c.accent).filter(|_| selected);
            let (mut view, mut high) = (View::row(parts).gap(16.0), ROW);
            if let Some((lines, _)) = self.tall.rows.get(row).filter(|_| self.whole) {
                let lines = lines.iter().map(|l| View::text(l.clone(), 11.0, c.text_muted).length(Length::Fixed(LINE)));
                view = View::column(std::iter::once(view.length(Length::Fixed(ROW))).chain(lines).collect());
                let (top, bottom) = self.tall.row(row);
                high = (bottom - top) as f64 / ruler.scale;
            }
            let view = view.padding([0.0, SIDE, 0.0, if selected { SIDE - EDGE } else { SIDE }]).borders([None, None, None, bar]);
            rows.push(view.fill(if selected { c.hover } else { c.surface }).id(Area::Row(row)).length(Length::Fixed(high)));
        }
        if self.whole && !rows.is_empty() {
            rows = vec![View::scroll(View::column(rows), self.tall.offset as f64 / ruler.scale, None).barred(c.border_strong).length(Length::Share(1.0))];
        }
        if self.found.is_empty() {
            rows.push(View::text("No matches", 12.0, c.text_muted).padding([0.0, 14.0, 0.0, 14.0]).length(Length::Fixed(ROW)));
        }
        let mut all = Vec::new();
        if self.place.is_none() {
            all.push(field.length(Length::Fixed(FIELD)));
        }
        all.extend(self.above.iter().map(|l| View::text(l.clone(), 12.0, c.text_muted).padding([0.0, 14.0, 0.0, 14.0]).length(Length::Fixed(ROW))));
        if let Some(beside) = &self.beside {
            let shown = beside.as_ref().map_or(View::empty(), |b| View::scroll(b.view(c), 0.0, None)).length(Length::Share(1.0));
            let beside = View::column(vec![shown]).padding([6.0, 10.0, 6.0, 10.0]).borders([None, None, None, line(1.0, c.border)]);
            all.push(View::row(vec![View::column(rows).length(Length::Share(1.0)), beside.length(Length::Fixed(PREVIEW))]).length(Length::Share(1.0)));
        } else {
            all.append(&mut rows);
        }
        if !self.actions.is_empty() {
            let keys = self.actions.iter().map(|a| View::row(vec![View::text(a.chord.to_string(), 11.0, c.text).fixed(), View::text(a.title.clone(), 11.0, c.text_muted)]).gap(6.0));
            all.push(View::row(keys.collect()).gap(16.0).padding([0.0, 14.0, 0.0, 14.0]).borders([line(1.0, c.border), None, None, None]).length(Length::Fixed(FOOT)));
        }
        View::column(all).id(Area::Panel).fill(c.surface).borders([line(EDGE, c.border_strong); 4])
    }

    pub fn state(&self) -> Value {
        let row = |row: usize| {
            let item = &self.items[self.found[row].0];
            json!({ "title": item.title, "detail": item.detail, "keys": item.keys })
        };
        json!({
            "id": self.id, "actions": self.actions.iter().map(|a| a.chord.to_string()).collect::<Vec<_>>(), "beside": self.beside.iter().flatten().map(Preview::words).next(),
            "hint": self.hint, "above": self.above, "text": self.line().text(), "count": self.found.len(), "selected": self.list.selected(),
            "first": self.list.shown().start, "rows": self.list.shown().map(row).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::told;
    use ori_core::Right;
    use ori_render::quad::Rect;
    use ori_render::text::{Text, TextOptions};
    use ori_ui::{Body, Painted, paint};
    use std::collections::BTreeSet;

    fn picker() -> Picker {
        let item = |title: &str, also: &str| Item { title: title.into(), detail: "Pane".into(), keys: String::new(), also: also.into(), choice: Choice::Value(json!(also)) };
        Picker::new("find", vec![item("Split pane right", "pane.split"), item("Close pane", "pane.close"), item("Open new tab", "tab.new")])
    }

    /// Its height with room enough at the side.
    fn high(p: &mut Picker, room: i32) -> i32 {
        p.fit((600, room), &mut Ruler { text: &mut Text::new(TextOptions::default(), 2048), scale: 1.0 })
    }

    fn press(p: &mut Picker, keys: &str) -> Did {
        p.press(Chord::parse(keys).unwrap())
    }

    #[test]
    fn lines_above_the_answers_take_room_and_cannot_be_chosen() {
        let items = picker().items;
        let mut plain = Picker::question("Updated", items.clone());
        let mut told = Picker::telling("Updated", vec!["one".into(), "two".into()], items);
        assert_eq!(high(&mut told, 1000), high(&mut plain, 1000) + 2 * 26);
        assert_eq!((told.chosen(), told.count()), (plain.chosen(), plain.count()));
        assert_eq!(told.told(), "one two");
        assert_eq!(told.state()["above"], json!(["one", "two"]));
    }

    #[test]
    fn a_long_detail_leaves_the_title_its_room() {
        assert_eq!(aside(500.0, 100.0, 40.0), 40.0);
        assert_eq!(aside(500.0, 300.0, 400.0), 200.0);
        assert_eq!(aside(600.0, 900.0, 400.0), 200.0, "a long title leaves some too");
    }

    #[test]
    fn a_menu_is_its_rows_alone_and_keys_go_through_them() {
        let item = |title: &str| Item { title: title.into(), detail: "Pane".into(), keys: "F5".into(), also: String::new(), choice: Choice::Value(json!(title)) };
        let mut menu = Picker::menu((10.0, 20.0), vec![item("Copy"), item("Paste")]);
        assert_eq!((menu.width(), high(&mut menu, 1000)), (MENU, 2 * 2 + 2 * 26));
        menu.insert("p");
        assert_eq!(menu.count(), 2, "nothing is typed into it");
        press(&mut menu, "down");
        assert_eq!(menu.chosen().unwrap().title, "Paste");
        assert_eq!(press(&mut menu, "enter"), Did::Chose);
        assert_eq!(press(&mut menu, "escape"), Did::Close);
    }

    #[test]
    fn typing_finds_and_keys_choose() {
        let mut p = picker();
        assert_eq!(p.chosen().unwrap().title, "Split pane right");
        assert_eq!((press(&mut p, "ctrl+n"), press(&mut p, "down")), (Did::Something, Did::Something));
        assert_eq!(p.chosen().unwrap().title, "Open new tab");
        press(&mut p, "ctrl+n");
        press(&mut p, "ctrl+p");
        assert_eq!(p.chosen().unwrap().title, "Open new tab");
        p.insert("close pa");
        assert_eq!(p.chosen().unwrap().title, "Close pane");
        press(&mut p, "ctrl+w");
        press(&mut p, "ctrl+w");
        p.insert("tab.new");
        assert_eq!(p.chosen().unwrap().title, "Open new tab");
        p.insert(" nothing");
        assert_eq!(p.chosen(), None);
        assert_eq!(press(&mut p, "enter"), Did::Chose);
        press(&mut p, "ctrl+a");
        press(&mut p, "backspace");
        assert_eq!((p.field.text(), p.state()["count"].as_u64()), ("", Some(3)));
        assert_eq!((press(&mut p, "ctrl+x"), press(&mut p, "escape")), (Did::Nothing, Did::Close));
    }

    #[test]
    fn it_is_as_tall_as_its_rows_and_never_taller_than_the_room() {
        let mut p = picker();
        assert_eq!(high(&mut p, 500), 40 + 4 + 3 * 26);
        assert_eq!(high(&mut p, 100), 40 + 4 + 2 * 26);
        p.insert("zzz");
        assert_eq!(high(&mut p, 500), 40 + 4 + 26);
    }

    #[test]
    fn no_row_is_cut_at_any_scale() {
        let colors = &crate::theme::Theme::built_in().chrome;
        let mut text = Text::new(TextOptions::default(), 2048);
        let delete = || vec![Action { chord: Chord::parse("ctrl+x").unwrap(), name: "delete".into(), title: "Delete".into() }];
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0] {
            for count in 1..=MOST_ROWS {
                let items = || vec![picker().items.remove(0); count];
                let kinds = [
                    ("a list", Picker::new("find", items()), 0.0),
                    ("a menu", Picker::menu((0.0, 0.0), items()), 0.0),
                    ("a list with keys", Picker::new("find", items()).followed(None, delete(), true, false), FOOT),
                    ("a question", Picker::telling("Updated", vec!["one".into(), "two".into()], items()), 0.0),
                ];
                for (kind, mut picker, foot) in kinds {
                    let whole = |length: f64| (length * scale).round() as i32;
                    let width = whole(picker.width());
                    let height = picker.fit((width, 10_000), &mut Ruler { text: &mut text, scale });
                    let view = picker.view(colors, "", &mut Ruler { text: &mut text, scale });
                    let mut out = Painted::default();
                    paint(&view, Rect { x: 0, y: 0, width, height }, colors.surface, scale, &mut text, &mut out);
                    let rows: Vec<_> = out.areas.iter().filter(|(area, _)| matches!(area, Area::Row(_))).map(|(_, rect)| *rect).collect();
                    let about = format!("{kind} of {count} at {scale}");
                    assert_eq!(rows.iter().map(|r| r.height).collect::<Vec<_>>(), vec![whole(ROW); count], "{about}");
                    // Nothing is left empty below it either.
                    assert_eq!(rows[count - 1].y + rows[count - 1].height, height - whole(EDGE) - whole(foot), "{about}");
                }
            }
        }
    }

    /// All that a plugin can ask for, and two plugins beside it that ask for nothing.
    fn plugins() -> Picker {
        let all: BTreeSet<Right> = [Right::Processes, Right::Network, Right::Files, Right::Clipboard, Right::Input, Right::Screens].into();
        let item = |title: &str, detail: String| Item { title: title.into(), detail, keys: String::new(), also: String::new(), choice: Choice::Value(json!(title)) };
        let none = || "Needs no permissions".to_string();
        let mut picker = Picker::new("Enabled", vec![item("Clock", none()), item("Everything", format!("Needs permissions: {}", told(&all))), item("Notes", none())]);
        picker.whole = true;
        picker
    }

    /// Lays it out and paints it as a window does.
    fn painted(picker: &mut Picker, (width, room): (i32, i32), scale: f64, text: &mut Text) -> (View<Area>, Painted<Area>, i32) {
        let colors = &crate::theme::Theme::built_in().chrome;
        let height = picker.fit((width, room), &mut Ruler { text, scale });
        let view = picker.view(colors, "", &mut Ruler { text, scale });
        let mut out = Painted::default();
        paint(&view, Rect { x: 0, y: 0, width, height }, colors.surface, scale, text, &mut out);
        (view, out, height)
    }

    /// The small texts of a row, which are those of its detail.
    fn small(view: &View<Area>, row: usize, within: bool, found: &mut Vec<String>) {
        let within = within || view.id == Some(Area::Row(row));
        match &view.body {
            Body::Row(children) | Body::Column(children) => children.iter().for_each(|c| small(c, row, within, found)),
            Body::Scroll(scroll) => small(&scroll.view, row, within, found),
            Body::Text(label) if within && label.size == 11.0 => found.push(label.text.clone()),
            _ => {}
        }
    }

    #[test]
    fn every_permission_is_there_whole_and_the_gravest_come_first() {
        let mut text = Text::new(TextOptions::default(), 2048);
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            // The narrowest window with its margins, and a wide one.
            for across in [320.0 - 32.0, WIDTH] {
                let width = (across * scale).round() as i32;
                let mut p = plugins();
                let (view, ..) = painted(&mut p, (width, 10_000), scale, &mut text);
                let mut lines = Vec::new();
                small(&view, 1, false, &mut lines);
                let detail = lines.join(" ");
                assert_eq!(detail, p.items[1].detail, "{across} at {scale}");
                let places = ["input (", "even at a password prompt)", "processes", "network", "files (", "clipboard", "screens"].map(|t| detail.find(t));
                assert!(places.iter().all(Option::is_some) && places.is_sorted(), "{detail}");
                let room = width - 2 * ((EDGE * scale).round() + (SIDE * scale).round()) as i32;
                for line in lines {
                    let wide = (Ruler { text: &mut text, scale }.wide(&line, 11.0) * scale).ceil() as i32;
                    assert!(wide <= room, "{line} is cut off: {wide} of {room} at {scale}");
                }
            }
        }
    }

    #[test]
    fn keys_and_the_wheel_reach_every_line_of_a_row_that_is_higher_than_the_list() {
        let mut text = Text::new(TextOptions::default(), 2048);
        for scale in [1.0, 2.0] {
            let room = ((288.0 * scale) as i32, (100.0 * scale) as i32);
            let mut p = plugins();
            painted(&mut p, room, scale, &mut text);
            let ((top, bottom), seen, line) = (p.tall.row(1), p.tall.seen, p.tall.line);
            assert!(bottom - top > seen + 2 * line, "the test needs a row that is higher than the list");
            let at = |p: &Picker| (p.list.selected().unwrap(), p.tall.offset);
            // Down through all of it, no line left out, then on, and the same way back.
            press(&mut p, "down");
            assert_eq!(at(&p), (1, top));
            let mut before = top;
            while at(&p) != (1, bottom - seen) {
                press(&mut p, "down");
                assert!(at(&p).0 == 1 && at(&p).1 > before && at(&p).1 - before <= line);
                before = at(&p).1;
            }
            press(&mut p, "down");
            assert_eq!(at(&p).0, 2);
            press(&mut p, "up");
            assert_eq!(at(&p), (1, bottom - seen));
            press(&mut p, "up");
            assert_eq!(at(&p), (1, bottom - seen - line));
            // Pages leave nothing out either, and stay at the ends.
            press(&mut p, "page_up");
            assert_eq!(at(&p), (1, (bottom - seen - line - (seen - line).max(line)).max(top)));
            for _ in 0..50 {
                press(&mut p, "page_down");
            }
            assert_eq!(at(&p).0, 2);
            for _ in 0..50 {
                press(&mut p, "page_up");
            }
            assert_eq!(at(&p), (0, 0));
            // These are for what is typed, as in every list.
            let there = at(&p);
            assert_eq!((press(&mut p, "end"), at(&p), press(&mut p, "home"), at(&p)), (Did::Something, there, Did::Something, there));
            // The wheel goes by lines, leaves the choice alone and stops at both ends.
            p.scroll(1);
            assert_eq!(at(&p), (0, line));
            p.scroll(1000);
            assert_eq!(at(&p), (0, p.tall.row(2).1 - seen));
            p.scroll(-1000);
            assert_eq!(at(&p), (0, 0));
        }
    }

    #[test]
    fn a_click_hits_the_row_under_it_whatever_the_heights() {
        let mut text = Text::new(TextOptions::default(), 2048);
        for scale in [1.0, 1.25, 2.0] {
            let whole = |length: f64| (length * scale).round() as i32;
            let mut p = plugins();
            painted(&mut p, (whole(288.0), whole(150.0)), scale, &mut text);
            let last = p.tall.row(2).1 - p.tall.seen;
            for lines in 0..=last / p.tall.line + 1 {
                (p.tall.offset, p.list) = (0, List::new(3, 3));
                p.scroll(lines as isize);
                let (_, out, height) = painted(&mut p, (whole(288.0), whole(150.0)), scale, &mut text);
                let first = whole(FIELD) + whole(EDGE);
                for y in first..height - whole(EDGE) {
                    let row = (0..3).find(|row| (p.tall.row(*row).0..p.tall.row(*row).1).contains(&(y - first + p.tall.offset))).unwrap();
                    assert_eq!(out.at(whole(100.0), y), Some(&Area::Row(row)), "{y} after {lines} lines at {scale}");
                }
                // To point at one that is seen in part does not move it away from the pointer.
                let (Some(Area::Row(row)), offset) = (out.at(whole(100.0), first).copied(), p.tall.offset) else { panic!("no row") };
                p.select(row);
                assert_eq!((p.list.selected(), p.tall.offset), (Some(row), offset));
            }
        }
    }

    #[test]
    fn the_chosen_row_stays_in_view_as_the_window_changes() {
        let mut text = Text::new(TextOptions::default(), 2048);
        let mut p = plugins();
        painted(&mut p, (600, 1000), 1.0, &mut text);
        press(&mut p, "down");
        assert_eq!(p.tall.offset, 0);
        for room in [100, 120, 90, 1000] {
            painted(&mut p, (288, room), 1.0, &mut text);
            let ((top, bottom), end) = (p.tall.row(1), p.tall.offset + p.tall.seen);
            assert!(p.tall.offset == top || p.tall.offset < top && bottom <= end, "{room}");
        }
        // Painting it again leaves alone what the wheel did.
        painted(&mut p, (288, 100), 1.0, &mut text);
        p.scroll(-1000);
        painted(&mut p, (288, 100), 1.0, &mut text);
        assert_eq!((p.list.selected(), p.tall.offset), (Some(1), 0));
    }

    #[test]
    fn typing_while_a_high_row_is_chosen_begins_at_the_top() {
        let mut text = Text::new(TextOptions::default(), 2048);
        let mut p = plugins();
        let show = |p: &mut Picker, text: &mut Text| painted(p, (288, 100), 1.0, text).2;
        show(&mut p, &mut text);
        for _ in 0..5 {
            press(&mut p, "down");
        }
        assert!(p.list.selected() == Some(1) && p.tall.offset > p.tall.row(1).0);
        p.insert("clock");
        // One key may come before it is painted again.
        press(&mut p, "down");
        assert_eq!(show(&mut p, &mut text), 40 + 4 + 26 + 16 + 6);
        assert_eq!((p.chosen().unwrap().title.as_str(), p.count(), p.tall.offset), ("Clock", 1, 0));
        p.insert("zzz");
        assert_eq!((show(&mut p, &mut text), p.chosen()), (40 + 4 + 26, None));
        press(&mut p, "down");
        press(&mut p, "ctrl+w");
        show(&mut p, &mut text);
        assert_eq!((p.chosen().unwrap().title.as_str(), p.count(), p.tall.offset), ("Clock", 3, 0));
    }

    #[test]
    fn a_list_of_one_line_each_looks_as_ever() {
        let colors = &crate::theme::Theme::built_in().chrome;
        let mut text = Text::new(TextOptions::default(), 2048);
        let mut p = plugins();
        (p.whole, p.items[0].keys) = (false, "F5".into());
        for scale in [1.0, 1.5, 2.0] {
            let whole = |length: f64| (length * scale).round() as i32;
            let mut ruler = Ruler { text: &mut text, scale };
            assert_eq!(p.fit((300, 1000), &mut ruler), whole(40.0) + 2 * whole(2.0) + 3 * whole(26.0));
            let row = |row: usize, ruler: &mut Ruler| {
                let (item, selected) = (&p.items[row], row == 0);
                let keys = View::text(item.keys.clone(), 11.0, colors.text_muted).fixed();
                let others = ruler.wide(&item.title, 12.0) + ori_ui::width(&keys, scale, ruler.text) + 2.0;
                let room = aside(600.0 - 64.0, others, ruler.wide(&item.detail, 11.0).ceil() + 1.0);
                let title = View::text(item.title.clone(), 12.0, if selected { colors.text_bright } else { colors.text }).marked(Vec::new(), colors.accent).length(Length::Share(1.0));
                let mut parts = vec![title, View::text(item.detail.clone(), 11.0, colors.text_muted).ending(false).length(Length::Fixed(room))];
                parts.extend((!item.keys.is_empty()).then_some(keys));
                let bar = selected.then_some(Border { width: 2.0, color: colors.accent });
                let view = View::row(parts).gap(16.0).padding([0.0, 14.0, 0.0, if selected { 12.0 } else { 14.0 }]).borders([None, None, None, bar]);
                view.fill(if selected { colors.hover } else { colors.surface }).id(Area::Row(row)).length(Length::Fixed(26.0))
            };
            let expected: Vec<_> = (0..3).map(|n| row(n, &mut ruler)).collect();
            let Body::Column(parts) = p.view(colors, "", &mut ruler).body else { panic!("no column") };
            assert_eq!(parts[1..], expected);
        }
    }

    #[test]
    fn whoever_follows_it_changes_its_rows_and_hears_of_other_keys() {
        let item = |title: &str| Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice: Choice::Value(json!(title)) };
        let delete = Action { chord: Chord::parse("ctrl+x").unwrap(), name: "delete".into(), title: "Delete".into() };
        let mut p = Picker::new("find", vec![item("one"), item("two")]).followed(Some("me.p".into()), vec![delete], false, true);
        // They find what fits, so nothing is left out here.
        p.insert("w");
        assert_eq!(p.count(), 2);
        press(&mut p, "down");
        p.change(vec![item("zero"), item("one"), item("two")]);
        assert_eq!(p.chosen().unwrap().title, "two");
        p.change(vec![item("zero")]);
        assert_eq!(p.chosen().unwrap().title, "zero");
        assert_eq!((press(&mut p, "enter"), p.action().map(String::from)), (Did::Chose, None));
        assert_eq!((press(&mut p, "ctrl+x"), p.action()), (Did::Chose, Some("delete")));
        // As high with one row as with many, for what stands beside them.
        assert_eq!(high(&mut p, 1000), 40 + 4 + 24 + 12 * 26);
        assert!(p.show_beside(Preview::read(&json!({ "column": ["a", "b"] })).unwrap()));
        assert_eq!(p.state()["beside"], "a b");
        assert!(Preview::read(&json!({ "text": "a", "click": "tab.new" })).is_err());
    }
}
