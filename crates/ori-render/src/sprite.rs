//! Characters drawn to fit the cell instead of taken from a font, so that
//! lines and blocks meet their neighbours with no gap at any size.

use canvas::{band, corner, digit, share};
use std::f32::consts::TAU;

mod canvas;
mod graph;
mod large;
mod legacy;
mod lines;
#[cfg(test)]
mod tests;

pub use canvas::Canvas;

/// Cells of a 2 by 4 grid, one bit each in reading order. U+1CD00 to U+1CDE5.
const OCTANTS: &[u8; 460] = b"\
04060708090b0c0d0e1011121315161718191a1b1c1d1e1f2021222324252627292a2b2c2d2e2f30\
3132333435363738393a3b3c3d3e4142434445464748494a4b4c4d4e4f51525354565758595b5c5d\
5e606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f81828384858687\
88898a8b8c8d8e8f909192939495969798999a9b9c9d9e9fa1a2a3a4a6a7a8a9abacadaeb0b1b2b3\
b4b5b6b7b8b9babbbcbdbebfc1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdc\
dddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff1f2f3f4f6f7f8f9fbfdfe";

/// Quarters in reading order, U+2596 to U+259F.
const QUADRANTS: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];

/// Whether `draw` has a picture for a character.
pub const fn covers(c: char) -> bool {
    matches!(c as u32,
        0x2500..=0x259f | 0x25e2..=0x25e5 | 0x2800..=0x28ff | 0xe0b0..=0xe0bf | 0xe0d2 | 0xe0d4
        | 0xee00..=0xee0b | 0xf5d0..=0xf60d | 0x1cc1b..=0x1cc47 | 0x1cd00..=0x1cde5 | 0x1ce09..=0x1ceaf
        | 0x1fb00..=0x1fb92 | 0x1fb94..=0x1fbaf | 0x1fbce..=0x1fbf9)
}

/// `light` is the thickness of a light line.
pub fn draw(c: char, width: i32, height: i32, light: i32) -> Option<Canvas> {
    if !covers(c) {
        return None;
    }
    let mut canvas = Canvas::new(width, height);
    let code = c as u32;
    match code {
        0x2500..=0x257f => lines::line(&mut canvas, (code - 0x2500) as usize, light),
        0x2580..=0x259f => block(&mut canvas, code),
        0x25e2..=0x25e5 => corner(&mut canvas, [3, 2, 0, 1][(code - 0x25e2) as usize], 255),
        0x2800..=0x28ff => braille(&mut canvas, code as u8),
        0xe0b0..=0xe0d4 => powerline(&mut canvas, code, light as f32),
        0x1cd00..=0x1cde5 => {
            let at = (code - 0x1cd00) as usize * 2;
            canvas.parts(2, 4, (digit(OCTANTS[at]) * 16 + digit(OCTANTS[at + 1])) as u8);
        }
        0xee00..=0xee05 => graph::progress(&mut canvas, (code - 0xee00) as usize, light),
        0xee06..=0xee0b => graph::turning(&mut canvas, (code - 0xee06) as usize, light as f32),
        0xf5d1 => canvas.rect(band(width, light), [0, height], 255),
        0xf5d2..=0xf5d5 => graph::fading(&mut canvas, (code - 0xf5d2) as usize, light),
        0xf5d6..=0xf5ed => graph::branch(&mut canvas, (code - 0xf5d6) as usize, light),
        0xf5ee..=0xf60d => graph::commit(&mut canvas, (code - 0xf5ee) as usize, light),
        0x1cc1f | 0x1cc20 => legacy::twofold(&mut canvas, (code - 0x1cc1f) as usize, light as f32),
        0x1cc21..=0x1cc2f => legacy::separated(&mut canvas, 2, code - 0x1cc20),
        0x1cc30..=0x1cc3f => legacy::circle(&mut canvas, (code - 0x1cc30) as usize, light as f32),
        0x1cc40..=0x1cc47 => legacy::fill(&mut canvas, (code - 0x1cc40) as usize, light),
        0x1ce09 | 0x1ce0a => legacy::twofold(&mut canvas, (code - 0x1ce07) as usize, light as f32),
        0x1ce0b | 0x1ce0c => legacy::ellipse(&mut canvas, ((0x1ce0c - code) as f32, 0.5), (0.4, 0.125), light as f32),
        0x1ce1a..=0x1ce50 => large::piece(&mut canvas, (code - 0x1ce1a) as usize),
        0x1ce51..=0x1ce8f => legacy::separated(&mut canvas, 3, code - 0x1ce50),
        0x1ce90..=0x1ce9f => {
            let (x, y) = ((code & 3) as i32, (code >> 2 & 3) as i32);
            canvas.eighths([x * 2, x * 2 + 2], [y * 2, y * 2 + 2], 255);
        }
        0x1cea0..=0x1ceaf => legacy::at_edge(&mut canvas, (code & 0xf) as usize),
        0x1fbf0..=0x1fbf9 => legacy::segments(&mut canvas, (code & 0xf) as usize, light),
        _ if lines::joins(code) => lines::joined(&mut canvas, code, light),
        0x1fb00..=0x1fb3b => {
            // The empty, left, right and full patterns have older characters.
            let bits = code - 0x1fb00 + 1;
            let bits = bits + (bits >= 21) as u32;
            canvas.parts(2, 3, (bits + (bits >= 42) as u32) as u8);
        }
        0x1fb3c..=0x1fb67 => legacy::wedge(&mut canvas, (code - 0x1fb3c) as usize),
        0x1fba0..=0x1fbae => legacy::diagonal(&mut canvas, (code - 0x1fba0) as usize, light),
        0x1fbd0..=0x1fbdf => legacy::diagonal(&mut canvas, (code - 0x1fbd0) as usize + 15, light),
        _ => legacy::legacy(&mut canvas, code, light as f32),
    }
    Some(canvas)
}

fn block(canvas: &mut Canvas, code: u32) {
    let n = (code & 0xf) as i32;
    match code {
        0x2580 => canvas.eighths([0, 8], [0, 4], 255),
        0x2581..=0x2588 => canvas.eighths([0, 8], [8 - n, 8], 255),
        0x2589..=0x258f => canvas.eighths([0, 16 - n], [0, 8], 255),
        0x2590 => canvas.eighths([4, 8], [0, 8], 255),
        0x2591..=0x2593 => canvas.eighths([0, 8], [0, 8], 64 * n as u8),
        0x2594 => canvas.eighths([0, 8], [0, 1], 255),
        0x2595 => canvas.eighths([7, 8], [0, 8], 255),
        _ => canvas.parts(2, 2, QUADRANTS[(code - 0x2596) as usize]),
    }
}

fn braille(canvas: &mut Canvas, bits: u8) {
    /// The bit of each dot, in reading order.
    const ORDER: [u8; 8] = [0, 3, 1, 4, 2, 5, 6, 7];
    let (w, h) = (canvas.width, canvas.height);
    let dot = (w / 4).min(h / 8).max(1);
    for (i, _) in ORDER.iter().enumerate().filter(|(_, bit)| bits >> **bit & 1 == 1) {
        let (column, row) = (i as i32 % 2, i as i32 / 2);
        let (x, y) = (share(w, column * 2 + 1, 4) - dot / 2, share(h, row * 2 + 1, 8) - dot / 2);
        canvas.rect([x, x + dot], [y, y + dot], 255);
    }
}

fn powerline(canvas: &mut Canvas, code: u32, light: f32) {
    let (w, h) = (canvas.width as f32, canvas.height as f32);
    match code {
        0xe0b0 => canvas.area(255, |x, y| x / w + (y / h * 2.0 - 1.0).abs() <= 1.0),
        0xe0b2 => canvas.area(255, |x, y| 1.0 - x / w + (y / h * 2.0 - 1.0).abs() <= 1.0),
        0xe0b1 | 0xe0b3 => {
            let (base, tip) = if code == 0xe0b1 { (0.0, w) } else { (w, 0.0) };
            canvas.stroke((base, 0.0), (tip, h / 2.0), light);
            canvas.stroke((tip, h / 2.0), (base, h), light);
        }
        0xe0b4..=0xe0b7 => {
            let left = code >= 0xe0b6;
            let within = move |x: f32, y: f32, inset: f32| {
                let x = if left { w - x } else { x };
                (x / (w - inset)).powi(2) + ((y - h / 2.0) / (h / 2.0 - inset)).powi(2) <= 1.0
            };
            let outline = code % 2 == 1;
            canvas.area(255, |x, y| within(x, y, 0.0) && !(outline && within(x, y, light)));
        }
        0xe0b8 => corner(canvas, 2, 255),
        0xe0ba => corner(canvas, 3, 255),
        0xe0bc => corner(canvas, 0, 255),
        0xe0be => corner(canvas, 1, 255),
        0xe0b9 | 0xe0bf => canvas.stroke((0.0, 0.0), (w, h), light),
        0xe0bb | 0xe0bd => canvas.stroke((w, 0.0), (0.0, h), light),
        // Two trapezoids with a line's width between them.
        _ => canvas.area(255, |x, y| {
            let x = if code == 0xe0d2 { x } else { w - x };
            let middle = (y - h / 2.0).abs();
            middle >= light / 2.0 && x <= w / 2.0 + middle / h * w
        }),
    }
}

/// A line around the cell that touches all of its sides.
pub fn ring(width: i32, height: i32, light: i32) -> Canvas {
    let mut canvas = Canvas::new(width, height);
    legacy::ellipse(&mut canvas, (0.5, 0.5), (0.5, 0.5), light as f32);
    canvas
}

/// Underlines with a pattern. Each repeats within the cell, so a run of cells
/// shows one unbroken line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pattern {
    Curly,
    Dotted,
    Dashed,
}

/// How tall a patterned underline is.
pub fn pattern_height(pattern: Pattern, light: i32) -> i32 {
    if pattern == Pattern::Curly { light * 3 + 1 } else { light }
}

pub fn underline(pattern: Pattern, width: i32, light: i32) -> Canvas {
    let mut canvas = Canvas::new(width, pattern_height(pattern, light));
    let (w, h, thick) = (width as f32, canvas.height as f32, light as f32);
    match pattern {
        Pattern::Curly => canvas.area(255, |x, y| {
            let swing = (h - thick) / 2.0;
            let (sin, cos) = (x / w * TAU).sin_cos();
            // Dividing by the slope keeps the line equally thick throughout.
            let slope = cos * swing * TAU / w;
            (y - h / 2.0 - sin * swing).abs() <= thick / 2.0 * slope.hypot(1.0)
        }),
        Pattern::Dotted => {
            let count = (width / (light * 2)).max(1);
            for i in 0..count {
                let left = share(width, i, count);
                canvas.rect([left, left + light], [0, light], 255);
            }
        }
        Pattern::Dashed => {
            canvas.rect([0, share(width, 1, 4)], [0, light], 255);
            canvas.rect([share(width, 3, 4), width], [0, light], 255);
        }
    }
    canvas
}
