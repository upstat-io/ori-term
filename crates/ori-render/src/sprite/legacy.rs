//! The mosaics, fills and shapes of old computers.

use super::canvas::{Canvas, corner, digit, share};

/// Strokes through the points of a 3 by 3 grid, numbered in reading order.
/// U+1FBA0 to U+1FBAE, then U+1FBD0 to U+1FBDF.
const DIAGONALS: [&str; 31] = [
    "13", "15", "37", "57", "137", "157", "375", "315", "13 57", "15 37", "1573", "1375", "3157", "5137", "13751", //
    "56", "23", "05", "38", "07", "18", "27", "16", "042", "248", "648", "046", "072", "238", "618", "056",
];

/// A corner, and the two points of the edge that cuts it off. Each is a column
/// in halves and a row in thirds. U+1FB3C to U+1FB67.
const WEDGES: &[u8; 44 * 7] = b"\
030213 030223 030113 030123 030013 230110 230120 230210 230220 230310 230221 \
231322 230322 231321 230321 231320 031021 030021 031022 030022 031023 030122 \
200213 200223 200113 200123 200013 000110 000120 000210 000220 000310 000221 \
001322 000322 001321 000321 001320 201021 200021 201022 200022 201023 200122 ";

pub fn wedge(canvas: &mut Canvas, index: usize) {
    let (w, h) = (canvas.width as f32, canvas.height as f32);
    let point = |i: usize| (digit(WEDGES[index * 7 + i]) as f32 * w / 2.0, digit(WEDGES[index * 7 + i + 1]) as f32 * h / 3.0);
    let (corner, a, b) = (point(0), point(2), point(4));
    let side = |x: f32, y: f32| (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
    let sign = side(corner.0, corner.1).signum();
    canvas.area(255, |x, y| side(x, y) * sign >= 0.0);
}

pub fn diagonal(canvas: &mut Canvas, index: usize, light: i32) {
    let (w, h) = (canvas.width as f32, canvas.height as f32);
    let point = |b: u8| ((digit(b) % 3) as f32 * w / 2.0, (digit(b) / 3) as f32 * h / 2.0);
    for path in DIAGONALS[index].split(' ') {
        for pair in path.as_bytes().windows(2) {
            canvas.stroke(point(pair[0]), point(pair[1]), light as f32);
        }
    }
}

pub fn legacy(canvas: &mut Canvas, code: u32, light: f32) {
    let (w, h) = (canvas.width as f32, canvas.height as f32);
    let n = code as i32 & 0xf;
    // Which of the four triangles that meet in the centre holds a point:
    // 0 left, 1 upper, 2 right, 3 lower.
    let triangle = |x: f32, y: f32| match (y / h > x / w, x / w + y / h < 1.0) {
        (true, true) => 0,
        (false, true) => 1,
        (false, false) => 2,
        (true, false) => 3,
    };
    match code {
        0x1fb68..=0x1fb6b => canvas.area(255, |x, y| triangle(x, y) != n - 8),
        0x1fb6c..=0x1fb6f => canvas.area(255, |x, y| triangle(x, y) == n - 12),
        0x1fb70..=0x1fb75 => canvas.eighths([n + 1, n + 2], [0, 8], 255),
        0x1fb76..=0x1fb7b => canvas.eighths([0, 8], [n - 5, n - 4], 255),
        0x1fb7c..=0x1fb7f => {
            canvas.eighths(if n < 14 { [0, 1] } else { [7, 8] }, [0, 8], 255);
            canvas.eighths([0, 8], if n == 13 || n == 14 { [0, 1] } else { [7, 8] }, 255);
        }
        0x1fb80 | 0x1fb81 => {
            for row in if code == 0x1fb80 { &[0, 7][..] } else { &[0, 2, 4, 7] } {
                canvas.eighths([0, 8], [*row, row + 1], 255);
            }
        }
        0x1fb82..=0x1fb86 => canvas.eighths([0, 8], [0, [2, 3, 5, 6, 7][n as usize - 2]], 255),
        0x1fb87..=0x1fb8b => canvas.eighths([8 - [2, 3, 5, 6, 7][n as usize - 7], 8], [0, 8], 255),
        0x1fb8c..=0x1fb8f => {
            let (x, y) = [([0, 4], [0, 8]), ([4, 8], [0, 8]), ([0, 8], [0, 4]), ([0, 8], [4, 8])][n as usize - 12];
            canvas.eighths(x, y, 128);
        }
        0x1fb90..=0x1fb94 => {
            canvas.eighths([0, 8], [0, 8], 128);
            match code {
                0x1fb91 => canvas.eighths([0, 8], [0, 4], 255),
                0x1fb92 => canvas.eighths([0, 8], [4, 8], 255),
                0x1fb94 => canvas.eighths([4, 8], [0, 8], 255),
                _ => {}
            }
        }
        0x1fb95 | 0x1fb96 => {
            for i in (0..32).filter(|i| (i % 4 + i / 4) % 2 == n - 5) {
                let (x, y) = (i % 4, i / 4);
                canvas.eighths([x * 2, x * 2 + 2], [y, y + 1], 255);
            }
        }
        0x1fb97 => {
            canvas.eighths([0, 8], [2, 4], 255);
            canvas.eighths([0, 8], [6, 8], 255);
        }
        0x1fb98 | 0x1fb99 => canvas.area(255, |x, y| {
            let x = if code == 0x1fb98 { w - x } else { x };
            ((x / w + y / h) * 4.0 + 0.25).rem_euclid(1.0) < 0.5
        }),
        0x1fb9a => canvas.area(255, |x, y| triangle(x, y) % 2 == 1),
        0x1fb9b => canvas.area(255, |x, y| triangle(x, y) % 2 == 0),
        0x1fb9c..=0x1fb9f => corner(canvas, [0, 1, 3, 2][n as usize - 12], 128),
        0x1fbce | 0x1fbcf => {
            let right = share(canvas.width, 0x1fbd0 - code as i32, 3);
            canvas.rect([0, right], [0, canvas.height], 255);
        }
        0x1fbe4 => canvas.eighths([2, 6], [0, 4], 255),
        0x1fbe5 => canvas.eighths([2, 6], [4, 8], 255),
        0x1fbe6 => canvas.eighths([0, 4], [2, 6], 255),
        0x1fbe7 => canvas.eighths([4, 8], [2, 6], 255),
        _ => {
            let radius = w.min(h) / 2.0;
            let (cx, cy) = match n {
                12.. => [(w, 0.0), (0.0, h), (w, h), (0.0, 0.0)][n as usize - 12],
                _ => [(w / 2.0, 0.0), (w, h / 2.0), (w / 2.0, h), (0.0, h / 2.0)][n as usize % 4],
            };
            let hole = if n < 4 { radius - light } else { 0.0 };
            canvas.area(255, |x, y| (hole..=radius).contains(&(x - cx).hypot(y - cy)));
        }
    }
}

/// Columns and rows of blocks along an edge, in eighths. U+1CEA0 to U+1CEAF.
const EDGES: &[u8; 16 * 5] = b"\
4868 2868 0668 0468 0248 0228 0206 0204 0402 0602 2802 4802 6804 6806 6828 6848 ";

pub fn at_edge(canvas: &mut Canvas, index: usize) {
    let mut at = EDGES[index * 5..].iter().map(|b| digit(*b));
    let mut next = || at.next().unwrap_or(0);
    let (x, y) = ([next(), next()], [next(), next()]);
    canvas.eighths(x, y, 255);
}

/// Parts of a grid with room around each, the same to a neighbour in the next cell.
pub fn separated(canvas: &mut Canvas, rows: i32, bits: u32) {
    let (w, h) = (canvas.width, canvas.height);
    let room = share(w, 1, 8).max(1);
    for i in (0..2 * rows).filter(|i| bits >> i & 1 == 1) {
        let (x, y) = (i % 2, i / 2);
        canvas.rect([share(w, x, 2) + room, share(w, x + 1, 2) - room], [share(h, y, rows) + room, share(h, y + 1, rows) - room], 255);
    }
}

/// A part of an ellipse whose centre and reach are given in cells.
pub fn ellipse(canvas: &mut Canvas, centre: (f32, f32), reach: (f32, f32), light: f32) {
    let (w, h) = (canvas.width as f32, canvas.height as f32);
    let (cx, cy, rx, ry) = (centre.0 * w, centre.1 * h, reach.0 * w - light / 2.0, reach.1 * h - light / 2.0);
    canvas.area(255, |x, y| {
        let (dx, dy) = ((x - cx) / rx, (y - cy) / ry);
        // Dividing by the slope keeps the line equally thick all around.
        let slope = (dx / rx).hypot(dy / ry);
        ((dx * dx + dy * dy - 1.0) / 2.0).abs() <= light / 2.0 * slope
    });
}

/// A circle over four by four cells, with one over two by two in its middle.
pub fn circle(canvas: &mut Canvas, index: usize, light: f32) {
    let (x, y) = ((index % 4) as f32, (index / 4) as f32);
    let inner = (1..=2).contains(&(index % 4)) && (1..=2).contains(&(index / 4));
    let reach = if inner { 1.0 } else { 2.0 };
    ellipse(canvas, (2.0 - x, 2.0 - y), (reach, reach), light);
}

/// Dots, one bit for each of four columns and eight rows. The second is seen in turn with
/// the first, and fills where that leaves room.
const SPECKLES: [u32; 2] = [0x2841_8214, 0x8214_2841];

pub fn fill(canvas: &mut Canvas, index: usize, light: i32) {
    let (w, h) = (canvas.width, canvas.height);
    // Lines and the room between them alike, or a small cell would be filled whole.
    let thin = |size: i32, count: i32| light.min(size / (count * 2)).max(1);
    let mut across = |count: i32| {
        let thick = thin(h, count);
        for i in 0..count {
            let y = share(h, i * 2 + 1, count * 2) - (thick + 1) / 2;
            canvas.rect([0, w], [y, y + thick], 255);
        }
    };
    match index {
        0 | 2 => across(4),
        5 => across(8),
        _ => {}
    }
    match index {
        1 | 2 | 4 => {
            let count = if index == 4 { 4 } else { 2 };
            let thick = thin(w, count);
            for i in 0..count {
                let x = share(w, i * 2 + 1, count * 2) - (thick + 1) / 2;
                canvas.rect([x, x + thick], [0, h], 255);
            }
        }
        3 => {
            let (w, h) = (w as f32, h as f32);
            let half = (light as f32 / w).min(0.25);
            let on = |at: f32| (at + half).rem_euclid(1.0) < half * 2.0;
            canvas.area(255, |x, y| on(x / w * 2.0 + y / h * 4.0) || on(x / w * 2.0 - y / h * 4.0));
        }
        6 | 7 => {
            for i in (0..32).filter(|i| SPECKLES[index - 6] >> i & 1 == 1) {
                canvas.eighths([i % 4 * 2, i % 4 * 2 + 1], [i / 4, i / 4 + 1], 255);
            }
        }
        _ => {}
    }
}

/// Two lines side by side, each through points in quarters of the cell.
/// U+1CC1F, U+1CC20, U+1CE09, U+1CE0A.
const TWOFOLD: [&str; 4] = ["03-30 14-41", "01-34 10-43", "02-20-42 04-22-44", "00-22-40 02-24-42"];

pub fn twofold(canvas: &mut Canvas, index: usize, light: f32) {
    let (w, h) = (canvas.width as f32, canvas.height as f32);
    let point = |p: &str| (digit(p.as_bytes()[0]) as f32 * w / 4.0, digit(p.as_bytes()[1]) as f32 * h / 4.0);
    for path in TWOFOLD[index].split(' ') {
        for (from, to) in path.split('-').zip(path.split('-').skip(1)) {
            canvas.stroke(point(from), point(to), light);
        }
    }
}

/// The strokes of each digit, one bit each: top, upper right, lower right, bottom, lower
/// left, upper left, middle. U+1FBF0 to U+1FBF9.
const SEGMENTS: [u8; 10] = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x27, 0x7f, 0x6f];

pub fn segments(canvas: &mut Canvas, digit: usize, light: i32) {
    let (w, h) = (canvas.width, canvas.height);
    let thick = share(w, 1, 8).max(light);
    let (left, right, top, bottom) = (share(w, 1, 8), w - share(w, 1, 8), share(h, 1, 8), h - share(h, 1, 8));
    let middle = (top + bottom - thick) / 2;
    let (flat, upper, lower) = ([left + thick, right - thick], [top + thick, middle], [middle + thick, bottom - thick]);
    let (west, east) = ([left, left + thick], [right - thick, right]);
    let strokes = [(flat, [top, top + thick]), (east, upper), (east, lower), (flat, [bottom - thick, bottom]), (west, lower), (west, upper), (flat, [middle, middle + thick])];
    for (_, (x, y)) in strokes.into_iter().enumerate().filter(|(i, _)| SEGMENTS[digit] >> i & 1 == 1) {
        canvas.rect(x, y, 255);
    }
}
