//! Signs that programs agreed on among themselves: the graph of commits, bars that fill and
//! a ring that turns.

use super::canvas::{Canvas, band, share};
use super::lines;

const ACROSS: u8 = 1;
const DOWN: u8 = 2;
/// Curves, each from the centre line of one edge to that of the next.
const DOWN_RIGHT: u8 = 4;
const DOWN_LEFT: u8 = 8;
const UP_LEFT: u8 = 16;
const UP_RIGHT: u8 = 32;

/// What lines and curves each is made of. U+F5D6 to U+F5ED.
const BRANCHES: [u8; 24] = [
    DOWN_RIGHT,
    DOWN_LEFT,
    UP_RIGHT,
    UP_LEFT,
    DOWN | UP_RIGHT,
    DOWN | DOWN_RIGHT,
    UP_RIGHT | DOWN_RIGHT,
    DOWN | UP_LEFT,
    DOWN | DOWN_LEFT,
    UP_LEFT | DOWN_LEFT,
    ACROSS | DOWN_LEFT,
    ACROSS | DOWN_RIGHT,
    DOWN_LEFT | DOWN_RIGHT,
    ACROSS | UP_LEFT,
    ACROSS | UP_RIGHT,
    UP_LEFT | UP_RIGHT,
    DOWN | UP_LEFT | UP_RIGHT,
    DOWN | DOWN_LEFT | DOWN_RIGHT,
    ACROSS | UP_LEFT | DOWN_LEFT,
    ACROSS | UP_RIGHT | DOWN_RIGHT,
    DOWN | UP_LEFT | DOWN_RIGHT,
    DOWN | UP_RIGHT | DOWN_LEFT,
    ACROSS | UP_LEFT | DOWN_RIGHT,
    ACROSS | UP_RIGHT | DOWN_LEFT,
];

pub fn branch(canvas: &mut Canvas, index: usize, light: i32) {
    let (w, h, parts) = (canvas.width, canvas.height, BRANCHES[index]);
    if parts & ACROSS != 0 {
        canvas.rect([0, w], band(h, light), 255);
    }
    if parts & DOWN != 0 {
        canvas.rect(band(w, light), [0, h], 255);
    }
    for (curve, towards) in [(DOWN_RIGHT, (1, 1)), (DOWN_LEFT, (-1, 1)), (UP_LEFT, (-1, -1)), (UP_RIGHT, (1, -1))] {
        if parts & curve != 0 {
            lines::arc(canvas, towards, light);
        }
    }
}

/// A line that ends in ever shorter dashes: to the right, left, down, up.
pub fn fading(canvas: &mut Canvas, index: usize, light: i32) {
    const DASHES: i32 = 4;
    let (vertical, back) = (index >= 2, index % 2 == 1);
    let (along, across) = if vertical { (canvas.height, canvas.width) } else { (canvas.width, canvas.height) };
    let side = band(across, light);
    for i in 0..DASHES {
        let (from, next) = (share(along, i, DASHES), share(along, i + 1, DASHES));
        let to = from + share(next - from, DASHES - i, DASHES + 1).max(1);
        let dash = if back { [along - to, along - from] } else { [from, to] };
        if vertical { canvas.rect(side, dash, 255) } else { canvas.rect(dash, side, 255) }
    }
}

/// The lines that leave each pair of commits, one filled and one hollow: 1 up, 2 right,
/// 4 down, 8 left. U+F5EE to U+F60D.
const COMMITS: [u8; 16] = [0, 2, 8, 10, 4, 1, 5, 6, 12, 3, 9, 7, 13, 14, 11, 15];

pub fn commit(canvas: &mut Canvas, index: usize, light: i32) {
    let (w, h, arms) = (canvas.width, canvas.height, COMMITS[index / 2]);
    let (x, y) = (band(w, light), band(h, light));
    for (arm, across, down) in [(1, x, [0, y[1]]), (2, [x[0], w], y), (4, x, [y[0], h]), (8, [0, x[1]], y)] {
        if arms & arm != 0 {
            canvas.rect(across, down, 255);
        }
    }
    // About the middle of the lines, which is not always that of the cell.
    let thick = light as f32;
    let (cx, cy) = (x[0] as f32 + thick / 2.0, y[0] as f32 + thick / 2.0);
    // It ends where a pixel does, or a thin ring would be a grey one.
    let radius = (w.min(h) as f32 * 0.4 - thick / 2.0).round() + thick / 2.0;
    let away = move |x: f32, y: f32| (x - cx).hypot(y - cy);
    canvas.area(255, |x, y| away(x, y) <= radius);
    if index % 2 == 1 {
        canvas.clear(|x, y| away(x, y) < radius - thick);
    }
}

/// The left, middle and right part of a bar, empty and then filled. U+EE00 to U+EE05.
pub fn progress(canvas: &mut Canvas, index: usize, light: i32) {
    let (w, h) = (canvas.width, canvas.height);
    let (top, bottom) = (share(h, 1, 4), share(h, 3, 4));
    let end = share(w, 1, 4);
    let (left, right) = [(end, w), (0, w), (0, w - end)][index % 3];
    canvas.rect([left, right], [top, top + light], 255);
    canvas.rect([left, right], [bottom - light, bottom], 255);
    if index.is_multiple_of(3) {
        canvas.rect([left, left + light], [top, bottom], 255);
    }
    if index % 3 == 2 {
        canvas.rect([right - light, right], [top, bottom], 255);
    }
    if index >= 3 {
        let room = light * 2;
        let from = if left > 0 { left + room } else { 0 };
        let to = if right < w { right - room } else { w };
        canvas.rect([from, to], [top + room, bottom - room], 255);
    }
}

/// Where each picture of the turning ring begins and ends, in degrees with the clock from
/// the right. U+EE06 to U+EE0B.
const TURNS: [[f32; 2]; 6] = [[240.0, 300.0], [270.0, 390.0], [315.0, 465.0], [360.0, 540.0], [80.0, 220.0], [170.0, 270.0]];

pub fn turning(canvas: &mut Canvas, index: usize, light: f32) {
    let (w, h) = (canvas.width as f32, canvas.height as f32);
    let (radius, [from, to]) = ((w.min(h) * 0.4).round(), TURNS[index]);
    canvas.area(255, |x, y| {
        let (dx, dy) = (x - w / 2.0, y - h / 2.0);
        let turn = (dy.atan2(dx).to_degrees() - from).rem_euclid(360.0);
        (radius - light..=radius).contains(&dx.hypot(dy)) && turn <= to - from
    });
}
