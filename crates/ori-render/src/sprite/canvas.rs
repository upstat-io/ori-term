//! The coverage of one cell, and the shapes that all drawn characters are made of.

/// Coverage of one cell.
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pub data: Vec<u8>,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        Self { width, height, data: vec![0; (width * height) as usize] }
    }

    pub(super) fn rect(&mut self, x: [i32; 2], y: [i32; 2], value: u8) {
        for row in y[0].max(0)..y[1].min(self.height) {
            for column in x[0].max(0)..x[1].min(self.width) {
                let pixel = &mut self.data[(row * self.width + column) as usize];
                *pixel = value.max(*pixel);
            }
        }
    }

    /// Fills the points a test accepts, smoothly.
    pub(super) fn area(&mut self, value: u8, inside: impl Fn(f32, f32) -> bool) {
        self.cover(value, &inside);
    }

    /// One for all shapes, where each would bring a copy of its own.
    fn cover(&mut self, value: u8, inside: &dyn Fn(f32, f32) -> bool) {
        const STEPS: usize = 8;
        for (i, pixel) in self.data.iter_mut().enumerate() {
            let (x, y) = ((i as i32 % self.width) as f32, (i as i32 / self.width) as f32);
            let at = |step: usize| (step as f32 + 0.5) / STEPS as f32;
            let hits = (0..STEPS * STEPS).filter(|s| inside(x + at(s % STEPS), y + at(s / STEPS))).count();
            *pixel = ((hits * value as usize / (STEPS * STEPS)) as u8).max(*pixel);
        }
    }

    pub(super) fn stroke(&mut self, from: (f32, f32), to: (f32, f32), thickness: f32) {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = dx.hypot(dy);
        // Unbounded lengthwise: the cell cuts it, so it runs into the next one.
        self.area(255, |x, y| {
            let (px, py) = (x - from.0, y - from.1);
            let along = (px * dx + py * dy) / length;
            (px * dy - py * dx).abs() / length <= thickness / 2.0 && along >= -thickness && along <= length + thickness
        });
    }

    /// Empties the points a test accepts, smoothly.
    pub(super) fn clear(&mut self, inside: impl Fn(f32, f32) -> bool) {
        let mut hole = Canvas::new(self.width, self.height);
        hole.area(255, inside);
        for (pixel, gone) in self.data.iter_mut().zip(hole.data) {
            *pixel = (*pixel).min(255 - gone);
        }
    }

    /// A grid with one bit for each part, in reading order.
    pub(super) fn parts(&mut self, columns: i32, rows: i32, bits: u8) {
        for i in (0..columns * rows).filter(|i| bits >> i & 1 == 1) {
            let (x, y) = (i % columns, i / columns);
            self.rect([share(self.width, x, columns), share(self.width, x + 1, columns)], [share(self.height, y, rows), share(self.height, y + 1, rows)], 255);
        }
    }

    /// Eighths of the cell: left, right, top, bottom.
    pub(super) fn eighths(&mut self, x: [i32; 2], y: [i32; 2], value: u8) {
        // An eighth of a small cell may round to nothing, yet must be seen.
        let span = |size: i32, [from, to]: [i32; 2]| {
            let from = share(size, from, 8).min(size - 1);
            [from, share(size, to, 8).max(from + 1)]
        };
        self.rect(span(self.width, x), span(self.height, y), value);
    }
}

pub(super) fn share(size: i32, part: i32, of: i32) -> i32 {
    (size * part * 2 + of) / (of * 2)
}

/// Pixels a centred stroke covers.
pub(super) fn band(size: i32, thickness: i32) -> [i32; 2] {
    let low = (size - thickness) / 2;
    [low, low + thickness]
}

pub(super) fn digit(byte: u8) -> i32 {
    (byte as char).to_digit(16).unwrap_or(0) as i32
}

/// The half of the cell at a corner: 0 upper left, 1 upper right, 2 lower left,
/// 3 lower right.
pub(super) fn corner(canvas: &mut Canvas, which: usize, value: u8) {
    let (w, h) = (canvas.width as f32, canvas.height as f32);
    canvas.area(value, |x, y| {
        let x = if which.is_multiple_of(2) { x / w } else { 1.0 - x / w };
        let y = if which < 2 { y / h } else { 1.0 - y / h };
        x + y <= 1.0
    });
}
