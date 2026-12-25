//! Pictures that programs send: which parts are in view, brought to the size they
//! are shown at, for both renderers alike.
//!
//! They are scaled here and not by the GPU, so that each texel falls on one pixel
//! as with everything else, and both renderers show the same.

use crate::quad::{Fill, Quad, Rect};
use ori_vt::graphics::{Area, Frame, Placement};
use std::sync::Arc;

/// A picture larger than this is kept in parts, since GPUs differ in how large a
/// texture may be, and only the parts in view are made.
const PART: u32 = 2048;
/// The most bytes of scaled pixels. A few letters can ask for a single pixel to
/// fill the screen, any number of times.
const MOST_SCALED: usize = 256 << 20;

/// What a program shows, as copied from its terminal.
#[derive(Debug, Clone)]
pub struct Shown {
    pub placement: Placement,
    pub frame: Frame,
    /// The length of a row of the frame.
    pub stride: u32,
}

impl PartialEq for Shown {
    fn eq(&self, other: &Self) -> bool {
        self.frame.serial == other.frame.serial && self.placement == other.placement
    }
}

/// Pixels to be drawn as they are: a part of a larger sheet of them.
pub struct Picture {
    pub id: u32,
    pub part: Area,
    pub stride: u32,
    pub pixels: Arc<Vec<u8>>,
}

impl Picture {
    /// Where a pixel of the part starts.
    pub fn at(&self, x: u32, y: u32) -> usize {
        ((self.part.y + y) as usize * self.stride as usize + (self.part.x + x) as usize) * 4
    }
}

/// The same frame, part of it and size give the same pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Key {
    serial: u64,
    source: Area,
    size: (u32, u32),
    part: Area,
}

/// All pictures that any terminal in the window shows.
#[derive(Default)]
pub struct Pictures {
    kept: Vec<(Key, Arc<Picture>)>,
    last: u32,
}

impl Pictures {
    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    pub fn get(&self, id: u32) -> Option<&Picture> {
        // The latest are at the end.
        self.kept.iter().rev().find(|(_, p)| p.id == id).map(|(_, p)| p.as_ref())
    }

    pub fn has(&self, id: u32) -> bool {
        self.get(id).is_some()
    }

    /// Forgets those that no terminal shows any longer.
    pub fn tidy(&mut self) {
        self.kept.retain(|(_, p)| Arc::strong_count(p) > 1);
    }

    fn scaled(&self) -> usize {
        self.kept.iter().filter(|(k, _)| k.size != (k.source.width, k.source.height)).map(|(_, p)| p.pixels.len()).sum()
    }

    fn take(&mut self, key: Key, frame: &Frame, stride: u32) -> Option<Arc<Picture>> {
        if let Some((_, known)) = self.kept.iter().find(|(k, _)| *k == key) {
            return Some(known.clone());
        }
        let (part, stride, pixels) = if key.size == (key.source.width, key.source.height) {
            let part = Area { x: key.source.x + key.part.x, y: key.source.y + key.part.y, ..key.part };
            (part, stride, frame.pixels.clone())
        } else {
            let length = key.part.width as usize * key.part.height as usize * 4;
            if self.scaled() + length > MOST_SCALED {
                return None;
            }
            (Area { x: 0, y: 0, ..key.part }, key.part.width, Arc::new(scale(&frame.pixels, stride, key.source, key.size, key.part)))
        };
        self.last = self.last.wrapping_add(1);
        let picture = Arc::new(Picture { id: self.last, part, stride, pixels });
        self.kept.push((key, picture.clone()));
        Some(picture)
    }

    /// The parts of a picture that is shown whole and as it is, and where each stands in it.
    pub fn sheet(&mut self, frame: &Frame, (width, height): (u32, u32)) -> Vec<((i32, i32), Arc<Picture>)> {
        let source = Area { x: 0, y: 0, width, height };
        let parts = parts((width, height)).filter_map(|part| {
            let picture = self.take(Key { serial: frame.serial, source, size: (width, height), part }, frame, width)?;
            Some(((part.x as i32, part.y as i32), picture))
        });
        parts.collect()
    }
}

/// A part of a picture and its place, in pixels from the top left of a terminal's
/// first column and of the line numbered zero.
pub struct Piece {
    pub picture: Arc<Picture>,
    pub z: i32,
    x: i64,
    y: i64,
    /// What a margin or the edge cut off is outside.
    top: i64,
    bottom: i64,
    left: i64,
    right: i64,
}

impl Piece {
    /// The quad for what is inside `clip`, with the terminal's first line at
    /// `origin`, whose number is `first`.
    pub fn quad(&self, origin: (i32, i32), first: i64, height: i32, clip: Rect) -> Option<Quad> {
        let (dx, dy) = (origin.0 as i64, origin.1 as i64 - first * height as i64);
        let (x, y) = (self.x + dx, self.y + dy);
        let part = self.picture.part;
        let (left, top) = (x.max(clip.x as i64).max(self.left + dx), y.max(clip.y as i64).max(self.top + dy));
        let right = (x + part.width as i64).min((clip.x + clip.width) as i64).min(self.right + dx);
        let bottom = (y + part.height as i64).min((clip.y + clip.height) as i64).min(self.bottom + dy);
        if left >= right || top >= bottom {
            return None;
        }
        let place = Rect { x: left as i32, y: top as i32, width: (right - left) as i32, height: (bottom - top) as i32 };
        Some(Quad::textured(place, ((left - x) as u16, (top - y) as u16), Fill::Picture, [255; 4], self.picture.id.to_le_bytes()))
    }
}

/// The parts of a picture that lie in some lines of a terminal.
pub fn pieces(shown: &Shown, cell: (i32, i32), columns: usize, lines: std::ops::Range<i64>, pictures: &mut Pictures, out: &mut Vec<Piece>) {
    let placement = &shown.placement;
    let area = placement.area((cell.0 as u16, cell.1 as u16));
    let (width, height) = (cell.0 as i64, cell.1 as i64);
    let (x, y) = (placement.left() * width + area.x as i64, placement.top() * height + area.y as i64);
    let (rows, across) = (placement.shown(), placement.across());
    let (top, bottom) = (rows.start.max(lines.start) * height, rows.end.min(lines.end) * height);
    let (left, right) = (across.start as i64 * width, across.end.min(columns) as i64 * width);
    for part in parts((area.width, area.height)) {
        let (x, y) = (x + part.x as i64, y + part.y as i64);
        if x >= right || x + part.width as i64 <= left || y >= bottom || y + part.height as i64 <= top {
            continue;
        }
        let key = Key { serial: shown.frame.serial, source: placement.source, size: (area.width, area.height), part };
        if let Some(picture) = pictures.take(key, &shown.frame, shown.stride) {
            out.push(Piece { picture, z: placement.z, x, y, top: rows.start * height, bottom: rows.end * height, left, right });
        }
    }
}

fn parts((width, height): (u32, u32)) -> impl Iterator<Item = Area> {
    let across = move |y| (0..width).step_by(PART as usize).map(move |x| Area { x, y, width: PART.min(width - x), height: PART.min(height - y) });
    (0..height).step_by(PART as usize).flat_map(across)
}

/// How a picture lies in a place: how large, how far from the top left, and whether it goes
/// on beside itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lie {
    pub size: (u32, u32),
    pub at: (i64, i64),
    pub repeats: bool,
}

/// The pixels of a place with a picture in it, and a plain ground where that ends or lets
/// something through.
pub fn lay(pixels: &[u8], own: (u32, u32), lie: Lie, (width, height): (u32, u32), ground: [u8; 3]) -> Vec<u8> {
    let whole = |(width, height)| Area { x: 0, y: 0, width, height };
    // Only what is seen of it is brought to size.
    let within = |at: i64, size: u32, room: u32| {
        let from = (-at).clamp(0, size as i64);
        (from as u32, ((room as i64 - at).clamp(from, size as i64) - from) as u32)
    };
    let ((x, across), (y, down)) = (within(lie.at.0, lie.size.0, width), within(lie.at.1, lie.size.1, height));
    let part = Area { x, y, width: across, height: down };
    let scaled = if across == 0 || down == 0 { Vec::new() } else { scale(pixels, own.0, whole(own), lie.size, part) };
    let mut out = [ground[0], ground[1], ground[2], 255].repeat(width as usize * height as usize);
    if scaled.is_empty() {
        return out;
    }
    let (left, top) = (lie.at.0.max(0) as usize, lie.at.1.max(0) as usize);
    let texels = scaled.as_chunks::<4>().0;
    for (row, line) in out.as_chunks_mut::<4>().0.chunks_mut(width as usize).enumerate().skip(top) {
        let from = if lie.repeats { (row - top) % down as usize } else { row - top };
        let Some(from) = texels.chunks(across as usize).nth(from) else { break };
        let onto = line[left..].chunks_mut(across as usize).take(if lie.repeats { usize::MAX } else { 1 });
        for (to, &[r, g, b, a]) in onto.flat_map(|run| run.iter_mut().zip(from)) {
            for (to, over) in to.iter_mut().zip([r, g, b]) {
                *to = ((over as u32 * a as u32 + *to as u32 * (255 - a as u32) + 127) / 255) as u8;
            }
        }
    }
    out
}

/// Which texels make up each pixel along one side, and how much of each: the
/// ones a pixel covers where there are more of them, else the two next to it.
fn shares(from: u32, to: u32, part: std::ops::Range<u32>) -> Vec<(usize, Vec<f32>)> {
    let ratio = from as f64 / to as f64;
    let last = from as usize - 1;
    let share = |pixel: u32| {
        if ratio > 1.0 {
            let (start, end) = (pixel as f64 * ratio, (pixel + 1) as f64 * ratio);
            let first = (start as usize).min(last);
            let texels = first..=(end.ceil() as usize - 1).clamp(first, last);
            (first, texels.map(|t| (((t + 1) as f64).min(end) - (t as f64).max(start)).max(0.0) as f32 / ratio as f32).collect())
        } else {
            let middle = ((pixel as f64 + 0.5) * ratio - 0.5).clamp(0.0, last as f64);
            let first = middle as usize;
            let second = (middle - first as f64) as f32;
            (first, if first == last { vec![1.0] } else { vec![1.0 - second, second] })
        }
    };
    part.map(share).collect()
}

/// A part of the picture at another size. Colours count by their alpha, or a
/// clear pixel's colour would show at the edge of what is next to it.
fn scale(pixels: &[u8], stride: u32, source: Area, size: (u32, u32), part: Area) -> Vec<u8> {
    let columns = shares(source.width, size.0, part.x..part.x + part.width);
    let rows = shares(source.height, size.1, part.y..part.y + part.height);
    let line = |row: usize| -> Vec<[f32; 4]> {
        let start = (source.y as usize + row) * stride as usize + source.x as usize;
        let texels = &pixels.as_chunks::<4>().0[start..start + source.width as usize];
        let sum = |(first, shares): &(usize, Vec<f32>)| {
            shares.iter().zip(&texels[*first..]).fold([0.0; 4], |sum, (share, &[r, g, b, a])| {
                let a = a as f32 * share;
                [sum[0] + r as f32 * a, sum[1] + g as f32 * a, sum[2] + b as f32 * a, sum[3] + a]
            })
        };
        columns.iter().map(sum).collect()
    };
    let mut out = Vec::with_capacity(part.width as usize * part.height as usize * 4);
    // Rows that the next pixel needs as well.
    let mut lines: Vec<(usize, Vec<[f32; 4]>)> = Vec::new();
    for (first, shares) in &rows {
        lines.retain(|(row, _)| row >= first);
        let mut sums = vec![[0f32; 4]; part.width as usize];
        for (row, share) in (*first..).zip(shares) {
            if lines.iter().all(|(r, _)| *r != row) {
                lines.push((row, line(row)));
            }
            let Some((_, line)) = lines.iter().find(|(r, _)| *r == row) else { continue };
            for (sum, texel) in sums.iter_mut().zip(line) {
                (0..4).for_each(|i| sum[i] += texel[i] * share);
            }
            // Where pixels cover many rows, none is needed twice but the last.
            if shares.len() > 2 && row + 1 < first + shares.len() {
                lines.clear();
            }
        }
        for [r, g, b, a] in sums {
            let color = |sum: f32| if a > 0.0 { (sum / a).round() as u8 } else { 0 };
            out.extend([color(r), color(g), color(b), a.round() as u8]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(width: u32, height: u32) -> Area {
        Area { x: 0, y: 0, width, height }
    }

    #[test]
    fn shares_of_every_pixel_add_up_to_one_and_stay_inside() {
        for (from, to) in [(1, 9), (7, 3), (3, 7), (100, 99), (10_000, 1), (5, 5)] {
            for (first, shares) in shares(from, to, 0..to) {
                assert!((shares.iter().sum::<f32>() - 1.0).abs() < 1e-3, "{from} to {to}");
                assert!(first + shares.len() <= from as usize);
            }
        }
    }

    #[test]
    fn a_plain_picture_stays_plain_at_any_size() {
        let pixels = [10, 200, 30, 128].repeat(35);
        for size in [(1, 1), (3, 2), (14, 10), (50, 9)] {
            let scaled = scale(&pixels, 7, whole(7, 5), size, whole(size.0, size.1));
            assert!(scaled.chunks(4).all(|p| p == [10, 200, 30, 128]), "{size:?}");
        }
    }

    #[test]
    fn half_the_size_is_the_mean_and_clear_pixels_give_no_colour() {
        let pixels = [[0, 0, 0, 255], [100, 100, 100, 255], [255, 0, 0, 255], [0, 255, 0, 0]].concat();
        assert_eq!(scale(&pixels, 4, whole(4, 1), (2, 1), whole(2, 1)), [50, 50, 50, 255, 255, 0, 0, 128]);
    }

    #[test]
    fn parts_join_without_a_seam() {
        let pixels: Vec<u8> = (0..9 * 9 * 4).map(|i| if i % 4 == 3 { 255 } else { (i * 7 % 256) as u8 }).collect();
        for size in [(20, 20), (4, 4)] {
            let all = scale(&pixels, 9, whole(9, 9), size, whole(size.0, size.1));
            let half = size.1 / 2;
            let lower = scale(&pixels, 9, whole(9, 9), size, Area { x: 0, y: half, width: size.0, height: size.1 - half });
            assert_eq!(all[(size.0 * half * 4) as usize..], lower);
        }
    }

    #[test]
    fn text_written_over_a_picture_leaves_the_parts_around_it() {
        let size = ori_vt::grid::Size { rows: 4, columns: 10 };
        let mut terminal = ori_vt::Terminal::new(size, 0);
        terminal.resize(size, (10, 20));
        terminal.advance(b"\x1bP9;1q\"1;1;40;40!40~-!40~-!40~-!40~-!40~-!40~-!40N\x1b\\\x1b[1;2Hab");
        let (mut pictures, mut out) = (Pictures::default(), Vec::new());
        for (placement, image) in terminal.graphics().visible(0..4) {
            let shown = Shown { placement: placement.clone(), frame: image.frame().clone(), stride: image.width };
            pieces(&shown, (10, 20), 10, 0..4, &mut pictures, &mut out);
        }
        let clip = Rect { x: 0, y: 0, width: 100, height: 80 };
        let mut places: Vec<_> = out.iter().filter_map(|p| p.quad((0, 0), 0, 20, clip)).map(|q| (q.y, q.x, q.width, q.height, q.u, q.v)).collect();
        places.sort_unstable();
        assert_eq!(places, [(0, 0, 10, 20, 0, 0), (0, 30, 10, 20, 30, 0), (20, 0, 40, 20, 0, 20)]);
        // All of them are of one picture, sent once.
        assert_eq!(pictures.kept.len(), 1);
    }

    #[test]
    fn a_picture_lies_where_it_is_put_and_its_ground_is_plain() {
        let pixels = [[1, 1, 1, 255], [2, 2, 2, 255], [3, 3, 3, 255], [4, 4, 4, 0]].concat();
        let lay = |size, at, repeats, place| -> Vec<u8> {
            let out = lay(&pixels, (2, 2), Lie { size, at, repeats }, place, [9, 9, 9]);
            assert!(out.iter().skip(3).step_by(4).all(|a| *a == 255));
            out.iter().step_by(4).copied().collect()
        };
        assert_eq!(lay((2, 2), (1, 1), false, (4, 4)), [9, 9, 9, 9, 9, 1, 2, 9, 9, 3, 9, 9, 9, 9, 9, 9]);
        assert_eq!(lay((2, 2), (0, 0), true, (5, 3)), [1, 2, 1, 2, 1, 3, 9, 3, 9, 3, 1, 2, 1, 2, 1]);
        assert_eq!(lay((2, 2), (-1, 0), false, (1, 2)), [2, 9]);
        assert_eq!(lay((2, 2), (-1, -1), true, (1, 1)), [9]);
        // Out of view, and very long.
        assert_eq!(lay((2, 2), (5, 0), false, (2, 1)), [9, 9]);
        assert_eq!(lay((4_000_000, 2), (-1_000_000, 0), false, (2, 1)), [1, 1]);
    }

    #[test]
    fn a_large_sheet_is_in_parts_that_are_made_once() {
        let mut pictures = Pictures::default();
        let size = (PART + 3, 2);
        let frame = Frame::new(vec![7; (size.0 * size.1 * 4) as usize]);
        let first = pictures.sheet(&frame, size);
        assert_eq!(first.iter().map(|(at, p)| (*at, p.part.width)).collect::<Vec<_>>(), [((0, 0), PART), ((PART as i32, 0), 3)]);
        let again = pictures.sheet(&frame, size);
        assert!(first.iter().zip(&again).all(|(a, b)| a.1.id == b.1.id));
        drop((first, again));
        pictures.tidy();
        assert!(pictures.is_empty());
    }

    #[test]
    fn what_is_scaled_is_bounded() {
        let mut pictures = Pictures::default();
        let mut out = Vec::new();
        for id in 0..200u32 {
            let mut placement = Placement::new(1, 0, (0, 0), whole(1, 1));
            placement.cells = (400 + id, 400 + id);
            let shown = Shown { placement, frame: Frame::new(vec![255; 4]), stride: 1 };
            // Placed by hand, it knows no rows to be seen in.
            pieces(&Shown { placement: shown.placement.measured((10, 20)), ..shown }, (10, 20), 400, 0..200, &mut pictures, &mut out);
        }
        assert!(pictures.scaled() <= MOST_SCALED && pictures.scaled() > MOST_SCALED / 2);
        out.clear();
        pictures.tidy();
        assert!(pictures.is_empty());
    }
}
