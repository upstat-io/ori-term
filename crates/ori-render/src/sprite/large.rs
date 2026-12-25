//! Pieces of which large letters are put together.

use super::canvas::{Canvas, digit, share};

/// The outlines of each piece, as points in sixths of the width and tenths of the height.
/// Letters are strokes a third wide and a fifth high. U+1CE1A to U+1CE50.
const PIECES: [&str; 55] = [
    "2a 28 64 66 48 4a",
    "2a 24 64 66 46 4a",
    "24 44 4a 2a",
    "24 44 4a 2a/44 66 68 46",
    "24 64 66 26",
    "04 64 66 06",
    "04 64 66 46 4a 2a 26 06",
    "06 39 66 68 4a 2a 08",
    "06 4a 2a 08",
    "28 48 4a 2a",
    "04 48 4a 2a 28 06",
    "04 44 46 06",
    "24 44 4a 2a/24 26 08 06",
    "04 44 4a 2a 26 06",
    "20 40 4a 2a/24 64 66 26",
    "20 40 4a 2a",
    "20 40 62 64/66 68 4a 2a",
    "20 40 62 64",
    "66 68 4a 2a",
    "20 40 42 22",
    "20 40 42 64 66 48 4a 2a 28 55 22",
    "04 34 36 06/24 44 62 64 46 26/24 44 66 68 46 26",
    "20 40 31",
    "2a 39 4a",
    "02 66 68 04/06 62 64 08",
    "02 35 62 64 46 4a 2a 26 04",
    "04 34 62 66 36 08",
    "2a 26 62 64 46 4a",
    "20 40 4a 2a/04 44 46 06",
    "20 40 42 15 48 4a 2a 28 06 04 22",
    "20 40 04 02/06 4a 2a 08",
    "20 40 4a 2a/02 24 26 04",
    "20 40 4a 2a/04 64 66 06",
    "20 40 04 02",
    "20 40 46 26",
    "20 40 44 64 66 26",
    "20 40 42 64 66 22",
    "20 40 46 26/44 62 64 46",
    "04 24 20 40 44 64 66 06",
    "02 35 62 64 37 04",
    "20 40 62 64 31 04 02",
    "20 40 42 06 04 22",
    "20 40 46 06 04 24",
    "20 40 42 06 04 22/02 46 26 04",
    "20 40 46 26/02 24 26 04",
    "26 46 4a 2a",
    "22 42 4a 2a",
    "26 46 48 28",
    "24 44 48 28",
    "22 42 48 28",
    "20 40 48 28",
    "24 44 46 26",
    "22 42 46 26",
    "22 42 44 24",
    "20 40 44 24",
];

pub fn piece(canvas: &mut Canvas, index: usize) {
    // On whole pixels, so that straight edges stay sharp and pieces meet.
    let (w, h) = (canvas.width, canvas.height);
    let point = |p: &str| (share(w, digit(p.as_bytes()[0]), 6) as f32, share(h, digit(p.as_bytes()[1]), 10) as f32);
    for outline in PIECES[index].split('/') {
        let points: Vec<(f32, f32)> = outline.split(' ').map(point).collect();
        canvas.area(255, |x, y| {
            let mut within = false;
            for (i, a) in points.iter().enumerate() {
                let b = points[(i + 1) % points.len()];
                within ^= (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0;
            }
            within
        });
    }
}
