//! Films that came as one file. Of each frame only the part is held that it changes, as the
//! numbers of its colours, which takes a quarter of its pixels or less.

use super::Area;
use std::sync::Arc;

/// What each number of a colour stands for. Nothing is drawn for one without opacity.
pub(crate) type Inks = [[u8; 4]; 256];

/// What becomes of a frame before the next is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum After {
    Stays,
    Clears,
    /// What was there before it comes back.
    Returns,
}

#[derive(Debug)]
pub(crate) struct Part {
    /// It may reach out of the picture.
    pub at: Area,
    pub inks: Arc<Inks>,
    pub after: After,
    /// For how many milliseconds it shows.
    pub gap: u32,
    /// Where its dots begin among those of all.
    pub start: usize,
    /// Whether something is drawn for each of them, which takes less work.
    pub solid: bool,
}

#[derive(Debug)]
pub struct Film {
    parts: Vec<Part>,
    /// Of all parts, in one piece, as letting go of many takes longer.
    dots: Arc<Vec<u8>>,
    now: usize,
    /// What the frame on show has covered, if that has to come back.
    under: Vec<u8>,
    /// Where the frame before was, if somebody still looked at it as the next was due. They have
    /// let go of it when that is over, and new memory takes longer than all the drawing.
    other: Option<Arc<Vec<u8>>>,
    held: usize,
}

impl Film {
    /// The bytes that a part takes beside its dots.
    pub(crate) const PART: usize = size_of::<Part>() + size_of::<Inks>();

    /// `whole` is the bytes of all pixels, `parts` are not none, and `dots` has all of theirs.
    pub(crate) fn new(parts: Vec<Part>, dots: Vec<u8>, whole: usize) -> Self {
        let under = parts.iter().filter(|p| p.after == After::Returns).map(|p| p.at.width as usize * p.at.height as usize * 4).max();
        let held = whole + parts.len() * Self::PART + dots.len() + under.unwrap_or(0);
        Self { parts, dots: Arc::new(dots), now: 0, under: Vec::new(), other: None, held }
    }

    pub(crate) fn held(&self) -> usize {
        self.held
    }

    pub(super) fn count(&self) -> usize {
        self.parts.len()
    }

    pub(super) fn now(&self) -> usize {
        self.now
    }

    pub(super) fn gap(&self) -> u32 {
        self.parts[self.now].gap
    }

    pub(super) fn into_memory(self) -> impl Iterator<Item = Arc<Vec<u8>>> {
        std::iter::once(self.dots).chain(self.other)
    }

    /// Draws the first frame, on pixels that are clear.
    pub(crate) fn begin(&mut self, pixels: &mut [u8], width: u32) {
        self.now = 0;
        self.draw(pixels, width);
    }

    /// Goes from the frame that is on the pixels to the one after it.
    pub(super) fn next(&mut self, shown: &mut Arc<Vec<u8>>, width: u32) {
        if Arc::get_mut(shown).is_none() {
            let mut free = self.other.take().filter(|o| Arc::strong_count(o) == 1).unwrap_or_default();
            Arc::make_mut(&mut free).clone_from(shown);
            self.other = Some(std::mem::replace(shown, free));
        }
        let pixels = Arc::make_mut(shown).as_mut_slice();
        let gone = &self.parts[self.now];
        self.now = (self.now + 1) % self.parts.len();
        if self.now == 0 {
            pixels.fill(0);
        } else if gone.after != After::Stays {
            let mut under = self.under.chunks_exact(gone.at.width as usize * 4);
            for (to, _) in rows(pixels, width, gone.at) {
                match (gone.after, under.next()) {
                    (After::Returns, Some(under)) => to.copy_from_slice(&under[..to.len()]),
                    _ => to.fill(0),
                }
            }
        }
        self.draw(pixels, width);
    }

    fn draw(&mut self, pixels: &mut [u8], width: u32) {
        let Part { at, inks, after, start, solid, .. } = &self.parts[self.now];
        let line = at.width as usize;
        self.under.clear();
        if *after == After::Returns {
            self.under.resize(line * at.height as usize * 4, 0);
            rows(pixels, width, *at).zip(self.under.chunks_exact_mut(line * 4)).for_each(|((from, _), to)| to[..from.len()].copy_from_slice(from));
        }
        for (to, row) in rows(pixels, width, *at) {
            let dots = &self.dots[start + row * line..][..line];
            let to = to.as_chunks_mut::<4>().0;
            if *solid {
                to.iter_mut().zip(dots).for_each(|(to, dot)| *to = inks[*dot as usize]);
            } else {
                to.iter_mut().zip(dots).for_each(|(to, dot)| {
                    let ink = inks[*dot as usize];
                    if ink[3] != 0 {
                        *to = ink;
                    }
                });
            }
        }
    }
}

/// What of these rows is within the picture, with their numbers in the area.
fn rows(pixels: &mut [u8], width: u32, at: Area) -> impl Iterator<Item = (&mut [u8], usize)> {
    let (left, right) = (at.x.min(width) as usize * 4, at.x.saturating_add(at.width).min(width) as usize * 4);
    let lines = pixels.chunks_exact_mut(width as usize * 4).skip(at.y as usize).take(at.height as usize);
    lines.enumerate().map(move |(row, line)| (&mut line[left..right], row))
}
