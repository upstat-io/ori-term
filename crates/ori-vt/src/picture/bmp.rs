//! BMP files that are not compressed, which is nearly all there are.

use super::Pixels;
use crate::graphics::{Fault, bytes};

/// One colour of a pixel: which bits it has.
#[derive(Clone, Copy)]
struct Mask(u32);

impl Mask {
    /// From 0 to 255, however many bits there are.
    fn of(self, pixel: u32) -> u8 {
        let most = self.0.unbounded_shr(self.0.trailing_zeros()) as u64;
        let value = (pixel & self.0).unbounded_shr(self.0.trailing_zeros()) as u64;
        if most == 0 { 0 } else { ((value * 255 + most / 2) / most) as u8 }
    }
}

pub(super) fn read(file: &[u8], most: usize) -> Result<Pixels, Fault> {
    let short = |at: usize| file.get(at..)?.first_chunk().map(|b| u16::from_le_bytes(*b) as u32);
    let long = |at: usize| file.get(at..)?.first_chunk().map(|b| u32::from_le_bytes(*b));
    let short = |at| short(at).ok_or(Fault::TooLittle);
    let long = |at| long(at).ok_or(Fault::TooLittle);
    let (start, head) = (long(10)? as usize, long(14)? as usize);
    // The oldest kind has short numbers, and three bytes for a colour.
    let old = head == 12;
    if !old && head < 40 {
        return Err(Fault::Unsupported);
    }
    let (width, height, depth, packing) = if old { (short(18)?, short(20)?, short(24)?, 0) } else { (long(18)?, long(22)?, short(28)?, long(30)?) };
    // Less than none is one that begins at the top.
    let falls = !old && (height as i32) < 0;
    let height = if falls { height.wrapping_neg() } else { height };
    let whole = bytes(width, height, most)?;
    let masks = match (packing, depth) {
        (0, 1 | 4 | 8 | 24) => [0; 4],
        (0, 16) => [0x7c00, 0x3e0, 0x1f, 0],
        (0, 32) => [0xff_0000, 0xff00, 0xff, 0],
        (3 | 6, 16 | 32) => [long(54)?, long(58)?, long(62)?, if packing == 6 || head >= 56 { long(66)? } else { 0 }],
        _ => return Err(Fault::Unsupported),
    };
    let line = (width as usize * depth as usize).div_ceil(32) * 4;
    let rows = start.checked_add(line * height as usize).and_then(|end| file.get(start..end)).ok_or(Fault::TooLittle)?;
    let (each, colors) = (if old { 3 } else { 4 }, file.get(14 + head..).unwrap_or(&[]));
    let named = |index: usize| match colors.get(index * each..index * each + 3) {
        Some(&[b, g, r]) => [r, g, b, 255],
        _ => [0, 0, 0, 255],
    };
    let named: Vec<_> = (0..if depth <= 8 { 1 << depth } else { 0 }).map(named).collect();
    let [red, green, blue, alpha] = masks.map(Mask);
    let mixed = |pixel: u32| [red.of(pixel), green.of(pixel), blue.of(pixel), if alpha.0 == 0 { 255 } else { alpha.of(pixel) }];
    let mut data = Vec::with_capacity(whole);
    for row in 0..height as usize {
        let row = if falls { row } else { height as usize - 1 - row };
        let row = &rows[row * line..][..line];
        let mut push = |pixel: [u8; 4]| data.extend_from_slice(&pixel);
        match depth {
            16 => row.as_chunks::<2>().0[..width as usize].iter().for_each(|p| push(mixed(u16::from_le_bytes(*p) as u32))),
            24 => row.as_chunks::<3>().0[..width as usize].iter().for_each(|&[b, g, r]| push([r, g, b, 255])),
            32 => row.as_chunks::<4>().0[..width as usize].iter().for_each(|p| push(mixed(u32::from_le_bytes(*p)))),
            _ => {
                let depth = depth as usize;
                let dot = |n: usize| row[n * depth / 8] as usize >> (8 - depth - n * depth % 8) & ((1 << depth) - 1);
                (0..width as usize).for_each(|n| push(named[dot(n)]));
            }
        }
    }
    // Some programs leave the opacity out and say that it is there.
    let pixels = data.as_chunks_mut::<4>().0;
    if pixels.iter().all(|p| p[3] == 0) {
        pixels.iter_mut().for_each(|p| p[3] = 255);
    }
    Ok(Pixels { width, height, data })
}
