//! What the person does with a theme that is being made: where the keyboard is, what is typed,
//! and what a click, a key or the hand in the picker means. [`Act`] says what the app has to
//! do about it.

use super::maker::{Maker, Part, ROWS};
use crate::keys::Chord;
use crate::picker::line::typed;
use accesskit::Role;
use ori_theme::color::{hex, parse};
use ori_theme::{Rgb, Scheme, Shade};
use ori_ui::Field;
use ori_vt::input::{Key, Mods, Named};
use serde_json::{Value, json};

/// A place that can be pointed at or reached with the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    Name,
    Half(Shade),
    /// A color, by its place among all of them.
    Part(usize),
    /// Takes the nearest color that reads well.
    Better,
    /// How strong and how bright, as a plane.
    Plane,
    Hue,
    Value,
    /// Has the color follow from the others again.
    Free,
    Undo,
    Redo,
    Cancel,
    Save,
}

impl Spot {
    /// Whether it follows the pointer while that is held.
    pub fn is_pulled(self) -> bool {
        matches!(self, Self::Plane | Self::Hue)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Nothing,
    Shown,
    /// The colors are other ones now.
    Wear,
    Cancel,
    Save,
}

pub struct Making {
    pub maker: Maker,
    pub name: Field,
    pub value: Field,
    pub at: Spot,
    /// The theme it was made from, by the name in the settings.
    pub from: String,
    pub problem: Option<String>,
    /// Names of files that it may be written over.
    pub mine: Vec<String>,
    pub(super) offset: f64,
    /// Whether the place with the keyboard has to be on show.
    pub(super) reveal: bool,
}

/// What someone who does not see a place is told of it.
pub struct Told {
    pub spot: Spot,
    pub name: String,
    pub more: String,
    pub role: Role,
    pub on: Option<bool>,
}

fn field(text: &str) -> Field {
    let mut field = Field::default();
    field.insert(text);
    field
}

impl Making {
    pub fn new(name: &str, from: &str, scheme: Scheme, other: Option<Scheme>) -> Self {
        let mut new = Self { maker: Maker::new(scheme, other), name: field(name), value: Field::default(), at: Spot::Part(0), from: from.into(), problem: None, mine: Vec::new(), offset: 0.0, reveal: true };
        new.tell();
        new
    }

    /// Whether it would be missed.
    pub fn is_worth_keeping(&self) -> bool {
        self.maker.changed()
    }

    pub fn wheel(&mut self, rows: isize) {
        self.offset = (self.offset + rows as f64 * 20.0).max(0.0);
        self.reveal = false;
    }

    pub fn painted(&mut self, offset: Option<f64>) {
        self.offset = offset.unwrap_or(self.offset);
    }

    pub fn told(&self) -> Vec<Told> {
        let scheme = self.maker.scheme();
        let (free, (undo, redo)) = (self.maker.part.follows() && self.maker.part.is_set(scheme), self.maker.can());
        let part = self.maker.part;
        let [hue, strong, bright] = self.maker.hand();
        let told = |spot, name: String, more: String, role, on| Told { spot, name, more, role, on };
        let button = |spot, name: &str| told(spot, name.into(), String::new(), Role::Button, None);
        let half = |shade, name: &str| told(Spot::Half(shade), name.into(), String::new(), Role::RadioButton, Some(scheme.shade == shade));
        let mut out = vec![told(Spot::Name, format!("Color scheme name: {}", self.name.text()), String::new(), Role::Button, None), half(Shade::Dark, "Edit dark color scheme"), half(Shade::Light, "Edit light color scheme")];
        out.extend(Part::all().enumerate().map(|(i, p)| {
            let follows = p.leader().filter(|_| !p.is_set(scheme)).map(|l| format!("Automatic, based on {l}"));
            let more = p.contrast(scheme).map(|c| format!("Contrast: {c:.1} to 1")).into_iter().chain(follows).collect::<Vec<_>>().join(". ");
            told(Spot::Part(i), format!("{}: {}", p.title(), hex(p.of(scheme))), more, Role::RadioButton, Some(p == part))
        }));
        out.extend(part.better(scheme).map(|c| button(Spot::Better, &format!("Use nearest readable color: {}", hex(c)))));
        out.push(told(Spot::Plane, format!("{} color: saturation {:.0}%, brightness {:.0}%", part.title(), strong * 100.0, bright * 100.0), "Use arrow keys to adjust".into(), Role::Slider, None));
        out.push(told(Spot::Hue, format!("Hue: {hue:.0} degrees"), "Use arrow keys to adjust".into(), Role::Slider, None));
        out.push(told(Spot::Value, format!("Color code: {}", self.value.text()), self.problem.clone().unwrap_or_default(), Role::Button, None));
        for (there, spot, name) in [(free, Spot::Free, "Reset to automatic color"), (undo, Spot::Undo, "Undo"), (redo, Spot::Redo, "Redo"), (true, Spot::Cancel, "Close without saving"), (true, Spot::Save, "Save and apply color scheme")] {
            if there {
                out.push(button(spot, name));
            }
        }
        out
    }

    /// Has the line with the number say what the color is.
    fn tell(&mut self) {
        self.value = field(&hex(self.maker.part.of(self.maker.scheme())));
    }

    fn spots(&self) -> Vec<Spot> {
        let mut out = vec![Spot::Name, Spot::Half(Shade::Dark), Spot::Half(Shade::Light), Spot::Part(self.part())];
        out.extend(self.maker.part.better(self.maker.scheme()).map(|_| Spot::Better));
        out.extend([Spot::Plane, Spot::Hue, Spot::Value]);
        let free = self.maker.part.follows() && self.maker.part.is_set(self.maker.scheme());
        let (undo, redo) = self.maker.can();
        out.extend([(free, Spot::Free), (undo, Spot::Undo), (redo, Spot::Redo), (true, Spot::Cancel), (true, Spot::Save)].into_iter().filter(|s| s.0).map(|s| s.1));
        out
    }

    /// The place of the color that is picked among all.
    pub fn part(&self) -> usize {
        Part::all().position(|p| p == self.maker.part).unwrap_or(0)
    }

    pub fn types(&self) -> bool {
        matches!(self.at, Spot::Name | Spot::Value)
    }

    pub fn field(&self) -> &Field {
        if self.at == Spot::Name { &self.name } else { &self.value }
    }

    fn line(&mut self) -> &mut Field {
        if self.at == Spot::Name { &mut self.name } else { &mut self.value }
    }

    fn go(&mut self, by: isize) {
        let spots = self.spots();
        let now = spots.iter().position(|s| *s == self.at).unwrap_or(0) as isize;
        self.at = spots[(now + by).rem_euclid(spots.len() as isize) as usize];
        if self.types() {
            self.line().select_all();
        }
    }

    /// Goes on if the place that had the keyboard is gone.
    fn settle(&mut self) {
        if !self.spots().contains(&self.at) {
            self.at = Spot::Part(self.part());
        }
        self.tell();
    }

    /// Gives a color from outside, or has it follow the others again.
    pub fn give(&mut self, part: Part, value: Option<Rgb>) {
        self.problem = None;
        self.maker.choose(part);
        match value {
            Some(color) => self.maker.set(color),
            None => self.maker.free(),
        }
        self.settle();
    }

    /// Takes the number that was typed, or says that it is none.
    fn read(&mut self) -> Act {
        if self.at != Spot::Value {
            return Act::Shown;
        }
        match parse(self.value.text()) {
            Some(color) => {
                self.problem = None;
                self.maker.set(color.rgb);
                self.tell();
                Act::Wear
            }
            None => {
                self.problem = Some("Cannot read this value as a color. Use a format like `#ff8800`, `rgb()`, or `hsl()`.".into());
                Act::Shown
            }
        }
    }

    pub fn insert(&mut self, text: &str) -> Act {
        if !self.types() {
            // Whoever begins to write a number means the color.
            if !text.starts_with(['#', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9']) {
                return Act::Nothing;
            }
            (self.at, self.value) = (Spot::Value, Field::default());
        }
        self.problem = None;
        self.line().insert(text);
        Act::Shown
    }

    /// A click, with how far along and down in the place it was.
    pub fn click(&mut self, spot: Spot, within: (f64, f64)) -> Act {
        // What was typed counts, wherever the click goes.
        let typed = self.at == Spot::Value && spot != Spot::Value && parse(self.value.text()).is_some_and(|c| c.rgb != self.maker.part.of(self.maker.scheme()));
        let worn = typed && self.read() == Act::Wear;
        self.problem = None;
        self.at = spot;
        let act = match spot {
            Spot::Name | Spot::Value => {
                self.line().select_all();
                return if worn { Act::Wear } else { Act::Shown };
            }
            Spot::Half(shade) => {
                self.maker.turn(shade);
                Act::Wear
            }
            Spot::Part(i) => {
                if let Some(part) = Part::all().nth(i) {
                    self.maker.choose(part);
                }
                Act::Shown
            }
            Spot::Plane | Spot::Hue => self.pull(spot, within),
            Spot::Better => {
                if let Some(color) = self.maker.part.better(self.maker.scheme()) {
                    self.maker.set(color);
                }
                self.settle();
                Act::Wear
            }
            Spot::Free => {
                self.maker.free();
                Act::Wear
            }
            Spot::Undo => self.travel(true),
            Spot::Redo => self.travel(false),
            Spot::Cancel => return Act::Cancel,
            Spot::Save => return Act::Save,
        };
        self.settle();
        if worn { Act::Wear } else { act }
    }

    fn travel(&mut self, back: bool) -> Act {
        if if back { self.maker.undo() } else { self.maker.redo() } { Act::Wear } else { Act::Shown }
    }

    /// The hand is there in the plane or on the line of hues, both from 0 to 1.
    pub fn pull(&mut self, spot: Spot, (x, y): (f64, f64)) -> Act {
        let [hue, strong, bright] = self.maker.hand();
        let hand = match spot {
            Spot::Plane => [hue, x, 1.0 - y],
            Spot::Hue => [x * 360.0, strong, bright],
            _ => return Act::Nothing,
        };
        let before = self.maker.part.of(self.maker.scheme());
        self.maker.pull(hand);
        self.tell();
        if self.maker.part.of(self.maker.scheme()) == before { Act::Shown } else { Act::Wear }
    }

    pub fn let_go(&mut self) {
        self.maker.let_go();
    }

    pub fn press(&mut self, chord: Chord) -> Act {
        let (Some(key), mods) = (chord.key(), chord.mods()) else { return Act::Nothing };
        self.reveal = true;
        let (plain, shift) = (mods == Mods::default(), mods == Mods::SHIFT);
        let control = |c: char, more: Mods| key == Key::Char(c) && (mods == Mods::CTRL.with(more) || mods == Mods::SUPER.with(more));
        if control('s', Mods::default()) {
            let act = self.read();
            return if self.problem.is_some() { act } else { Act::Save };
        }
        if !self.types() && control('z', Mods::default()) || !self.types() && (control('z', Mods::SHIFT) || control('y', Mods::default())) {
            let act = self.travel(control('z', Mods::default()));
            self.settle();
            return act;
        }
        let along = match key {
            Key::Named(Named::Left) => (-1, 0),
            Key::Named(Named::Right) => (1, 0),
            Key::Named(Named::Up) => (0, -1),
            Key::Named(Named::Down) => (0, 1),
            _ => (0, 0),
        };
        match key {
            Key::Named(Named::Escape) if plain => {
                if self.problem.take().is_some() || self.at == Spot::Value {
                    self.settle();
                    self.at = Spot::Part(self.part());
                    return Act::Shown;
                }
                // What was made is not lost by a key that is pressed lightly.
                if self.maker.changed() && self.at != Spot::Cancel {
                    self.at = Spot::Cancel;
                    return Act::Shown;
                }
                Act::Cancel
            }
            Key::Named(Named::Tab) if plain || shift => {
                let act = self.read();
                if self.problem.is_none() {
                    self.go(if shift { -1 } else { 1 });
                }
                act
            }
            Key::Named(Named::Enter) if self.types() => self.read(),
            Key::Named(Named::Enter) | Key::Char(' ') if plain && !self.types() => match self.at {
                Spot::Plane | Spot::Hue => Act::Nothing,
                // On to picking it.
                Spot::Part(_) => {
                    self.at = Spot::Plane;
                    Act::Shown
                }
                at => self.click(at, (0.0, 0.0)),
            },
            _ if along != (0, 0) && (plain || shift) && !self.types() => self.step(along, if shift { 10.0 } else { 1.0 }),
            _ if self.types() => {
                self.problem = None;
                let field = self.line();
                if typed(field, chord) { Act::Shown } else { Act::Nothing }
            }
            _ => Act::Nothing,
        }
    }

    fn step(&mut self, (x, y): (i32, i32), by: f64) -> Act {
        let [hue, strong, bright] = self.maker.hand();
        let act = match self.at {
            Spot::Plane => self.pull(Spot::Plane, (strong + x as f64 * by / 100.0, 1.0 - bright + y as f64 * by / 100.0)),
            Spot::Hue => self.pull(Spot::Hue, ((hue + (x - y) as f64 * by).rem_euclid(360.0) / 360.0, 0.0)),
            Spot::Part(i) => {
                let to = if y == 0 { i as isize + x as isize } else { below(i, y) as isize };
                let to = to.clamp(0, Part::all().count() as isize - 1) as usize;
                return self.click(Spot::Part(to), (0.0, 0.0));
            }
            _ => {
                self.go((x + y) as isize);
                return Act::Shown;
            }
        };
        // Each key is a step of its own.
        self.maker.let_go();
        act
    }

    pub fn state(&self) -> Value {
        let scheme = self.maker.scheme();
        json!({
            "name": self.name.text(), "from": self.from, "focus": name(self.at), "changed": self.maker.changed(), "problem": self.problem,
            "variant": if scheme.shade == Shade::Light { "light" } else { "dark" }, "color": self.maker.part.id(), "value": hex(self.maker.part.of(scheme)),
            "contrast": self.maker.part.contrast(scheme).map(|c| (c * 10.0).round() / 10.0), "undo": self.maker.can().0, "redo": self.maker.can().1,
            "colors": Part::all().map(|p| (p.id().to_string(), json!(hex(p.of(scheme))))).collect::<serde_json::Map<_, _>>(),
        })
    }
}

/// The color above or below another, whose rows are not of one length.
fn below(i: usize, by: i32) -> usize {
    let (mut row, mut first) = (0, 0);
    while i >= first + ROWS[row] {
        first += ROWS[row];
        row += 1;
    }
    let to = (row as i32 + by).clamp(0, ROWS.len() as i32 - 1) as usize;
    let along = (i - first) as f64 + 0.5;
    ROWS[..to].iter().sum::<usize>() + ((along / ROWS[row] as f64 * ROWS[to] as f64) as usize).min(ROWS[to] - 1)
}

/// How a place is called from outside.
pub fn name(spot: Spot) -> String {
    match spot {
        Spot::Name => "theme name".into(),
        Spot::Half(Shade::Light) => "theme light".into(),
        Spot::Half(Shade::Dark) => "theme dark".into(),
        Spot::Part(i) => format!("theme color {}", Part::all().nth(i).map_or("", Part::id)),
        Spot::Better => "theme better".into(),
        Spot::Plane => "theme plane".into(),
        Spot::Hue => "theme hue".into(),
        Spot::Value => "theme value".into(),
        Spot::Free => "theme follow".into(),
        Spot::Undo => "theme undo".into(),
        Spot::Redo => "theme redo".into(),
        Spot::Cancel => "theme cancel".into(),
        Spot::Save => "theme save".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{BUILT_IN_NAME, built_in};

    fn making() -> Making {
        Making::new("Mine", BUILT_IN_NAME, built_in(BUILT_IN_NAME).unwrap(), None)
    }

    fn keys(m: &mut Making, keys: &str) -> Act {
        keys.split(' ').map(|k| m.press(Chord::parse(k).unwrap())).last().unwrap()
    }

    #[test]
    fn a_color_is_picked_with_the_keys_alone() {
        let mut m = making();
        keys(&mut m, "down right");
        assert_eq!(m.state()["color"], "red");
        let before = m.state()["value"].clone();
        assert_eq!(keys(&mut m, "enter shift+right"), Act::Wear);
        assert_ne!(m.state()["value"], before);
        assert_eq!(keys(&mut m, "ctrl+z"), Act::Wear);
        assert_eq!(m.state()["value"], before);
        assert_eq!(keys(&mut m, "tab"), Act::Shown);
        assert_eq!(m.at, Spot::Hue);
    }

    #[test]
    fn a_number_is_typed_in_any_way_and_a_wrong_one_is_told() {
        let mut m = making();
        assert_eq!(m.insert("x"), Act::Nothing);
        m.insert("rgb");
        assert_eq!(m.at, Spot::Part(0));
        m.insert("#12");
        m.insert("3456");
        assert_eq!(keys(&mut m, "enter"), Act::Wear);
        assert_eq!(m.maker.scheme().foreground, [0x12, 0x34, 0x56]);
        m.click(Spot::Value, (0.0, 0.0));
        m.insert("hsl(0, 100%, 50%)");
        assert_eq!(keys(&mut m, "tab"), Act::Wear);
        assert_eq!(m.maker.scheme().foreground, [255, 0, 0]);
        m.click(Spot::Value, (0.0, 0.0));
        m.insert("nonsense");
        assert_eq!(keys(&mut m, "ctrl+s"), Act::Shown);
        assert!(m.problem.is_some());
        assert_eq!(m.maker.scheme().foreground, [255, 0, 0]);
    }

    #[test]
    fn a_key_pressed_lightly_loses_nothing() {
        let mut m = making();
        assert_eq!(keys(&mut m, "escape"), Act::Cancel);
        m.pull(Spot::Plane, (0.5, 0.5));
        m.let_go();
        assert_eq!(keys(&mut m, "escape"), Act::Shown);
        assert_eq!((m.at, keys(&mut m, "escape")), (Spot::Cancel, Act::Cancel));
    }

    #[test]
    fn the_keys_go_through_every_place_and_the_rows_of_colors() {
        let mut m = making();
        let spots = m.spots();
        m.at = spots[0];
        for spot in &spots {
            assert_eq!(m.at, *spot);
            m.press(Chord::parse("tab").unwrap());
        }
        assert_eq!(m.at, spots[0]);
        assert_eq!([below(0, 1), below(5, 1), below(13, 1), below(21, 1), below(31, 1), below(0, -1)], [6, 13, 21, 26, 31, 0]);
    }
}
