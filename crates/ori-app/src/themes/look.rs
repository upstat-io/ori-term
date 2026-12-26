//! What the theme that is being made looks like while it is: a panel at the side. Its sample
//! alone wears the colors, as nothing else does before they are saved.

use super::live::{Making, Spot};
use super::maker::{Part, ROWS};
use crate::theme::{Chrome, Theme};
use ori_render::ori_font::Font;
use ori_render::quad::{Rgba, opaque};
use ori_theme::{READABLE, Shade};
use ori_theme::color::{contrast, from_hsv, hex, mix};
use ori_ui::{Blend, Border, Field, Icon, Length, Line, Ruler, View};

pub const WIDTH: f64 = 340.0;
const PADDING: f64 = 16.0;
const EDGE: f64 = 2.0;
const HIGH: f64 = 28.0;
const SMALL: f64 = 11.0;
const PLAIN: f64 = 12.0;
/// The second is what WCAG 2 asks of large text.
const READS: [(f64, &str); 3] = [(READABLE, "easy to read"), (3.0, "hard to read"), (0.0, "unreadable")];

struct Pen<'a, I> {
    /// What a place is called where the panel stands, and without one the panel itself.
    name: &'a dyn Fn(Option<Spot>) -> I,
    c: &'a Chrome,
    hover: Option<Spot>,
    preedit: &'a str,
    at: Spot,
}

fn line(width: f64, color: Rgba) -> Option<Border> {
    Some(Border { width, color })
}

impl<I> Pen<'_, I> {
    fn edge(&self, spot: Spot) -> [Option<Border>; 4] {
        let c = self.c;
        [line(EDGE, if self.at == spot { c.accent } else if self.hover == Some(spot) { c.text_muted } else { c.border }); 4]
    }

    fn button(&self, spot: Spot, text: &str, main: bool) -> View<I> {
        let c = self.c;
        let lit = self.at == spot || self.hover == Some(spot);
        let label = View::text(text, PLAIN, if main { c.base } else if lit { c.text_bright } else { c.text }).centered().length(Length::Share(1.0));
        let view = View::row(vec![if main { label.bold() } else { label }]).id((self.name)(Some(spot))).length(Length::Share(1.0));
        if main { view.fill(if lit { c.text_bright } else { c.accent }) } else { view.fill(c.base).borders(self.edge(spot)) }
    }

    /// Always in its place, so that the others do not move when it can be used.
    fn step(&self, spot: Spot, text: &str, can: bool) -> View<I> {
        if can {
            return self.button(spot, text, false);
        }
        let c = self.c;
        let label = View::text(text, PLAIN, c.border_strong).centered().length(Length::Share(1.0));
        View::row(vec![label]).borders([line(EDGE, c.border); 4]).length(Length::Share(1.0))
    }

    fn typed(&self, spot: Spot, field: &Field, hint: &str) -> View<I> {
        let c = self.c;
        let text = if self.at == spot {
            View::line(Line { field: field.clone(), preedit: self.preedit.into(), hint: hint.into(), font: Font::Interface, size: PLAIN, color: c.text_bright, muted: c.text_muted, selection: c.border_strong, cursor: c.accent })
        } else {
            View::text(if field.text().is_empty() { hint } else { field.text() }, PLAIN, c.text)
        };
        View::row(vec![text.length(Length::Share(1.0))]).padding([0.0, 8.0, 0.0, 8.0]).fill(c.base).borders(self.edge(spot)).id((self.name)(Some(spot)))
    }

    fn heading(&self, text: &str) -> View<I> {
        View::text(format!("// {}", text.to_uppercase()), SMALL, self.c.text_muted).length(Length::Fixed(20.0))
    }
}

/// Black or white, whichever is seen on a color.
fn mark(on: ori_theme::Rgb) -> Rgba {
    opaque(if contrast([255; 3], on) >= contrast([0; 3], on) { [255; 3] } else { [0; 3] })
}

impl Making {
    /// `name` gives a place its name in the window, and the panel one for none.
    pub fn view<I>(&self, c: &Chrome, hover: Option<Spot>, preedit: &str, name: &dyn Fn(Option<Spot>) -> I, ruler: &mut Ruler) -> View<I> {
        let pen = Pen { c, name, hover, preedit, at: self.at };
        let scheme = self.maker.scheme();
        let half = |shade, text| {
            let (spot, on) = (Spot::Half(shade), scheme.shade == shade);
            let ink = if on { c.accent } else if self.maker.has(shade) { c.text } else { c.text_muted };
            let label = View::text(text, PLAIN, ink).centered().length(Length::Share(1.0));
            View::row(vec![label]).fill(if on || pen.hover == Some(spot) { c.hover } else { c.base }).borders(pen.edge(spot)).id((pen.name)(Some(spot))).length(Length::Share(1.0))
        };
        let title = View::row(vec![View::text("Color scheme", 18.0, c.text_bright).bold().length(Length::Share(1.0)), View::row(vec![half(Shade::Dark, "Dark"), half(Shade::Light, "Light")]).length(Length::Fixed(150.0))]);
        let head = View::column(vec![title.length(Length::Fixed(HIGH)), pen.typed(Spot::Name, &self.name, "Color scheme name").length(Length::Fixed(HIGH))]).gap(10.0).padding([14.0, PADDING, 12.0, PADDING]);

        let mut body = Vec::new();
        let mut first = 0;
        for (row, count) in ROWS.iter().enumerate() {
            if let Some(text) = ["Base colors", "Terminal colors", "", "App colors"].get(row).filter(|t| !t.is_empty()) {
                body.push(pen.heading(text));
            }
            let parts = Part::all().enumerate().skip(first).take(*count).map(|(i, part)| {
                let (spot, color) = (Spot::Part(i), part.of(scheme));
                let edge = if part == self.maker.part { [line(EDGE, c.text_bright); 4] } else { pen.edge(spot) };
                // One that only follows from the others has a small mark.
                let inner = if part.is_set(scheme) { Vec::new() } else { vec![View::icon(Icon::Dot, 4.0, mark(color)).length(Length::Share(1.0))] };
                View::row(inner).fill(opaque(color)).borders(edge).id((pen.name)(Some(spot))).length(Length::Share(1.0))
            });
            body.push(View::row(parts.collect()).gap(4.0).length(Length::Fixed(26.0)));
            first += count;
        }

        // The color under the pointer is named, and else the one that is picked.
        let named = if let Some(Spot::Part(i)) = pen.hover { Part::all().nth(i).unwrap_or(self.maker.part) } else { self.maker.part };
        let color = named.of(scheme);
        let told = named.contrast(scheme).map(|by| (by, READS.iter().find(|r| by >= r.0).map_or("", |r| r.1)));
        let words = told.map_or(hex(color), |(by, words)| format!("{by:.1}:1, {words}"));
        let ink = if told.is_some_and(|t| t.0 < READABLE) { c.danger } else { c.text_muted };
        body.push(View::row(vec![View::text(named.title(), PLAIN, c.text_bright).length(Length::Share(1.0)), View::text(words, SMALL, ink)]).gap(8.0).length(Length::Fixed(24.0)));
        // Always there, so that nothing moves with the pointer.
        let follows = named.leader().filter(|_| !named.is_set(scheme)).map_or(String::new(), |l| format!("Based on {l}"));
        let mut hint = vec![View::text(follows, SMALL, c.text_muted).length(Length::Share(1.0))];
        // For the color that is picked, wherever the pointer is: the keys may be on it.
        if let Some(better) = self.maker.part.better(scheme) {
            hint.push(View::empty().fill(opaque(better)).length(Length::Fixed(24.0)));
            hint.push(pen.button(Spot::Better, &format!("Use {}", hex(better)), false).length(Length::Fixed(110.0)));
        }
        body.push(View::row(hint).length(Length::Fixed(24.0)));
        body.push(self.plane(&pen).length(Length::Fixed(132.0)));
        body.push(self.hues(&pen).length(Length::Fixed(18.0)));
        let mut typed = vec![View::empty().fill(opaque(self.maker.part.of(scheme))).length(Length::Fixed(HIGH)), pen.typed(Spot::Value, &self.value, "#rrggbb").length(Length::Share(1.0))];
        if self.maker.part.follows() && self.maker.part.is_set(scheme) {
            typed.push(pen.button(Spot::Free, "Reset", false).length(Length::Fixed(80.0)));
        }
        body.push(View::row(typed).gap(6.0).length(Length::Fixed(HIGH)));
        let problem = self.problem.as_ref().map(|problem| {
            let words = ori_ui::wrapped(problem, WIDTH - 2.0 * (PADDING + EDGE), |t| ruler.wide(t, SMALL)).into_iter().map(|l| View::text(l, SMALL, c.danger).length(Length::Fixed(16.0))).collect();
            View::column(words)
        });
        // Beside what it is about: the number, or saving.
        let (number, saving) = if self.at == Spot::Value { (problem, None) } else { (None, problem) };
        body.extend(number);
        body.push(pen.heading("Preview"));
        body.push(self.sample().borders([line(EDGE, c.border); 4]));
        let body = View::column(body).gap(5.0).padding([0.0, PADDING, 10.0, PADDING]);
        let mut all = vec![head, View::scroll(body, self.offset, self.reveal.then(|| name(Some(self.at)))).barred(c.border_strong).length(Length::Share(1.0))];
        all.extend(saving.map(|s| s.padding([4.0, PADDING, 4.0, PADDING])));
        let (undo, redo) = self.maker.can();
        let steps = vec![pen.step(Spot::Undo, "Undo", undo), pen.step(Spot::Redo, "Redo", redo), pen.button(Spot::Cancel, "Cancel", false), pen.button(Spot::Save, "Save", true)];
        all.push(View::row(steps).gap(6.0).padding([9.0, PADDING, 9.0, PADDING]).borders([line(EDGE, c.border), None, None, None]).length(Length::Fixed(HIGH + 20.0)));
        View::column(all).id(name(None)).fill(c.surface).borders([None, None, None, line(EDGE, c.border_strong)])
    }

    /// Every color of the scheme in use, for a pane that has little in it.
    fn sample<I>(&self) -> View<I> {
        let scheme = self.maker.scheme();
        let of = |part: Part| opaque(part.of(scheme));
        let say = |text: &str, part| View::text(text, PLAIN, of(part)).fixed();
        let hue = |text: &str, i: usize| say(text, Part::Palette(i as u8));
        let on = |text: &str, ink, ground| say(text, ink).fill(of(ground));
        let hues = |from: usize, words: [&str; 8]| words.into_iter().enumerate().flat_map(|(i, w)| [hue(w, from + i), say(" ", Part::Text)]).collect::<Vec<_>>();
        let found = Theme::from(scheme).found;
        let hit = |text: &str, ink, ground| View::text(text, PLAIN, opaque(ink)).fixed().fill(opaque(ground));
        let dim = mix(scheme.background, scheme.foreground, 0.5);
        let link = say("link text", Part::Text).borders([None, None, line(1.0, of(Part::Text)), None]);
        let lines = [
            vec![hue("~/orchard", 4).bold(), hue(" main", 5), say(" $ make test ", Part::Text), on("_", Part::CursorText, Part::Cursor)],
            vec![hue("error", 1).bold(), say(": 1 of 48 failed, ", Part::Text), hue("47 passed", 2)],
            vec![hue("warning", 3).bold(), say(": see ", Part::Text), on("selected text", Part::SelectionText, Part::Selection)],
            vec![say("bold", Part::Text).bold(), say(" ", Part::Text), View::text("dim", PLAIN, opaque(dim)).fixed(), say(" plain ", Part::Text), link, say(" ", Part::Text), hit("found", found.text, found.back), say(" ", Part::Text), hit("here", found.here_text, found.here)],
            hues(0, ["blk", "red", "grn", "yel", "blu", "mag", "cyn", "wht"]),
            hues(8, ["blk", "red", "grn", "yel", "blu", "mag", "cyn", "wht"]),
        ];
        View::column(lines.into_iter().map(|l| View::row(l).length(Length::Fixed(18.0))).collect()).padding([8.0, 8.0, 8.0, 10.0]).fill(of(Part::Ground))
    }

    /// How strong a color of this hue is from left to right, and how bright from below.
    fn plane<I>(&self, pen: &Pen<I>) -> View<I> {
        let [hue, strong, bright] = self.maker.hand();
        let black = |alpha| [0, 0, 0, alpha];
        let hand = (strong, Some(1.0 - bright));
        pick(pen, Spot::Plane, Blend { across: vec![opaque([255; 3]), opaque(from_hsv([hue, 1.0, 1.0]))], down: vec![black(0), black(255)], hand, frame: mark(from_hsv([hue, strong, bright])) })
    }

    fn hues<I>(&self, pen: &Pen<I>) -> View<I> {
        let hue = self.maker.hand()[0];
        let pure = |hue: f64| from_hsv([hue, 1.0, 1.0]);
        // Between two of these only one part of the color changes, and evenly.
        let across = (0..=6).map(|i| opaque(pure(i as f64 * 60.0))).collect();
        pick(pen, Spot::Hue, Blend { across, down: Vec::new(), hand: (hue / 360.0, None), frame: mark(pure(hue)) })
    }
}

/// The edge lies around the place, so that the pointer picks what it is on.
fn pick<I>(pen: &Pen<I>, spot: Spot, blend: Blend) -> View<I> {
    let inner = View::blend(blend).id((pen.name)(Some(spot))).length(Length::Share(1.0));
    View::row(vec![inner]).borders(pen.edge(spot)).padding([0.0; 4])
}
