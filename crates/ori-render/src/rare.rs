//! What hardly any program asks for: raised, lowered and black letters, the marks of ideograms,
//! and lines on the edges of cells.

use crate::line::join;
use crate::quad::{Quad, Rect, Rgba};
use crate::text::Cells;
use ori_vt::cell::Script;

/// The size of raised and lowered letters, as mintty has it.
const SMALL: f32 = 0.6;
/// Unless they are smaller than this then: capitals are 7 pixels high here, and with less the
/// strokes of a letter run into each other.
const LEAST: f32 = 10.0;

/// Those that the letters of a script are set by. Each keeps the whole of its cell to itself.
pub fn small(cells: &Cells, script: Script) -> Cells {
    let size = (cells.size * SMALL).max(LEAST).min(cells.size);
    // They move by as much less as they are less small.
    let by = |part: f32| ((cells.size - size) * part).round() as i32;
    let baseline = match script {
        // A little higher than the others at the top.
        Script::Raised => cells.baseline - by(0.8),
        // As far as there is room for what hangs below the line.
        Script::Lowered => cells.baseline + by(0.35).min(cells.height - cells.baseline - (size * 0.25).round() as i32).max(0),
    };
    Cells { size, baseline, ..*cells }
}

/// The character that Unicode has for a letter of ASCII as old German prints have it.
pub fn black(letter: char, bold: bool) -> Option<char> {
    let first = match letter {
        // These were there before the others, and so stand elsewhere.
        'C' if !bold => return Some('\u{212d}'),
        'H' if !bold => return Some('\u{210c}'),
        'I' if !bold => return Some('\u{2111}'),
        'R' if !bold => return Some('\u{211c}'),
        'Z' if !bold => return Some('\u{2128}'),
        'A'..='Z' => 'A',
        'a'..='z' => 'a',
        _ => return None,
    };
    let start = if bold { 0x1d56c } else { 0x1d504 } + if first == 'a' { 26 } else { 0 };
    char::from_u32(start + letter as u32 - first as u32)
}

/// The marks of an ideogram across its columns, by the number that the cell has for them: a line
/// below, two, a line above, two, and a dot above for stress. `bar` tells where one goes.
pub fn beside(kind: u8, cells: &Cells, bar: Rect) -> [Option<Rect>; 2] {
    let light = cells.light;
    let line = |y: i32| Some(Rect { y, height: light, ..bar });
    match kind {
        1 => [Some(Rect { y: cells.underline, height: cells.under, ..bar }), None],
        2 => {
            let (tops, height) = cells.double();
            tops.map(|y| Some(Rect { y, height, ..bar }))
        }
        3 => [line(0), None],
        4 => [line(0), line(2 * light)],
        _ => {
            let side = 2 * light;
            [Some(Rect { x: bar.x + (bar.width - side) / 2, y: 0, width: side, height: side }), None]
        }
    }
}

/// Lines on the edges of the cells of a row, each within its cell. `edges` has those of every
/// column: 1 below, 2 to the right, 4 above, 8 to the left. They keep to their columns where
/// text runs from right to left, or a frame around several rows would come apart.
pub fn rule(edges: &[u8], cells: &Cells, color: Rgba, out: &mut Vec<Quad>) {
    let Cells { width, height, light, .. } = *cells;
    let across = Rect { x: 0, y: 0, width, height: light };
    let down = Rect { x: 0, y: 0, width: light, height };
    let sides = [(1, Rect { y: height - light, ..across }), (4, across), (2, Rect { x: width - light, ..down }), (8, down)];
    for (edge, line) in sides {
        for (column, _) in edges.iter().enumerate().filter(|(_, e)| **e & edge != 0) {
            join(out, Quad::solid(Rect { x: column as i32 * width + line.x, ..line }, color));
        }
    }
}
