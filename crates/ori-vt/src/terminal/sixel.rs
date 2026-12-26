//! Sixel pictures, decoded as their bytes come: rows of columns, each six pixels high.
//!
//! The text of a picture is never kept, and little work is done at once, so that a
//! screen can be drawn while a large one arrives.

use super::Machine;
use super::pictures::{Drawn, Place};
use crate::graphics::{Frame, Image, MOST_HELD, MOST_SIDE, bytes};
use crate::mode::Mode;
use crate::parser::Params;

/// Colours a picture can use at once. That many are all there are of twelve bits.
pub(super) const REGISTERS: usize = 4096;
/// The largest square that may be sent.
pub(super) const LARGEST: u32 = (MOST_HELD / 4).isqrt() as u32 - 1;
/// How many times as high as wide a pixel may be asked to be.
const TALLEST: u32 = 16;
/// Pixels to draw before others get their turn: less than a millisecond's work. A few
/// bytes can ask for a whole band.
const TURN: u64 = 1 << 18;
/// Columns to draw at once.
const RUN: usize = 1024;
/// Of a picture up to this size, which is more than most displays take, what was
/// announced is kept and not only what was drawn. Layers then have one size and can
/// become one picture.
const WHOLE: usize = 40 << 20;

/// As many rows as one line of the program's data reaches over. A picture is only put
/// together at its end, as nobody knows before that how large it becomes.
struct Band {
    top: u32,
    /// Pixels from one row to the next.
    stride: u32,
    pixels: Vec<u8>,
}

/// The colours that a VT340 starts with, in hundredths.
const FIRST: [[u32; 3]; 16] = [
    [0, 0, 0],
    [20, 20, 80],
    [80, 13, 13],
    [20, 80, 20],
    [80, 20, 80],
    [20, 80, 80],
    [80, 80, 20],
    [53, 53, 53],
    [26, 26, 26],
    [33, 33, 60],
    [60, 26, 26],
    [33, 60, 33],
    [60, 33, 60],
    [33, 60, 60],
    [60, 60, 33],
    [80, 80, 80],
];

pub(super) struct Sixel {
    /// What is behind it shows wherever nothing is drawn.
    clear: bool,
    /// The command whose numbers are being read, or zero.
    command: u8,
    numbers: [u32; 5],
    /// Which of them is being read. Those past the last are dropped.
    number: usize,
    registers: Vec<[u8; 4]>,
    color: [u8; 4],
    /// Rows of the picture for one of the program's.
    tall: u32,
    announced: (u32, u32),
    /// Where the next column goes. Its band may lie below all there is.
    x: u32,
    y: u32,
    bands: Vec<Band>,
    /// The bytes of all of them.
    held: usize,
    /// The pixels from row to row of the widest.
    usual: u32,
    /// The right and lower end of what was drawn.
    drawn: (u32, u32),
    /// Rows from here on are not kept.
    most_rows: u32,
    /// The most bytes of pixels there may be.
    most: usize,
    /// Whether anything came but colours, after which nothing is announced any more.
    begun: bool,
}

impl Sixel {
    /// `registers` are the colours that an earlier picture left.
    fn new(params: &Params, (most_rows, most): (u32, usize), registers: Option<Vec<[u8; 4]>>) -> Self {
        let registers = registers.unwrap_or_else(|| {
            let mut registers = vec![[0, 0, 0, 255]; REGISTERS];
            registers.iter_mut().zip(FIRST).for_each(|(register, color)| *register = rgb(color));
            registers
        });
        let tall = match params.get(0, 0) {
            2 => 5,
            3 | 4 => 3,
            7..=9 => 1,
            _ => 2,
        };
        Self {
            clear: params.get(1, 0) == 1,
            command: 0,
            numbers: [0; 5],
            number: 0,
            color: registers[15],
            registers,
            tall,
            announced: (0, 0),
            x: 0,
            y: 0,
            bands: Vec::new(),
            held: 0,
            usual: 256,
            drawn: (0, 0),
            most_rows: most_rows.min(MOST_SIDE),
            most,
            begun: false,
        }
    }

    /// Returns how many bytes it took before it was enough for one turn.
    fn take(&mut self, data: &[u8]) -> usize {
        let (mut work, mut at) = (0, 0);
        while let Some(&b) = data.get(at) {
            if work > TURN {
                return at;
            }
            at += 1;
            match b {
                b'0'..=b'9' if self.command != 0 => {
                    if let Some(n) = self.numbers.get_mut(self.number) {
                        *n = n.saturating_mul(10).saturating_add((b - b'0') as u32);
                    }
                }
                b';' if self.command != 0 => self.number += 1,
                b'?'..=b'~' if self.command == b'!' => {
                    self.begun = true;
                    self.command = 0;
                    work += self.draw(b - b'?', self.numbers[0].max(1));
                }
                b'?'..=b'~' => {
                    self.obey();
                    self.begun = true;
                    let rest = &data[at - 1..data.len().min(at - 1 + RUN)];
                    let run = &rest[..rest.iter().position(|b| !matches!(b, b'?'..=b'~')).unwrap_or(rest.len())];
                    // Where they do not fit at once, still all of them are done with: to look
                    // through the run again for each would take a thousand times as long.
                    work += self.draw_run(run).unwrap_or_else(|| run.iter().map(|b| self.draw(b - b'?', 1)).sum());
                    at += run.len() - 1;
                }
                b'!' | b'"' | b'#' => {
                    self.obey();
                    (self.command, self.numbers, self.number) = (b, [0; 5], 0);
                }
                b'$' => {
                    self.obey();
                    self.begun = true;
                    self.x = 0;
                }
                b'-' => {
                    self.obey();
                    self.begun = true;
                    self.x = 0;
                    self.y = self.y.saturating_add(6 * self.tall);
                }
                // Senders break long lines, even within a number.
                _ => {}
            }
        }
        data.len()
    }

    /// Does what the numbers read so far were for.
    fn obey(&mut self) {
        let [a, b, c, d, e] = self.numbers;
        match std::mem::take(&mut self.command) {
            b'#' => {
                let register = &mut self.registers[a as usize % REGISTERS];
                match (self.number, b) {
                    (0, _) => {}
                    (_, 1) if c <= 360 && d.max(e) <= 100 => *register = hls(c, d, e),
                    (_, 2) if c.max(d).max(e) <= 100 => *register = rgb([c, d, e]),
                    // What cannot be is ignored as a whole.
                    _ => return,
                }
                self.color = *register;
            }
            // It comes first, or says nothing about what is drawn already.
            b'"' if !self.begun => {
                if a > 0 && b > 0 {
                    self.tall = (a.saturating_add(b / 2) / b).clamp(1, TALLEST);
                }
                self.announced = (c.min(MOST_SIDE), d.saturating_mul(self.tall).min(self.most_rows));
            }
            _ => {}
        }
    }

    /// Draws columns that differ, all at once, where the band has room for each of them.
    /// Elsewhere it does nothing, and they are drawn one by one.
    fn draw_run(&mut self, run: &[u8]) -> Option<u64> {
        let (from, to) = (self.x as usize, self.x as usize + run.len());
        let high = 6 * self.tall as usize;
        let band = self.bands.last_mut().filter(|b| b.top == self.y && to <= b.stride as usize && b.pixels.len() == b.stride as usize * high * 4)?;
        let all = run.iter().fold(0, |all, b| all | (b - b'?'));
        if all != 0 {
            let right = run.iter().rposition(|b| *b != b'?').map_or(from, |last| from + last + 1) as u32;
            let bottom = self.y + (8 - all.leading_zeros()) * self.tall;
            let drawn = (self.drawn.0.max(right), self.drawn.1.max(bottom));
            bytes(drawn.0, drawn.1, self.most).ok()?;
            self.drawn = drawn;
            let (pixels, color) = (band.pixels.as_chunks_mut::<4>().0, self.color);
            for (row, line) in pixels.chunks_exact_mut(band.stride as usize).enumerate() {
                let bit = 1 << (row / self.tall as usize);
                if all & bit != 0 {
                    line[from..to].iter_mut().zip(run).for_each(|(pixel, b)| *pixel = if (b - b'?') & bit != 0 { color } else { *pixel });
                }
            }
        }
        self.x = to as u32;
        Some((run.len() * high) as u64)
    }

    /// Returns how many pixels that were, with those that had to be moved.
    fn draw(&mut self, bits: u8, count: u32) -> u64 {
        let (from, to) = (self.x, self.x.saturating_add(count).min(MOST_SIDE));
        self.x = to;
        // The lowest pixel that is drawn.
        let rows = 8 - bits.leading_zeros();
        let bottom = self.y.saturating_add(rows * self.tall).min(self.most_rows);
        let drawn = (self.drawn.0.max(to), self.drawn.1.max(bottom));
        if bits == 0 || from >= to || self.y >= bottom || bytes(drawn.0, drawn.1, self.most).is_err() {
            return 0;
        }
        let Some(moved) = self.reach(to) else { return 0 };
        self.drawn = drawn;
        let Some(band) = self.bands.last_mut() else { return 0 };
        let pixels = band.pixels.as_chunks_mut::<4>().0;
        for row in 0..bottom - self.y {
            if bits >> (row / self.tall) & 1 == 1 {
                let start = row as usize * band.stride as usize;
                pixels[start + from as usize..start + to as usize].fill(self.color);
            }
        }
        (to - from) as u64 * (bottom - self.y) as u64 + moved
    }

    /// Has the band reach over so many columns, if there is room for it. Returns how many
    /// pixels had to be moved.
    fn reach(&mut self, width: u32) -> Option<u64> {
        let line = (6 * self.tall).min(self.most_rows - self.y) as usize * 4;
        let band = self.bands.last_mut().filter(|b| b.top == self.y);
        let (stride, before) = band.as_ref().map_or((0, 0), |b| (b.stride, b.pixels.len()));
        if width <= stride {
            return Some(0);
        }
        // Most lines are as long as the first, and one that grows is not to be moved for
        // each pixel. If there is no room for that much, only what is needed is taken.
        let likely = if stride == 0 { self.usual.max(self.announced.0) } else { stride / 2 * 3 };
        let held = self.held - before;
        let stride = [likely.clamp(width, MOST_SIDE), width].into_iter().find(|s| held + *s as usize * line <= self.most)?;
        let mut pixels = vec![0; stride as usize * line];
        self.held = held + pixels.len();
        self.usual = self.usual.max(stride);
        let moved = before as u64 / 4;
        if let Some(band) = band {
            let lines = pixels.chunks_exact_mut(stride as usize * 4).zip(band.pixels.chunks_exact(band.stride as usize * 4));
            lines.for_each(|(to, from)| to[..from.len()].copy_from_slice(from));
            (band.stride, band.pixels) = (stride, pixels);
        } else {
            self.bands.push(Band { top: self.y, stride, pixels });
        }
        Some(moved)
    }

    /// The size of the picture that is kept, if there is one.
    fn kept(&self) -> Option<(u32, u32)> {
        let whole = (self.announced.0.max(self.drawn.0), self.announced.1.max(self.drawn.1));
        let small = whole.0 as usize * whole.1 as usize * 4 <= WHOLE;
        (self.drawn.0 > 0).then_some(if small { whole } else { self.drawn })
    }

    /// The bytes that its picture takes.
    fn needs(&self) -> usize {
        self.kept().map_or(0, |(width, height)| width as usize * height as usize * 4)
    }

    /// Puts the picture together, in memory of an earlier one if that has its size.
    fn finish(self, room: Vec<u8>) -> Drawn {
        let size = (self.announced.0.max(self.drawn.0), self.announced.1.max(self.drawn.1));
        let clear = self.clear;
        let Some((width, height)) = self.kept() else { return Drawn { size, shown: size, image: None, opaque: false, clear } };
        let length = width as usize * 4;
        // Memory that comes cleared costs nothing where nothing is drawn.
        let used = room.len() == length * height as usize;
        let mut pixels = if used { room } else { vec![0; length * height as usize] };
        let mut next = 0;
        let mut opaque = 255;
        let mut gap = |pixels: &mut [u8], from: usize, to: usize| {
            if from < to {
                opaque = 0;
                if used {
                    pixels[from..to].fill(0);
                }
            }
        };
        let mut seen = 255;
        for band in self.bands {
            let rows = band.pixels.chunks_exact(band.stride as usize * 4).zip(band.top as usize..height as usize);
            for (from, row) in rows {
                let start = row * length;
                gap(&mut pixels, next, start);
                let columns = length.min(from.len());
                pixels[start..start + columns].copy_from_slice(&from[..columns]);
                seen = from[..columns].as_chunks::<4>().0.iter().fold(seen, |all, p| all & p[3]);
                next = start + columns;
            }
        }
        let end = pixels.len();
        gap(&mut pixels, next, end);
        let image = Some(Image::new(0, false, width, height, Frame::new(pixels)));
        Drawn { size, shown: (width, height), image, opaque: opaque & seen == 255, clear }
    }
}

/// From hundredths.
pub(super) fn rgb(color: [u32; 3]) -> [u8; 4] {
    let [r, g, b] = color.map(|c| ((c * 255 + 50) / 100) as u8);
    [r, g, b, 255]
}

/// Hue in degrees, of which blue is the first, then lightness and saturation in
/// hundredths.
pub(super) fn hls(hue: u32, lightness: u32, saturation: u32) -> [u8; 4] {
    let (l, s) = (lightness as f32 / 100.0, saturation as f32 / 100.0);
    let reach = s * l.min(1.0 - l);
    let part = |turn: u32| {
        let k = ((hue % 360 + 240 + turn) % 360) as f32 / 30.0;
        let c = l - reach * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        (c * 255.0).round() as u8
    };
    [part(0), part(240), part(120), 255]
}

impl Machine {
    pub(super) fn sixel_begins(&mut self, params: &Params) {
        // Without scrolling, what does not fit on the screen is not seen.
        let most = if self.modes.get(Mode::SixelDisplay) { self.size().rows as u32 * self.cell_size().1 as u32 } else { MOST_SIDE };
        let held = self.picture_memory;
        let private = self.modes.get(Mode::PrivateColors);
        let shared = self.arriving.registers.take().filter(|_| !private);
        self.arriving.sixel = Some(Box::new(Sixel::new(params, (most, held), shared)));
    }

    /// Returns how much of it was taken.
    pub(super) fn sixel_part(&mut self, data: &[u8]) -> usize {
        self.arriving.sixel.as_mut().map_or(data.len(), |sixel| sixel.take(data))
    }

    /// Leaves its colours to the next picture, where they are shared.
    pub(super) fn keep_registers(&mut self, sixel: &mut Sixel) {
        if !self.modes.get(Mode::PrivateColors) {
            self.arriving.registers = Some(std::mem::take(&mut sixel.registers));
        }
    }

    pub(super) fn sixel_ends(&mut self) {
        let Some(mut sixel) = self.arriving.sixel.take() else { return };
        self.keep_registers(&mut sixel);
        let room = self.screen_mut().graphics.room(sixel.needs());
        self.aside(|| sixel.finish(room), |machine, drawn: Drawn| {
            if drawn.size.0 > 0 && drawn.size.1 > 0 {
                let place = match (machine.modes.get(Mode::SixelDisplay), machine.modes.get(Mode::SixelCursorRight)) {
                    (true, _) => Place::Top,
                    (_, true) => Place::Beside,
                    _ => Place::Below,
                };
                machine.show_fixed(drawn, place);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_together_hold_no_more_than_a_picture_may() {
        // Wide bands that are drawn in only at their beginning, and some that grow.
        let ways = ["\"1;1;10000;9999#1~-", "!9999?~-", "~!5000~!4000~-", "!200~!300~!2000~!3000~-"];
        for way in ways {
            let mut sixel = Sixel::new(&Params::default(), (MOST_SIDE, MOST_HELD), None);
            for _ in 0..1000 {
                let mut rest = way.as_bytes();
                while !rest.is_empty() {
                    rest = &rest[sixel.take(rest)..];
                }
            }
            let held: usize = sixel.bands.iter().map(|b| b.pixels.len()).sum();
            assert_eq!(held, sixel.held, "{way}");
            assert!(held <= MOST_HELD && sixel.needs() <= MOST_HELD, "{way}: {held}");
        }
    }

    #[test]
    fn columns_drawn_at_once_are_those_drawn_one_by_one() {
        let take = |params: &Params, most: u32, data: &[u8]| {
            let mut sixel = Sixel::new(params, (most, MOST_HELD), None);
            let mut rest = data;
            while !rest.is_empty() {
                rest = &rest[sixel.take(rest)..];
            }
            sixel
        };
        let mut seed = 1u32;
        let mut next = |most: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % most
        };
        for round in 0..400 {
            let (mut runs, mut single) = (Vec::new(), Vec::new());
            if next(2) == 0 {
                let size = format!("\"{};1;{};{}", 1 + next(3), next(400), next(60));
                (runs, single) = (size.clone().into_bytes(), size.into_bytes());
            }
            for _ in 0..next(60) {
                let other = match next(6) {
                    0 => "$".into(),
                    1 => "-".into(),
                    2 => format!("!{}{}", next(300), (b'?' + next(64) as u8) as char),
                    _ => format!("#{}", next(16)),
                };
                [&mut runs, &mut single].into_iter().for_each(|to| to.extend(other.bytes()));
                // One that is repeated once is never drawn together with others.
                for _ in 0..next(if round % 9 == 0 { 3000 } else { 40 }) {
                    let column = if next(3) == 0 { b'?' } else { b'?' + next(64) as u8 };
                    runs.push(column);
                    single.extend([b'!', b'1', column]);
                }
            }
            let most = if next(2) == 0 { MOST_SIDE } else { next(40) };
            let [a, b] = [&runs, &single].map(|data| take(&Params::default(), most, data));
            assert_eq!((a.x, a.y, a.drawn, a.held), (b.x, b.y, b.drawn, b.held), "{round}");
            assert!(a.bands.iter().map(|b| (b.top, b.stride, &b.pixels)).eq(b.bands.iter().map(|b| (b.top, b.stride, &b.pixels))), "{round}");
        }
    }
}
