//! The same quads drawn on the processor: for the first frames, while the
//! graphics driver starts, and for machines without a usable GPU. The pixels are
//! those the GPU would make with colours blended as they are stored.

use crate::capture::Shot;
use crate::quad::{Fill, Quad, Rect};
use crate::text::Text;
use std::collections::VecDeque;
use std::ops::Range;

/// `share` parts of 255 of one value over another.
fn mix(over: u8, under: u32, share: u32) -> u32 {
    (over as u32 * share + under * (255 - share) + 127) / 255
}

/// A number for what went before and three more. Each is mixed in before the next comes, or a
/// change in one could undo that in another, and old pixels would stay.
fn joined(before: u64, words: [u64; 3]) -> u64 {
    words.into_iter().fold(before, |mark, word| {
        let wide = u128::from(mark ^ word ^ 0x9E37_79B9_7F4A_7C15) * 0xBF58_476D_1CE4_E5B9;
        (wide as u64 ^ (wide >> 64) as u64).rotate_left(23)
    })
}

/// What each band of rows in a picture is made of, in one number each, to tell those that
/// changed. A band is a line of text, so text that scrolls is found again in another band.
#[derive(Debug, Clone)]
pub struct Bands {
    size: (u32, u32),
    /// Where the first line of text begins, and how tall each is.
    lines: (usize, usize),
    marks: Vec<u64>,
}

impl Bands {
    /// `round` differs where the same quads may stand for other pixels.
    pub fn of(size: (u32, u32), (top, height): (i32, i32), quads: &[Quad], round: u64) -> Self {
        let height = height.max(8) as usize;
        let lines = (top.max(0) as usize % height, height);
        let mut marks = vec![round; (size.1 as usize).saturating_sub(lines.0).div_ceil(height) + 1];
        // Most lie whole in the band of the one before. To find it takes longer than the rest.
        let (mut near, mut top, mut end) = (0, 0, 0);
        for quad in quads {
            let (from, to) = (quad.y as i64, quad.y as i64 + quad.height as i64);
            if from >= top && to <= end && from < to {
                let v = if quad.fill == Fill::Solid as u32 { 0 } else { quad.v };
                marks[near] = joined(marks[near], bytemuck::cast(Quad { y: (from - top) as i16, v, ..*quad }));
                continue;
            }
            let band = |y: i64| (y + (height - lines.0) as i64).max(0) as usize / height;
            // What is above and below the quad in a band, and which of its rows are there: the
            // same for text that moved, and for every band that is all inside a plain ground.
            for (at, mark) in marks.iter_mut().enumerate().take(band(to - 1) + 1).skip(band(from)) {
                let begins = (at * height) as i64 - (height - lines.0) as i64;
                let (skipped, above) = ((begins - from).max(0), (from - begins).max(0));
                let rows = (to - from - skipped).min(height as i64 - above);
                let cut = Quad { y: above as i16, height: rows as u16, v: quad.v.wrapping_add(skipped as u16), ..*quad };
                let cut = if quad.fill == Fill::Solid as u32 { Quad { v: 0, ..cut } } else { cut };
                *mark = joined(*mark, bytemuck::cast(cut));
            }
            near = band(from).min(marks.len() - 1);
            top = (near * height) as i64 - (height - lines.0) as i64;
            end = top + height as i64;
        }
        Self { size, lines, marks }
    }

    fn rows(&self, bands: Range<usize>) -> Range<usize> {
        let row = |band: usize| (band * self.lines.1).saturating_sub(self.lines.1 - self.lines.0).min(self.size.1 as usize);
        row(bands.start)..row(bands.end)
    }

    fn alike(&self, other: &Self) -> bool {
        (self.size, self.lines, self.marks.len()) == (other.size, other.lines, other.marks.len())
    }

    /// The rows in which this differs from another picture, from the top down.
    pub fn unlike<'a>(&'a self, other: &'a Self) -> impl Iterator<Item = Range<usize>> + 'a {
        let all = !self.alike(other);
        let mut at = 0;
        std::iter::from_fn(move || {
            let new = |i: usize| all || self.marks[i] != other.marks[i];
            let first = (at..self.marks.len()).find(|i| new(*i))?;
            at = (first..self.marks.len()).find(|i| !new(*i)).unwrap_or(self.marks.len());
            Some(self.rows(first..at))
        }).filter(|rows| !rows.is_empty())
    }

    /// Moves what a picture has already to where this wants it, if many of its lines only went
    /// up or down, and says what the picture is made of then.
    pub fn reuse(&self, mut held: Self, pixels: &mut [u32]) -> Self {
        if !self.alike(&held) {
            return held;
        }
        let new: Vec<_> = (0..self.marks.len()).filter(|&i| self.marks[i] != held.marks[i]).collect();
        // Empty lines are alike wherever they are, so it is the line that is there once that tells.
        let once = |mark: u64| {
            let mut found = (0..held.marks.len()).filter(|&i| held.marks[i] == mark);
            found.next().filter(|_| found.next().is_none())
        };
        let Some((to, from)) = new.iter().find_map(|&to| Some((to, once(self.marks[to])?))) else { return held };
        let fits = |i: usize| (i + from).checked_sub(to).and_then(|old| held.marks.get(old)) == Some(&self.marks[i]);
        let first = (0..to).rev().take_while(|&i| fits(i)).last().unwrap_or(to);
        let end = (to..self.marks.len()).take_while(|&i| fits(i)).last().map_or(to, |i| i + 1);
        // The first and the last band may be cut off by the window.
        let cut = |i: usize| self.rows(i..i + 1).len() < self.lines.1;
        let (first, end) = (first + usize::from(cut(first) || cut(first + from - to)), end - usize::from(end > first && (cut(end - 1) || cut(end - 1 + from - to))));
        if end < first + 4 {
            return held;
        }
        let (rows, target) = (self.rows(first + from - to..end + from - to), self.rows(first..end).start);
        let width = self.size.0 as usize;
        pixels.copy_within(rows.start * width..rows.end * width, target * width);
        held.marks.copy_within(first + from - to..end + from - to, first);
        held
    }
}

/// How many pictures ago the oldest was that a buffer may still hold. Desktops keep two or three
/// buffers in turn.
const KEPT: usize = 3;

/// What the last pictures were made of, for a buffer that still holds one of them.
#[derive(Debug, Default)]
pub struct Past {
    /// The last one first.
    shown: VecDeque<Bands>,
}

impl Past {
    /// Draws what is new in a buffer that holds the picture shown `age` pictures ago, or all of it
    /// with an age of 0 or one that nobody remembers. The buffer then holds the whole picture.
    pub fn draw(&mut self, pixels: &mut [u32], age: u8, now: Bands, text: &Text, quads: &[Quad]) {
        let held = (age as usize).checked_sub(1).and_then(|at| self.shown.get(at)).filter(|held| held.alike(&now));
        let width = now.size.0 as usize;
        match held {
            None => draw(pixels, now.size, text, quads),
            Some(held) => {
                let held = now.reuse(held.clone(), pixels);
                now.unlike(&held).for_each(|rows| draw_rows(&mut pixels[rows.start * width..rows.end * width], now.size, rows, text, quads));
            }
        }
        self.shown.truncate(KEPT - 1);
        self.shown.push_front(now);
    }

    /// For when it was not shown after all, or nobody knows what the buffers hold.
    pub fn forget(&mut self) {
        self.shown.clear();
    }
}

/// Draws over what `pixels` holds, row by row: `0x00RRGGBB` for each.
pub fn draw(pixels: &mut [u32], (width, height): (u32, u32), text: &Text, quads: &[Quad]) {
    draw_rows(pixels, (width, height), 0..height as usize, text, quads);
}

/// The same for some of the rows, which are all that `pixels` holds.
fn draw_rows(pixels: &mut [u32], (width, _): (u32, u32), rows: Range<usize>, text: &Text, quads: &[Quad]) {
    let whole = Rect { x: 0, y: rows.start as i32, width: width as i32, height: rows.len() as i32 };
    let (masks, colors) = text.sheets();
    let pictures = text.pictures();
    for quad in quads.iter().filter_map(|q| q.placed(0, 0, whole)) {
        let [r, g, b, alpha] = quad.color;
        let solid = u32::from_be_bytes([0, r, g, b]);
        let picture = if quad.fill == Fill::Picture as u32 { pictures.get(u32::from_le_bytes(quad.under)) } else { None };
        for y in 0..quad.height as usize {
            let start = (quad.y as usize - rows.start + y) * width as usize + quad.x as usize;
            let row = &mut pixels[start..start + quad.width as usize];
            if quad.fill == Fill::Solid as u32 && alpha == 255 {
                row.fill(solid);
                continue;
            }
            let (from, line) = (quad.u as usize, quad.v as usize + y);
            let wide = row.len();
            let image = |&[r, g, b, a]: &[u8; 4]| ([r, g, b], [a; 3]);
            if quad.fill == Fill::Mask as u32 {
                blend(row, masks.row(from, line, wide).iter().map(|&m| ([r, g, b], [m; 3])), alpha);
            } else if quad.fill == Fill::Subpixel as u32 {
                blend(row, colors.row(from, line, wide).as_chunks().0.iter().map(|&[r2, g2, b2, _]| ([r, g, b], [r2, g2, b2])), alpha);
            } else if quad.fill == Fill::Image as u32 {
                blend(row, colors.row(from, line, wide).as_chunks().0.iter().map(image), alpha);
            } else if quad.fill == Fill::Picture as u32 {
                let Some(picture) = picture else { break };
                let start = picture.at(from as u32, line as u32);
                blend(row, picture.pixels[start..start + wide * 4].as_chunks().0.iter().map(image), alpha);
            } else {
                blend(row, std::iter::repeat_n(([r, g, b], [255; 3]), wide), alpha);
            }
        }
    }
}

/// Puts a row of colours over what is there, each with the share it has of red, green and blue.
/// Every kind of fill has a loop of its own so, and none asks at each pixel which one it is.
#[inline(always)]
fn blend(row: &mut [u32], texels: impl Iterator<Item = ([u8; 3], [u8; 3])>, alpha: u8) {
    for (pixel, ([r, g, b], shares)) in row.iter_mut().zip(texels) {
        if shares == [0; 3] {
            continue;
        }
        let [_, r0, g0, b0] = pixel.to_be_bytes().map(u32::from);
        let share = |s: u8| (s as u32 * alpha as u32 + 127) / 255;
        *pixel = mix(r, r0, share(shares[0])) << 16 | mix(g, g0, share(shares[1])) << 8 | mix(b, b0, share(shares[2]));
    }
}

/// A picture of quads that cover all of it.
pub fn capture((width, height): (u32, u32), text: &Text, quads: &[Quad]) -> Shot {
    let mut pixels = vec![0; (width * height) as usize];
    draw(&mut pixels, (width, height), text, quads);
    let pixels = pixels.into_iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]).collect();
    Shot { width, height, pixels }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_bits_of_a_quad_undo_each_other() {
        let words = [0x0028_0011_0003_0140, 0x0000_0001_0040_0200, 0xFF00_0000_FFCC_BBAA];
        let whole = joined(7, words);
        for one in 0..192 {
            for two in 0..192 {
                let mut other = words;
                other[one / 64] ^= 1 << (one % 64);
                other[two / 64] ^= 1 << (two % 64);
                assert_eq!(joined(7, other) == whole, one == two, "{one} and {two}");
            }
        }
    }
}
