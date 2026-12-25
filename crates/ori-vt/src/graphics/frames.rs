//! The pixels of pictures, and how they go onto each other.

use super::Area;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The pixels of one frame: four bytes each, red first, alpha not multiplied in.
#[derive(Debug, Clone)]
pub struct Frame {
    /// Never the same for other pixels, so that a renderer can keep its copy.
    pub serial: u64,
    pub pixels: Arc<Vec<u8>>,
    /// For how many milliseconds it shows in a film. Zero is not at all.
    pub(super) gap: u32,
}

impl Frame {
    pub fn new(pixels: Vec<u8>) -> Self {
        Self { serial: serial(), pixels: Arc::new(pixels), gap: 0 }
    }
}

/// Another for each call.
pub(super) fn serial() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// How pixels go onto others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    Over,
    Replace,
}

/// Both parts are of one size and inside their pictures.
pub(super) fn compose(to: &mut [u8], width: u32, target: Area, (from, from_width, source): (&[u8], u32, Area), blend: Blend) {
    let length = target.width as usize * 4;
    let start = |area: Area, width: u32, row: usize| ((area.y as usize + row) * width as usize + area.x as usize) * 4;
    for row in 0..target.height as usize {
        let (a, b) = (start(target, width, row), start(source, from_width, row));
        let (to, from) = (&mut to[a..a + length], &from[b..b + length]);
        match blend {
            Blend::Replace => to.copy_from_slice(from),
            Blend::Over => to.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0).for_each(|(to, from)| *to = over(*from, *to)),
        }
    }
}

/// One colour over another, neither with its alpha multiplied in.
pub(super) fn over(top: [u8; 4], under: [u8; 4]) -> [u8; 4] {
    match (top[3], under[3]) {
        (255, _) | (_, 0) => return top,
        (0, _) => return under,
        _ => {}
    }
    let (a, b) = (top[3] as u32 * 255, under[3] as u32 * (255 - top[3] as u32));
    let all = a + b;
    let mix = |i: usize| ((top[i] as u32 * a + under[i] as u32 * b + all / 2) / all) as u8;
    [mix(0), mix(1), mix(2), ((all + 127) / 255) as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_blend_by_their_alpha() {
        assert_eq!(over([255, 0, 0, 255], [0, 0, 255, 255]), [255, 0, 0, 255]);
        assert_eq!(over([255, 0, 0, 128], [0, 0, 255, 255]), [128, 0, 127, 255]);
        assert_eq!(over([9, 9, 9, 0], [1, 2, 3, 4]), [1, 2, 3, 4]);
    }
}
