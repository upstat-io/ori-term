//! The colours that cells are shown in.

use ori_vt::cell::{Cell, Color, ColorKind, Flags, Underline};
use crate::quad::{Rgba, opaque};
use ori_vt::palette::{Palette, Rgb, Slot, Style, Tint, legible};
use ori_vt::terminal::ExtraTint;

/// The colours of a terminal, and how text is to be told from what is behind it.
#[derive(Clone, PartialEq)]
pub struct Colors {
    indexed: [Rgb; 256],
    text: Rgb,
    pub back: Rgb,
    pub cursor: Rgb,
    /// The cursor has the colours of the cell that it is on, exchanged.
    cursor_follows: bool,
    /// Of the letter under a block cursor, if it is not to be that of the ground.
    cursor_text: Option<Rgb>,
    /// Of text in each style that has no colour of its own.
    styles: [Option<Rgb>; 5],
    styled: bool,
    /// Grounds that let what is behind the window through.
    clear: Vec<Tint>,
    dark: bool,
    /// DECSCNM: the whole screen has its colours swapped.
    reversed: bool,
    bold_is_bright: bool,
    contrast: f64,
}

impl Colors {
    pub fn new(palette: &Palette, reversed: bool, bold_is_bright: bool, contrast: f64) -> Self {
        let get = |slot| palette.get(slot);
        let text = get(Slot::Foreground).unwrap_or([255; 3]);
        let styles = Style::ALL.map(|style| palette.style(style));
        Self {
            indexed: std::array::from_fn(|i| get(Slot::Indexed(i as u8)).unwrap_or_default()),
            text,
            back: get(Slot::Background).unwrap_or_default(),
            cursor: get(Slot::Cursor).unwrap_or(text),
            dark: palette.is_dark(),
            cursor_follows: palette.is_dynamic(Slot::Cursor),
            cursor_text: get(Slot::CursorText),
            styles,
            styled: styles.iter().any(Option::is_some),
            clear: (1..=7).filter_map(|n| palette.tint(Slot::Clear(n))).collect(),
            reversed,
            bold_is_bright,
            contrast,
        }
    }

    /// The colours of a cell under another cursor of the program, and of that.
    pub fn extra(&self, (text, back): (ExtraTint, ExtraTint), cell: Paint) -> (Rgb, Rgb) {
        let own = |tint| match tint {
            ExtraTint::Own(color) => Some(color),
            ExtraTint::Indexed(at) => Some(self.indexed[at as usize]),
            _ => None,
        };
        match (text, back) {
            (_, ExtraTint::Swapped) => (cell.back, cell.text),
            (ExtraTint::Swapped, _) => (cell.back, own(back).unwrap_or(self.cursor)),
            _ => {
                let same = self.under_cursor(cell);
                (own(text).unwrap_or(same.0), own(back).unwrap_or(same.1))
            }
        }
    }

    /// The colours of the letter under a block cursor, and of the cursor.
    pub fn under_cursor(&self, cell: Paint) -> (Rgb, Rgb) {
        if self.cursor_follows {
            (self.cursor_text.unwrap_or(cell.back), cell.text)
        } else {
            (self.cursor_text.unwrap_or(self.back), self.cursor)
        }
    }

    /// What a cell's ground is filled with.
    pub fn fill(&self, back: Rgb) -> Rgba {
        match self.clear.iter().find(|c| c.rgb == back) {
            Some(Tint { rgb: [r, g, b], opacity }) => [*r, *g, *b, *opacity],
            None => opaque(back),
        }
    }

    /// The colour that a style gives to text, in the order in which xterm decides between
    /// several. For reversed text it stands in place of the exchange.
    #[cold]
    fn style(&self, flags: Flags) -> Option<Rgb> {
        let [bold, underline, blink, reverse, italic] = self.styles;
        let of = |color: Option<Rgb>, flag| color.filter(|_| flags.has(flag));
        let underlined = underline.filter(|_| flags.underline() != Underline::None);
        of(reverse, Flags::REVERSE).or(of(blink, Flags::BLINK)).or(of(italic, Flags::ITALIC)).or(of(bold, Flags::BOLD)).or(underlined)
    }

    pub fn resolve(&self, mut color: Color, default: Rgb) -> Rgb {
        // Each cell asks twice, and what calls itself cannot be built into its caller.
        loop {
            color = match color.kind() {
                ColorKind::Default => return default,
                ColorKind::Indexed(i) => return self.indexed[i as usize],
                ColorKind::Rgb(r, g, b) => return [r, g, b],
                ColorKind::Either { light, dark } => if self.dark { dark } else { light },
            };
        }
    }

    /// What shows where no cell has a colour of its own.
    pub fn ground(&self) -> Rgb {
        if self.reversed { self.text } else { self.back }
    }

    pub fn paint(&self, cell: &Cell) -> Paint {
        let bright = self.bold_is_bright && cell.flags.has(Flags::BOLD);
        let fg = match cell.fg.kind() {
            ColorKind::Indexed(i @ 0..8) if bright => Color::indexed(i + 8),
            _ => cell.fg,
        };
        let (mut text, mut back) = (self.resolve(fg, self.text), self.resolve(cell.bg, self.back));
        let mut reverse = cell.flags.has(Flags::REVERSE);
        if self.styled {
            if cell.fg == Color::DEFAULT && let Some(color) = self.style(cell.flags) {
                text = color;
            }
            reverse &= self.styles[Style::Reverse as usize].is_none();
        }
        if reverse != self.reversed {
            (text, back) = (back, text);
        }
        if cell.flags.has(Flags::FAINT) {
            text = std::array::from_fn(|i| ((text[i] as u16 + back[i] as u16) / 2) as u8);
        }
        // Signs that make up pictures have to match what is beside them.
        if self.contrast > 1.0 && !matches!(cell.ch, '\u{2500}'..='\u{259f}' | '\u{e0b0}'..='\u{e0d7}' | '\u{1fb00}'..='\u{1fbff}') {
            text = legible(text, back, self.contrast);
        }
        Paint { text, back, under: None, alone: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    pub text: Rgb,
    pub back: Rgb,
    pub under: Option<Underline>,
    /// A block cursor is on it, and its letter joins no other.
    pub alone: bool,
}
