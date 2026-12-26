//! The one thing the GPU draws: a rectangle on whole pixels.

use bytemuck::{Pod, Zeroable};

/// Straight-alpha colour, red first.
pub type Rgba = [u8; 4];

pub const fn opaque([r, g, b]: [u8; 3]) -> Rgba {
    [r, g, b, 255]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    /// The least one that holds all of them.
    pub fn around_all(all: impl IntoIterator<Item = Rect>) -> Rect {
        let far = |r: Rect| (r.x, r.y, r.x + r.width, r.y + r.height);
        let most = all.into_iter().map(far).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
        most.map_or(Rect::default(), |(x, y, right, bottom)| Rect { x, y, width: right - x, height: bottom - y })
    }

    /// The part inside another, which may be empty.
    pub fn within(self, clip: Rect) -> Rect {
        let (x, y) = (self.x.max(clip.x), self.y.max(clip.y));
        let (right, bottom) = ((self.x + self.width).min(clip.x + clip.width), (self.y + self.height).min(clip.y + clip.height));
        Rect { x, y, width: (right - x).max(0), height: (bottom - y).max(0) }
    }

    /// What is left of it without some others, in pieces that do not overlap.
    pub fn without(self, holes: impl IntoIterator<Item = Rect>) -> Vec<Rect> {
        let mut left = vec![self];
        for hole in holes {
            left = left.into_iter().flat_map(|r| r.around(hole)).filter(|r| r.width > 0 && r.height > 0).collect();
        }
        left
    }

    /// The parts over, under, left and right of another, of which some are empty.
    fn around(self, hole: Rect) -> [Rect; 4] {
        let (right, bottom) = (self.x + self.width, self.y + self.height);
        let (from, to) = (hole.x.clamp(self.x, right), (hole.x + hole.width).clamp(self.x, right));
        let (top, end) = (hole.y.clamp(self.y, bottom), (hole.y + hole.height).clamp(self.y, bottom));
        if from >= to || top >= end {
            return [self, Rect::default(), Rect::default(), Rect::default()];
        }
        [
            Rect { height: top - self.y, ..self },
            Rect { y: end, height: bottom - end, ..self },
            Rect { y: top, height: end - top, width: from - self.x, ..self },
            Rect { x: to, y: top, width: right - to, height: end - top },
        ]
    }
}

/// What fills a quad. The shader reads the number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Fill {
    Solid = 0,
    /// Coverage from the mask atlas.
    Mask = 1,
    /// Coverage for each colour channel, from the colour atlas.
    Subpixel = 2,
    /// The image itself, from the colour atlas.
    Image = 3,
    /// A picture that a program sent, by the number in `under`.
    Picture = 4,
}

/// Texels map to pixels one to one, so nothing is ever filtered or blurred.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Quad {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub u: u16,
    pub v: u16,
    pub(crate) fill: u32,
    pub color: Rgba,
    /// What lies beneath, which gamma-correct text needs to know.
    pub under: Rgba,
}

impl Quad {
    pub fn solid(rect: Rect, color: Rgba) -> Self {
        Self::textured(rect, (0, 0), Fill::Solid, color, color)
    }

    pub fn textured(rect: Rect, (u, v): (u16, u16), fill: Fill, color: Rgba, under: Rgba) -> Self {
        Self { x: rect.x as i16, y: rect.y as i16, width: rect.width.max(0) as u16, height: rect.height.max(0) as u16, u, v, fill: fill as u32, color, under }
    }

    /// Whether nothing of what lies under it can be seen.
    pub fn is_opaque(&self) -> bool {
        self.fill == Fill::Solid as u32 && self.color[3] == 255
    }

    pub fn rect(&self) -> Rect {
        Rect { x: self.x as i32, y: self.y as i32, width: self.width as i32, height: self.height as i32 }
    }

    pub fn moved(mut self, dx: i32, dy: i32) -> Self {
        self.x = (self.x as i32 + dx) as i16;
        self.y = (self.y as i32 + dy) as i16;
        self
    }

    /// Brings what it shows closer to a ground, by so much of 255. The pixels are those that the
    /// ground would make as clear over all of them, but what is behind the window stays as it is.
    pub fn fade(&mut self, ground: [u8; 3], share: u8) {
        let part = |own: u8, to: u8| ((own as u32 * (255 - share as u32) + to as u32 * share as u32 + 127) / 255) as u8;
        if self.fill == Fill::Image as u32 || self.fill == Fill::Picture as u32 {
            self.color[3] = part(self.color[3], 0);
            return;
        }
        for (own, to) in (0..3).zip(ground) {
            self.color[own] = part(self.color[own], to);
            self.under[own] = part(self.under[own], to);
        }
    }

    /// The part inside `clip`, moved by an offset first.
    pub fn placed(mut self, dx: i32, dy: i32, clip: Rect) -> Option<Self> {
        let (x, y) = (self.x as i32 + dx, self.y as i32 + dy);
        let (left, top) = (x.max(clip.x), y.max(clip.y));
        let right = (x + self.width as i32).min(clip.x + clip.width);
        let bottom = (y + self.height as i32).min(clip.y + clip.height);
        if left >= right || top >= bottom {
            return None;
        }
        self.u += (left - x) as u16;
        self.v += (top - y) as u16;
        (self.x, self.y) = (left as i16, top as i16);
        (self.width, self.height) = ((right - left) as u16, (bottom - top) as u16);
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_around_holes_covers_each_other_pixel_once() {
        let whole = Rect { x: 2, y: 3, width: 20, height: 12 };
        let holes = [Rect { x: 4, y: 5, width: 6, height: 7 }, Rect { x: 9, y: 0, width: 5, height: 9 }, Rect { x: 18, y: 12, width: 9, height: 9 }, Rect { x: 50, y: 50, width: 5, height: 5 }];
        let inside = |r: &Rect, x: i32, y: i32| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
        let left = whole.without(holes);
        for (x, y) in (0..30).flat_map(|x| (0..30).map(move |y| (x, y))) {
            let wanted = inside(&whole, x, y) && !holes.iter().any(|h| inside(h, x, y));
            assert_eq!(left.iter().filter(|r| inside(r, x, y)).count(), wanted as usize, "{x} {y}");
        }
        assert_eq!(whole.without([]), [whole]);
        assert!(whole.without([whole]).is_empty());
    }

    #[test]
    fn clipping_keeps_texels_on_their_pixels() {
        let quad = Quad::textured(Rect { x: 0, y: 0, width: 10, height: 10 }, (100, 50), Fill::Mask, [0; 4], [0; 4]);
        let clip = Rect { x: 5, y: 5, width: 20, height: 4 };
        let cut = quad.placed(2, 3, clip).unwrap();
        assert_eq!((cut.x, cut.y, cut.width, cut.height, cut.u, cut.v), (5, 5, 7, 4, 103, 52));
        assert_eq!(quad.placed(25, 0, clip), None);
        // One that is seen whole is only moved.
        let clip = Rect { x: 5, y: 5, width: 20, height: 40 };
        assert_eq!(quad.placed(9, 8, clip), Some(quad.moved(9, 8)));
    }

    #[test]
    fn rectangles_are_held_and_cut() {
        let (a, b) = (Rect { x: -2, y: 3, width: 5, height: 4 }, Rect { x: 1, y: 1, width: 9, height: 4 });
        assert_eq!(Rect::around_all([a, b]), Rect { x: -2, y: 1, width: 12, height: 6 });
        assert_eq!(Rect::around_all([]), Rect::default());
        assert_eq!(a.within(b), Rect { x: 1, y: 3, width: 2, height: 2 });
        assert_eq!(a.within(Rect { x: 40, ..b }).width, 0);
    }
}
