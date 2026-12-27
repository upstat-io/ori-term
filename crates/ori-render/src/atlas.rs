//! Many small images packed into one texture.

use crate::quad::Rect;
use etagere::{BucketedAtlasAllocator, size2};

/// The pixels are kept here and only copied to the GPU, so growing needs no
/// help from it, and a lost device costs nothing.
pub struct Atlas {
    space: BucketedAtlasAllocator,
    pixels: Vec<u8>,
    side: u32,
    /// The side it begins with.
    least: u32,
    limit: u32,
    depth: usize,
    dirty: Option<(u32, u32)>,
}

/// The longest side while there is a choice. It holds some 16 thousand letters of up to 18 by 20
/// pixels, or 3800 of twice that. Without it every image ever shown would stay, here and on the
/// GPU. The packer also has only so many bins, and a program that prints all of Unicode uses
/// them up: from there on a larger side brings no more room, and it would double for nothing
/// until the GPU takes no more, which is 268 MB of each.
const USUAL: u32 = 2048;

impl Atlas {
    /// `depth` is the number of bytes in a pixel.
    pub fn new(side: u32, limit: u32, depth: usize) -> Self {
        let side = side.min(limit);
        Self {
            space: BucketedAtlasAllocator::new(size2(side as i32, side as i32)),
            pixels: vec![0; (side * side) as usize * depth],
            side,
            least: side,
            limit,
            depth,
            dirty: Some((0, side)),
        }
    }

    /// How long a side may grow. Never below what it is.
    pub fn set_limit(&mut self, limit: u32) {
        self.limit = limit.max(self.side);
    }

    pub fn side(&self) -> u32 {
        self.side
    }

    /// The bytes of one pixel.
    pub fn at(&self, x: usize, y: usize) -> &[u8] {
        self.row(x, y, 1)
    }

    /// The bytes of so many pixels beside each other.
    pub fn row(&self, x: usize, y: usize, wide: usize) -> &[u8] {
        let start = (y * self.side as usize + x) * self.depth;
        &self.pixels[start..start + wide * self.depth]
    }

    /// Stores an image and says where. `None` means there is no room left. With `need` it grows
    /// beyond what is usual, as far as the GPU goes.
    pub fn insert(&mut self, width: u32, height: u32, data: &[u8], need: bool) -> Option<(u16, u16)> {
        let limit = if need { self.limit } else { self.limit.min(USUAL) };
        let place = loop {
            if let Some(found) = self.space.allocate(size2(width as i32, height as i32)) {
                break found.rectangle.min;
            }
            if self.side * 2 > limit {
                return None;
            }
            self.grow();
        };
        let (x, y) = (place.x as usize, place.y as usize);
        let (row, stride) = (width as usize * self.depth, self.side as usize * self.depth);
        for (i, line) in data.chunks_exact(row).enumerate() {
            let at = (y + i) * stride + x * self.depth;
            self.pixels[at..at + row].copy_from_slice(line);
        }
        let (top, bottom) = self.dirty.unwrap_or((u32::MAX, 0));
        self.dirty = Some((top.min(y as u32), bottom.max(y as u32 + height)));
        Some((x as u16, y as u16))
    }

    fn grow(&mut self) {
        let (old, new) = (self.side as usize * self.depth, self.side as usize * 2 * self.depth);
        let mut pixels = vec![0; new * self.side as usize * 2];
        for (from, to) in self.pixels.chunks_exact(old).zip(pixels.chunks_exact_mut(new)) {
            to[..old].copy_from_slice(from);
        }
        self.pixels = pixels;
        self.side *= 2;
        self.space.grow(size2(self.side as i32, self.side as i32));
        self.dirty = Some((0, self.side));
    }

    /// Empties it and gives back its memory.
    pub fn clear(&mut self) {
        *self = Self { limit: self.limit, ..Self::new(self.least, self.limit, self.depth) };
    }

    /// The full-width band changed since the last call, with its pixels.
    pub fn take_dirty(&mut self) -> Option<(Rect, &[u8])> {
        let (top, bottom) = self.dirty.take()?;
        let stride = self.side as usize * self.depth;
        let band = Rect { x: 0, y: top as i32, width: self.side as i32, height: (bottom - top) as i32 };
        Some((band, &self.pixels[top as usize * stride..bottom as usize * stride]))
    }

    /// Whether all of it is to go to the GPU, as after it was emptied.
    pub fn is_new(&self) -> bool {
        self.dirty == Some((0, self.side))
    }

    /// Everything goes to the GPU again, as after a device was lost.
    pub fn resend(&mut self) {
        self.dirty = Some((0, self.side));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_survive_growth_and_a_full_atlas_says_so() {
        let mut atlas = Atlas::new(32, 128, 1);
        let mut placed = Vec::new();
        for value in 1..=255u8 {
            let Some(at) = atlas.insert(12, 12, &[value; 144], false) else { break };
            placed.push((value, at));
        }
        assert!(atlas.side() == 128 && placed.len() > 40 && placed.len() < 255);
        let (band, pixels) = atlas.take_dirty().unwrap();
        assert_eq!(band.height, 128);
        for (value, (x, y)) in placed {
            for row in 0..12 {
                let at = (y as usize + row) * 128 + x as usize;
                assert!(pixels[at..at + 12].iter().all(|p| *p == value));
            }
        }
        assert!(atlas.take_dirty().is_none());
        atlas.clear();
        assert_eq!(atlas.side(), 32);
        assert!(atlas.insert(12, 12, &[1; 144], false).is_some());
        assert_eq!(atlas.take_dirty().unwrap().0.height, 32);
    }

    #[test]
    fn it_stays_as_small_as_is_usual_unless_more_is_needed() {
        let (mut atlas, image) = (Atlas::new(512, 8192, 1), vec![1; 500 * 500]);
        let count = (0..99).take_while(|_| atlas.insert(500, 500, &image, false).is_some()).count();
        assert!((9..99).contains(&count) && atlas.side() == USUAL, "{count} in {}", atlas.side());
        assert!(atlas.insert(500, 500, &image, true).is_some());
        assert_eq!(atlas.side(), 2 * USUAL);
    }
}
