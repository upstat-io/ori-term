//! DEC's soft fonts, DECDLD: two fonts of up to 96 characters, each a small field of dots.
//!
//! A font says for which screen it was made, and not always how large its characters are.
//! Then their size is that of the terminal it seems to be made for, by the rules of Windows
//! Terminal, so that a font that works there is drawn the same here.

use super::{Loaded, Room, Shape};
use std::sync::Arc;

/// The largest field that is taken. DEC's own end at 10 x 16, and those of the VT382 at 12 x 30.
const WIDEST: usize = 16;
const HIGHEST: usize = 32;
const CHARACTERS: usize = 96;
const FONTS: usize = 2;
/// A font that uses every dot, with a line break after each row of them, is a third of this.
const LONGEST: usize = 64 << 10;

/// The dots of a character, which fill its cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Dots {
    pub width: u8,
    /// From the top. The highest bit is the dot on the left.
    pub rows: Box<[u16]>,
}

impl Dots {
    pub(super) fn told(&self) -> String {
        let rows: Vec<_> = self.rows.iter().map(|row| format!("{row:x}")).collect();
        format!("{};{}", self.width, rows.join(","))
    }

    pub(super) fn from_told(text: &str) -> Option<Self> {
        let (width, rows) = text.split_once(';')?;
        let width = width.parse().ok().filter(|w| (1..=WIDEST).contains(&(*w as usize)))?;
        let rows = rows.split(',').take(HIGHEST + 1).map(|row| u16::from_str_radix(row, 16).ok()).collect::<Option<Box<[_]>>>()?;
        (rows.len() <= HIGHEST).then_some(Self { width, rows })
    }
}

/// One of the soft fonts, for a slot of the character sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoftSet(u8);

impl SoftSet {
    pub fn number(self) -> u8 {
        self.0
    }

    pub fn numbered(number: u8) -> Option<Self> {
        (usize::from(number) < FONTS).then_some(Self(number))
    }
}

/// What a font is. Characters are only added to one for which all of this is the same.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Kind {
    /// The bytes that name it, the final one lowest.
    name: u32,
    wide: bool,
    matrix: u16,
    height: u16,
    screen: u16,
    full: bool,
}

/// The size of the cells that a font was made for, and how many columns its letters use of
/// them, in the middle.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Size {
    width: usize,
    height: usize,
    text: usize,
}

type Bits = [u16; HIGHEST];

/// What a sequence brings.
pub(super) struct Load {
    slot: Option<usize>,
    /// Whether what was there goes first.
    anew: bool,
    kind: Kind,
    /// The place of each, and its dots from the left.
    patterns: Vec<(usize, Bits)>,
    /// The dots that any of them uses.
    used: (usize, usize),
}

#[derive(Debug)]
struct Font {
    kind: Kind,
    size: Size,
    characters: [Option<Arc<Loaded>>; CHARACTERS],
}

#[derive(Debug, Default)]
pub(super) struct Fonts {
    fonts: [Option<Box<Font>>; FONTS],
    last: usize,
}

fn name(before: &[u8], end: u8) -> Option<u32> {
    let good = before.len() <= 2 && before.iter().all(|b| (b' '..=b'/').contains(b)) && (b'0'..=b'~').contains(&end);
    good.then(|| before.iter().chain([&end]).fold(0, |all, &b| all << 8 | u32::from(b)))
}

impl Load {
    /// Nothing at all for what DEC's terminals would refuse.
    pub fn read(params: &[Option<u16>], body: &[u8]) -> Option<Self> {
        if body.len() > LONGEST {
            return None;
        }
        let get = |n: usize| params.get(n).copied().flatten();
        let number = |n: usize| get(n).unwrap_or(0);
        let slot = match number(0) {
            0 => None,
            n => Some(n as usize - 1).filter(|n| *n < FONTS),
        };
        if number(0) > 0 && slot.is_none() {
            return None;
        }
        let anew = match number(2) {
            0 | 2 => true,
            1 => false,
            _ => return None,
        };
        let (matrix, screen, height) = (number(3), number(4).max(1), number(6));
        let full = match number(5) {
            0 | 1 => false,
            2 => true,
            _ => return None,
        };
        let wide = match number(7) {
            0 => false,
            1 => true,
            _ => return None,
        };
        if !matches!(screen, 1 | 2 | 11 | 12 | 21 | 22) || usize::from(height) > HIGHEST {
            return None;
        }
        match matrix {
            // The cells of the VT220 are for letters, but for the narrow one of the VT240.
            2 | 4 if full => return None,
            3 if full && screen % 10 != 2 => return None,
            1 => return None,
            n if usize::from(n) > WIDEST => return None,
            _ => {}
        }
        let end = body.iter().position(|b| (b'0'..=b'~').contains(b))?;
        let before: Vec<u8> = body[..end].iter().copied().filter(|b| *b >= b' ').collect();
        let kind = Kind { name: name(&before, body[end])?, wide, matrix, height, screen, full };
        let mut out = Self { slot, anew, kind, patterns: Vec::new(), used: (0, 0) };
        let first = get(1).map_or(usize::from(!wide), usize::from);
        let data = &body[end + 1..];
        if data.iter().any(|b| matches!(b, b'?'..=b'~' | b'/' | b';')) {
            for (place, pattern) in (first..CHARACTERS).zip(data.split(|b| *b == b';')) {
                let bits = out.pattern(pattern);
                // A set of 94 has neither a first nor a last.
                if wide || (1..CHARACTERS - 1).contains(&place) {
                    out.patterns.push((place, bits));
                }
            }
        }
        Some(out)
    }

    fn pattern(&mut self, text: &[u8]) -> Bits {
        let mut bits = [0; HIGHEST];
        for (line, sixels) in text.split(|b| *b == b'/').enumerate() {
            let mut column = 0;
            for value in sixels.iter().filter(|b| (b'?'..=b'~').contains(b)).map(|b| b - b'?') {
                for row in (0..6).filter(|row| value >> row & 1 == 1) {
                    if let Some(bits) = bits.get_mut(line * 6 + row).filter(|_| column < WIDEST) {
                        *bits |= 0x8000 >> column;
                    }
                }
                column += 1;
            }
            self.used = (self.used.0.max(column), self.used.1.max(line * 6 + 6));
        }
        bits
    }

    fn size(&self) -> Size {
        let Kind { matrix, height, screen, full, .. } = self.kind;
        let narrow = screen % 10 == 2;
        let of = |width, height, text| Size { width, height, text: if text == 0 { width } else { width.min(text) } };
        if (2..=4).contains(&matrix) {
            return if narrow && matrix < 4 { of(6, 10, 0) } else { of(10, 10, 8) };
        }
        let (width, height) = (usize::from(matrix), usize::from(height));
        if width > 0 && height > 0 && full {
            return of(width, height, 0);
        }
        let text = if full { 0 } else { width };
        if screen > 2 {
            return of(if narrow { 6 } else { 10 }, if screen > 20 { 8 } else { 10 }, text);
        }
        let fits = |most: (usize, usize)| {
            // What is drawn comes in rows of six dots, so its height may end past the cell.
            let high = if height > 0 { height <= most.1 } else { self.used.1 <= most.1.next_multiple_of(6) };
            high && if width > 0 { width <= most.0 } else { self.used.0 <= most.0 }
        };
        let unsaid = width == 0 && height == 0;
        // The VT220 and VT240, VT320, VT420 and VT500s, VT340, VT382.
        let (oldest, others) = if narrow {
            ((6, of(6, 10, 0)), [(9, 12), (6, 16), (6, 20), (7, 30)])
        } else {
            ((8, of(10, 10, 8)), [(15, 12), (10, 16), (10, 20), (12, 30)])
        };
        if unsaid && fits((oldest.0, 10)) {
            return oldest.1;
        }
        let (width, height) = others.into_iter().find(|most| fits(*most)).unwrap_or((WIDEST, HIGHEST));
        of(width, height, text)
    }
}

impl Size {
    /// The dots of a pattern as they lie in the cell.
    fn place(self, bits: &Bits) -> Dots {
        let kept = !(0xffff_u32 >> self.text) as u16;
        let rows = bits[..self.height].iter().map(|row| (row & kept) >> ((self.width - self.text) / 2)).collect();
        Dots { width: self.width as u8, rows }
    }
}

impl Fonts {
    /// Whether anything changed. One that finds no room changes nothing.
    pub fn load(&mut self, load: Load, room: &Room) -> bool {
        // Without a number it goes to the font that it adds to or replaces, or an empty one.
        let slot = load.slot.unwrap_or_else(|| {
            let same = |f: &Option<Box<Font>>| f.as_ref().is_some_and(|f| (f.kind.name, f.kind.wide) == (load.kind.name, load.kind.wide));
            self.fonts.iter().position(same).or_else(|| self.fonts.iter().position(Option::is_none)).unwrap_or(0)
        });
        let old = self.fonts[slot].as_deref().filter(|old| old.kind == load.kind);
        let kept = old.filter(|_| !load.anew);
        let size = kept.map_or_else(|| load.size(), |old| old.size);
        let mut characters = kept.map_or([const { None }; CHARACTERS], |old| old.characters.clone());
        for (place, bits) in &load.patterns {
            let shape = Shape::Dots(size.place(bits));
            let same = old.and_then(|old| old.characters[*place].as_ref()).filter(|l| l.shape == shape);
            let Some(loaded) = same.cloned().or_else(|| room.take(shape, false)) else { return false };
            characters[*place] = Some(loaded);
        }
        let any = characters.iter().any(Option::is_some);
        self.fonts[slot] = any.then(|| Box::new(Font { kind: load.kind, size, characters }));
        self.last = slot;
        true
    }

    pub fn named(&self, before: &[u8], end: u8, wide: bool) -> Option<SoftSet> {
        let name = name(before, end)?;
        let is = |slot: &usize| self.fonts[*slot].as_ref().is_some_and(|f| (f.kind.name, f.kind.wide) == (name, wide));
        [self.last, 1 - self.last].into_iter().find(is).map(|slot| SoftSet(slot as u8))
    }

    pub fn at(&self, set: SoftSet, byte: u8) -> Option<&Arc<Loaded>> {
        let font = self.fonts.get(usize::from(set.0))?.as_ref()?;
        font.characters.get(usize::from(byte).checked_sub(0x20)?)?.as_ref()
    }

    pub fn told(&self, number: &mut impl FnMut(&Arc<Loaded>) -> usize) -> Vec<usize> {
        let mut out = vec![self.last];
        for font in &self.fonts {
            let Some(font) = font else {
                out.push(0);
                continue;
            };
            let (kind, size) = (font.kind, font.size);
            out.extend([1, kind.name as usize, kind.wide.into(), kind.matrix.into(), kind.height.into(), kind.screen.into(), kind.full.into()]);
            out.extend([size.width, size.height, size.text]);
            out.extend(font.characters.iter().map(|c| c.as_ref().map_or(0, |c| number(c) + 1)));
        }
        out
    }

    pub fn from_told(numbers: &mut impl Iterator<Item = Option<usize>>, loaded: &impl Fn(usize) -> Option<Arc<Loaded>>) -> Option<Self> {
        let mut next = || numbers.next().flatten();
        let mut out = Self { fonts: Default::default(), last: next().filter(|n| *n < FONTS)? };
        for slot in &mut out.fonts {
            if next()? == 0 {
                continue;
            }
            let kind = Kind { name: next()?.try_into().ok()?, wide: next()? == 1, matrix: next()?.try_into().ok()?, height: next()?.try_into().ok()?, screen: next()?.try_into().ok()?, full: next()? == 1 };
            let size = Size { width: next()?, height: next()?, text: next()? };
            if !(1..=WIDEST).contains(&size.width) || !(1..=HIGHEST).contains(&size.height) || !(1..=size.width).contains(&size.text) {
                return None;
            }
            let mut characters = [const { None }; CHARACTERS];
            for character in &mut characters {
                if let Some(number) = next()?.checked_sub(1) {
                    *character = Some(loaded(number).filter(|l| matches!(l.shape, Shape::Dots(_)))?);
                }
            }
            *slot = Some(Box::new(Font { kind, size, characters }));
        }
        Some(out)
    }
}
