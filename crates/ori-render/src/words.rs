//! The words that were shaped, kept for as long as they come again.

use ori_font::{Font, Glyph, Recent, Style};
use std::sync::Arc;

/// The most bytes of the words that are new, and again of those before them. A page of text
/// takes about a tenth of this. Lines of one long word, no two alike, come by the thousand
/// when a program prints encoded data, and would otherwise fill memory with what never
/// comes again.
const MOST: usize = 1 << 20;
/// What was shaped, besides its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A part of a line of the terminal, whose glyphs follow the text.
    Word { style: Style, leftwards: bool },
    /// A whole line, whose glyphs stand as they are seen.
    Line { font: Font, style: Style },
}

impl Kind {
    const COUNT: usize = 16;

    fn index(self) -> usize {
        match self {
            Self::Word { style, leftwards } => style.index() + 4 * leftwards as usize,
            Self::Line { font, style } => 8 + style.index() + 4 * font as usize,
        }
    }
}

#[derive(Default)]
pub struct Words(Recent<Arc<[Glyph]>, { Kind::COUNT }, MOST>);

impl Words {
    pub fn get(&mut self, text: &str, kind: Kind) -> Option<Arc<[Glyph]>> {
        self.0.get(kind.index(), text, |glyphs| size_of_val(&**glyphs))
    }

    pub fn insert(&mut self, text: &str, kind: Kind, glyphs: Arc<[Glyph]>) {
        let size = size_of_val(&*glyphs);
        self.0.keep(kind.index(), text.into(), glyphs, size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_font::FaceId;

    fn glyphs(count: usize) -> Arc<[Glyph]> {
        vec![Glyph { face: FaceId(0), id: 1, cluster: 0, x: 0.0, y: 0.0, advance: 0.6 }; count].into()
    }

    #[test]
    fn what_is_asked_for_stays_while_words_that_never_come_again_go() {
        let (mut words, kind) = (Words::default(), Kind::Word { style: Style::default(), leftwards: false });
        words.insert("prompt", kind, glyphs(6));
        for n in 0..100_000 {
            words.insert(&format!("{n:076}"), kind, glyphs(76));
            assert!(words.get("prompt", kind).is_some(), "{n}");
            assert!(words.0.size().1 <= 2 * MOST);
        }
        let held = words.0.size().0;
        assert!(held < 2 * MOST / (76 * size_of::<Glyph>()), "{held}");
        assert!(words.get(&format!("{:076}", 0), kind).is_none());
    }

    #[test]
    fn each_kind_has_words_of_its_own() {
        let words = Style::ALL.into_iter().flat_map(|style| [false, true].map(|leftwards| Kind::Word { style, leftwards }));
        let lines = Style::ALL.into_iter().flat_map(|style| [Font::Mono, Font::Interface].map(|font| Kind::Line { font, style }));
        let kinds: Vec<_> = words.chain(lines).collect();
        let mut kept = Words::default();
        for (count, kind) in kinds.iter().enumerate() {
            assert!(kept.get("a", *kind).is_none(), "{kind:?}");
            kept.insert("a", *kind, glyphs(count));
        }
        assert!(kinds.iter().enumerate().all(|(count, kind)| kept.get("a", *kind).is_some_and(|g| g.len() == count)));
        assert_eq!(kinds.len(), Kind::COUNT);
    }
}
