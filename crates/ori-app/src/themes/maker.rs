//! A theme while it is being made: its light and its dark half, the colour that is being
//! picked, and every step back. It knows nothing of windows or files.

use ori_theme::color::{Rgb, contrast, from_hsv, hsv};
use ori_theme::{Scheme, Shade, derive};
use ori_vt::palette::legible;

/// A colour of a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Text,
    Ground,
    Cursor,
    CursorText,
    Selection,
    SelectionText,
    Palette(u8),
    /// Of the window around the panes, by its name in the file.
    Chrome(&'static str),
}

/// What it has to be told apart from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Against {
    Part(Part),
    Nothing,
}

/// All there are, in the order they are shown: the colour, its id, what it is called and what it lies on.
const PARTS: &[(Part, &str, &str, Against)] = {
    use Against::{Nothing, Part as On};
    use Part::*;
    &[
        (Text, "text", "Text", On(Ground)),
        (Ground, "background", "Background", On(Text)),
        (Cursor, "cursor", "Cursor", On(Ground)),
        (CursorText, "cursor-text", "Cursor text", On(Cursor)),
        (Selection, "selection", "Selection background", On(SelectionText)),
        (SelectionText, "selection-text", "Selection text", On(Selection)),
        (Palette(0), "black", "Black", On(Ground)),
        (Palette(1), "red", "Red", On(Ground)),
        (Palette(2), "green", "Green", On(Ground)),
        (Palette(3), "yellow", "Yellow", On(Ground)),
        (Palette(4), "blue", "Blue", On(Ground)),
        (Palette(5), "magenta", "Magenta", On(Ground)),
        (Palette(6), "cyan", "Cyan", On(Ground)),
        (Palette(7), "white", "White", On(Ground)),
        (Palette(8), "bright-black", "Bright black", On(Ground)),
        (Palette(9), "bright-red", "Bright red", On(Ground)),
        (Palette(10), "bright-green", "Bright green", On(Ground)),
        (Palette(11), "bright-yellow", "Bright yellow", On(Ground)),
        (Palette(12), "bright-blue", "Bright blue", On(Ground)),
        (Palette(13), "bright-magenta", "Bright magenta", On(Ground)),
        (Palette(14), "bright-cyan", "Bright cyan", On(Ground)),
        (Palette(15), "bright-white", "Bright white", On(Ground)),
        (Chrome("base"), "chrome-base", "Active tab background", On(Chrome("text"))),
        (Chrome("surface"), "chrome-surface", "Bar & menu background", On(Chrome("text"))),
        (Chrome("hover"), "chrome-hover", "Hover background", On(Chrome("text"))),
        (Chrome("border"), "chrome-border", "Border", Nothing),
        (Chrome("border_strong"), "chrome-border-strong", "Strong border", Nothing),
        (Chrome("text"), "chrome-text", "App text", On(Chrome("surface"))),
        (Chrome("text_muted"), "chrome-text-muted", "Dim app text", On(Chrome("surface"))),
        (Chrome("text_bright"), "chrome-text-bright", "Bright app text", On(Chrome("surface"))),
        (Chrome("accent"), "chrome-accent", "Accent", On(Chrome("surface"))),
        (Chrome("danger"), "chrome-danger", "Error and danger", On(Chrome("surface"))),
    ]
};

impl Part {
    pub fn all() -> impl Iterator<Item = Self> {
        PARTS.iter().map(|p| p.0)
    }

    pub fn id(self) -> &'static str {
        PARTS.iter().find(|p| p.0 == self).map_or("", |p| p.1)
    }

    pub fn title(self) -> &'static str {
        PARTS.iter().find(|p| p.0 == self).map_or("", |p| p.2)
    }

    pub fn named(id: &str) -> Option<Self> {
        PARTS.iter().find(|p| p.1 == id).map(|p| p.0)
    }

    /// The colour as it counts, set or not.
    pub fn of(self, scheme: &Scheme) -> Rgb {
        match self {
            Self::Text => scheme.foreground,
            Self::Ground => scheme.background,
            Self::Cursor => scheme.cursor,
            Self::CursorText => scheme.cursor_text.unwrap_or(scheme.background),
            Self::Selection => scheme.selection_background,
            Self::SelectionText => scheme.selection_foreground.unwrap_or(scheme.foreground),
            Self::Palette(i) => scheme.palette[i as usize & 15],
            Self::Chrome(name) => derive(scheme).named().into_iter().find(|c| c.0 == name).map_or(scheme.background, |c| *c.1),
        }
    }

    /// Whether it follows from others until it is set.
    pub fn follows(self) -> bool {
        matches!(self, Self::CursorText | Self::SelectionText | Self::Chrome(_))
    }

    pub fn is_set(self, scheme: &Scheme) -> bool {
        match self {
            Self::CursorText => scheme.cursor_text.is_some(),
            Self::SelectionText => scheme.selection_foreground.is_some(),
            Self::Chrome(name) => scheme.chrome.contains_key(name),
            _ => true,
        }
    }

    /// Nothing has it follow the others again, if it can.
    fn put(self, scheme: &mut Scheme, color: Option<Rgb>) {
        let slot = match self {
            Self::CursorText => return scheme.cursor_text = color,
            Self::SelectionText => return scheme.selection_foreground = color,
            Self::Chrome(name) => {
                match color {
                    Some(color) => scheme.chrome.insert(name.into(), color),
                    None => scheme.chrome.remove(name),
                };
                return;
            }
            Self::Text => &mut scheme.foreground,
            Self::Ground => &mut scheme.background,
            Self::Cursor => &mut scheme.cursor,
            Self::Selection => &mut scheme.selection_background,
            Self::Palette(i) => &mut scheme.palette[i as usize & 15],
        };
        *slot = color.unwrap_or(*slot);
    }

    /// The colour that it is as long as it has none of its own.
    pub fn leader(self) -> Option<&'static str> {
        match self {
            Self::CursorText => Some(Self::Ground.title()),
            Self::SelectionText => Some(Self::Text.title()),
            Self::Chrome(_) => Some("the color scheme"),
            _ => None,
        }
    }

    /// The nearest colour that reads well on what this one lies on, if it does not.
    pub fn better(self, scheme: &Scheme) -> Option<Rgb> {
        let Against::Part(other) = PARTS.iter().find(|p| p.0 == self)?.3 else { return None };
        let ([r, g, b], back) = (self.of(scheme), other.of(scheme));
        // From the very same colour there is no way that is the nearest.
        let from = if [r, g, b] == back { [r, g, b ^ 1] } else { [r, g, b] };
        (contrast([r, g, b], back) < WELL).then(|| legible(from, back, WELL))
    }

    /// How well it can be told from what it lies on, from 1 to 21, if that matters.
    pub fn contrast(self, scheme: &Scheme) -> Option<f64> {
        match PARTS.iter().find(|p| p.0 == self)?.3 {
            Against::Part(other) => Some(contrast(self.of(scheme), other.of(scheme))),
            Against::Nothing => None,
        }
    }
}

/// What WCAG 2 asks of text.
pub const WELL: f64 = 4.5;

/// How many of them stand in each row: those of the text, the palette and the interface.
pub const ROWS: [usize; 5] = [6, 8, 8, 5, 5];

/// Steps back that are kept. A scheme is under a kilobyte.
const MOST_STEPS: usize = 200;

/// The dark half and the light one, of which one may be missing.
type Halves = [Option<Scheme>; 2];

fn side(shade: Shade) -> usize {
    usize::from(shade == Shade::Light)
}

pub struct Maker {
    halves: Halves,
    shade: Shade,
    pub part: Part,
    /// Where the hand is in the picker. A grey or black forgets its hue otherwise.
    hand: [f64; 3],
    back: Vec<(Halves, Shade)>,
    forth: Vec<(Halves, Shade)>,
    /// The colour that is being pulled, which is one step until it is let go.
    pulled: Option<Part>,
    saved: Halves,
}

impl Maker {
    pub fn new(scheme: Scheme, other: Option<Scheme>) -> Self {
        let shade = scheme.shade;
        let mut halves = [None, None];
        halves[side(shade)] = Some(scheme);
        if let Some(other) = other.filter(|o| o.shade != shade) {
            let at = side(other.shade);
            halves[at] = Some(other);
        }
        let mut new = Self { saved: halves.clone(), halves, shade, part: Part::Ground, hand: [0.0; 3], back: Vec::new(), forth: Vec::new(), pulled: None };
        new.choose(Part::Text);
        new
    }

    /// The half that is worked on. It is always there.
    pub fn scheme(&self) -> &Scheme {
        self.halves[side(self.shade)].as_ref().or(self.halves.iter().flatten().next()).expect("a theme has a half")
    }

    pub fn halves(&self) -> impl Iterator<Item = &Scheme> {
        self.halves.iter().flatten()
    }

    pub fn has(&self, shade: Shade) -> bool {
        self.halves[side(shade)].is_some()
    }

    pub fn changed(&self) -> bool {
        self.halves != self.saved
    }

    pub fn hand(&self) -> [f64; 3] {
        self.hand
    }

    pub fn choose(&mut self, part: Part) {
        self.part = part;
        self.pulled = None;
        self.follow();
    }

    /// The hand goes to where the colour is, and keeps what a grey does not say.
    fn follow(&mut self) {
        let color = self.part.of(self.scheme());
        if from_hsv(self.hand) == color {
            return;
        }
        let [hue, strong, bright] = hsv(color);
        self.hand = [if strong == 0.0 { self.hand[0] } else { hue }, if bright == 0.0 { self.hand[1] } else { strong }, bright];
    }

    fn step(&mut self) {
        if self.back.len() == MOST_STEPS {
            self.back.remove(0);
        }
        self.back.push((self.halves.clone(), self.shade));
        self.forth.clear();
    }

    fn put(&mut self, color: Option<Rgb>) {
        let part = self.part;
        if let Some(scheme) = &mut self.halves[side(self.shade)] {
            part.put(scheme, color);
        }
    }

    /// A colour that was typed or pasted.
    pub fn set(&mut self, color: Rgb) {
        self.pulled = None;
        if self.part.is_set(self.scheme()) && self.part.of(self.scheme()) == color {
            return;
        }
        self.step();
        self.put(Some(color));
        self.follow();
    }

    /// The hand moves in the picker. All of it until `let_go` is one step.
    pub fn pull(&mut self, hand: [f64; 3]) {
        if self.pulled != Some(self.part) {
            self.step();
            self.pulled = Some(self.part);
        }
        self.hand = [hand[0].clamp(0.0, 360.0), hand[1].clamp(0.0, 1.0), hand[2].clamp(0.0, 1.0)];
        self.put(Some(from_hsv(self.hand)));
    }

    pub fn let_go(&mut self) {
        self.pulled = None;
    }

    /// Has the colour follow from the others again.
    pub fn free(&mut self) {
        if self.part.follows() && self.part.is_set(self.scheme()) {
            self.step();
            self.put(None);
            self.follow();
        }
    }

    /// Goes to a half. One that is missing begins with the colours of the other, whose text
    /// and ground change places.
    pub fn turn(&mut self, shade: Shade) {
        if !self.has(shade) {
            let mut new = self.scheme().clone();
            self.step();
            new.shade = shade;
            std::mem::swap(&mut new.foreground, &mut new.background);
            new.chrome.clear();
            new.cursor_text = None;
            self.halves[side(shade)] = Some(new);
        }
        self.shade = shade;
        self.choose(self.part);
    }

    pub fn can(&self) -> (bool, bool) {
        (!self.back.is_empty(), !self.forth.is_empty())
    }

    pub fn undo(&mut self) -> bool {
        self.travel(true)
    }

    pub fn redo(&mut self) -> bool {
        self.travel(false)
    }

    fn travel(&mut self, back: bool) -> bool {
        let (from, to) = if back { (&mut self.back, &mut self.forth) } else { (&mut self.forth, &mut self.back) };
        let Some((halves, shade)) = from.pop() else { return false };
        to.push((std::mem::replace(&mut self.halves, halves), std::mem::replace(&mut self.shade, shade)));
        self.choose(self.part);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{BUILT_IN_NAME, built_in};

    fn maker() -> Maker {
        Maker::new(built_in(BUILT_IN_NAME).unwrap(), None)
    }

    #[test]
    fn every_color_can_be_set_and_taken_back() {
        let mut m = maker();
        for part in Part::all() {
            assert_eq!(Part::named(part.id()), Some(part));
            let before = m.scheme().clone();
            m.choose(part);
            m.set([1, 200, 90]);
            assert_eq!(part.of(m.scheme()), [1, 200, 90], "{}", part.id());
            assert!(m.changed() && m.undo() && *m.scheme() == before && !m.changed(), "{}", part.id());
            assert!(m.redo() && part.of(m.scheme()) == [1, 200, 90] && m.undo());
        }
        assert_eq!(Part::all().count(), ROWS.iter().sum::<usize>());
    }

    #[test]
    fn a_color_that_is_pulled_is_one_step() {
        let mut m = maker();
        let before = m.scheme().foreground;
        for i in 0..50 {
            m.pull([200.0, i as f64 / 50.0, 0.8]);
        }
        m.let_go();
        m.pull([10.0, 1.0, 1.0]);
        assert!(m.undo() && m.undo());
        assert_eq!((m.scheme().foreground, m.can().0), (before, false));
    }

    #[test]
    fn a_grey_and_a_black_keep_the_hue_that_was_picked() {
        let mut m = maker();
        m.pull([200.0, 0.7, 0.5]);
        m.pull([200.0, 0.0, 0.5]);
        assert_eq!(m.hand()[0], 200.0);
        m.set([0, 0, 0]);
        assert_eq!(m.hand()[0], 200.0);
        m.set([255, 0, 0]);
        assert_eq!(m.hand(), [0.0, 1.0, 1.0]);
    }

    #[test]
    fn the_interface_follows_until_it_is_set_and_again_when_freed() {
        let mut m = maker();
        let part = Part::Chrome("accent");
        m.choose(part);
        m.free();
        let follows = part.of(m.scheme());
        m.set([250, 10, 10]);
        assert!(part.is_set(m.scheme()));
        m.free();
        assert!(!part.is_set(m.scheme()) && part.of(m.scheme()) == follows);
    }

    #[test]
    fn the_other_half_begins_from_this_one() {
        let mut m = maker();
        let ground = m.scheme().background;
        m.turn(Shade::Light);
        assert_eq!((m.scheme().shade, m.scheme().foreground, m.halves().count()), (Shade::Light, ground, 2));
        m.set([9, 9, 9]);
        m.turn(Shade::Dark);
        assert_eq!(m.scheme().background, ground);
        assert!(m.undo() && m.undo() && m.halves().count() == 1 && m.scheme().shade == Shade::Dark);
    }

    #[test]
    fn contrast_is_told_where_it_matters() {
        let m = maker();
        assert!(Part::Text.contrast(m.scheme()).unwrap() > 7.0);
        assert_eq!(Part::Chrome("border").contrast(m.scheme()), None);
        assert_eq!((Part::Text.better(m.scheme()), Part::Chrome("border").better(m.scheme())), (None, None));
        for color in [[0, 0, 0], [80, 20, 20], m.scheme().background] {
            let mut scheme = m.scheme().clone();
            Part::Palette(1).put(&mut scheme, Some(color));
            let better = Part::Palette(1).better(&scheme).unwrap();
            assert!(contrast(better, scheme.background) >= WELL, "{better:?}");
        }
    }
}
