//! The outlines of the Glyph Protocol's format `vg`: layers of SVG paths, each filled, stroked
//! or cutting others off. All of it is right and within the limits, or none of it is taken.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

const LAYERS: usize = 128;
const STOPS: usize = 16;
const SEGMENTS: usize = 2048;
/// In sizes of the view box, as is the length of all paths together.
const LENGTH: f64 = 64.0;
/// How much a matrix may stretch or shrink.
const STRETCH: f64 = 4096.0;

pub type Point = [f32; 2];
/// As SVG writes them: `x = a x + c y + e`, `y = b x + d y + f`.
pub type Matrix = [f32; 6];

const SAME: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub kind: Kind,
    /// From the layer's own numbers to those of the view box.
    pub matrix: Matrix,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Fill { rule: Rule, paint: Paint },
    Stroke { width: f32, cap: Cap, join: Join, paint: Paint },
    /// The layers after it are drawn within this one only.
    Clip { layers: usize, rule: Rule },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Move(Point),
    Line(Point),
    Quad(Point, Point),
    Cubic(Point, Point, Point),
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rule {
    NonZero,
    EvenOdd,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cap {
    Butt,
    Square,
    Round,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Join {
    Bevel,
    Miter(f32),
    Round,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    Plain(Color),
    Gradient(Box<Gradient>),
}

impl Paint {
    pub fn colors(&self) -> impl Iterator<Item = Color> {
        let (one, stops) = match self {
            Self::Plain(color) => (Some(*color), &[][..]),
            Self::Gradient(gradient) => (None, &gradient.stops[..]),
        };
        one.into_iter().chain(stops.iter().map(|s| s.1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Color {
    /// That of the text, and how much of it.
    Text(f32),
    Fixed([u8; 4]),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    /// The circles it goes between, each with its middle and radius.
    pub ends: [(Point, f32); 2],
    /// Along a line, so that the ends are points on it and no circles.
    pub straight: bool,
    pub spread: Spread,
    /// From the gradient's numbers to those of the layer.
    pub matrix: Matrix,
    pub stops: Vec<(f32, Color)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spread {
    Pad,
    Reflect,
    Repeat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    Malformed,
    TooLarge,
}

use Refusal::{Malformed, TooLarge};

type Read<T> = Result<T, Refusal>;

/// Reads all layers of an outline whose view box begins and ends there, `unit` being the side
/// of it that counts for the limits.
pub(super) fn layers(text: &str, from: Point, size: Point, unit: f32) -> Read<Vec<Layer>> {
    let low = from.map(f64::from);
    let unit = f64::from(unit);
    let high = std::array::from_fn(|i| low[i] + f64::from(size[i]) + unit);
    let mut meter = Meter { unit, low: low.map(|v| v - unit), high, segments: 0, length: 0.0, matrix: SAME.map(f64::from), stroke: 0.0 };
    let mut out = Vec::new();
    let mut clipped = 0;
    for (n, layer) in text.split('|').enumerate() {
        if n == LAYERS {
            return Err(TooLarge);
        }
        let (header, path) = layer.split_once(':').ok_or(Malformed)?;
        let (kind, matrix) = Cursor::new(header).header()?;
        let scale = meter.enter(&matrix)?;
        meter.stroke = 0.0;
        match kind {
            Kind::Clip { .. } if clipped > 0 => return Err(Malformed),
            Kind::Clip { layers, .. } => clipped = layers,
            _ => clipped = clipped.saturating_sub(1),
        }
        if let Kind::Stroke { width, .. } = kind {
            meter.stroke = f64::from(width) * scale;
            if meter.stroke > unit {
                return Err(Malformed);
            }
        }
        out.push(Layer { kind, matrix, steps: Cursor::new(path).path(&mut meter)? });
    }
    if clipped > 0 { Err(Malformed) } else { Ok(out) }
}

/// Four numbers and nothing else.
pub(super) fn four(text: &str) -> Option<[f32; 4]> {
    let mut cursor = Cursor::new(text);
    let numbers = cursor.numbers().ok()?;
    cursor.end().ok().map(|()| numbers)
}

/// The most that a matrix stretches a length, if that and the least are within the limits.
fn stretch(m: &Matrix) -> Read<f64> {
    let [a, b, c, d, ..] = m.map(f64::from);
    let most = ((a + d) / 2.0).hypot((b - c) / 2.0) + ((a - d) / 2.0).hypot((b + c) / 2.0);
    let least = (a * d - b * c).abs() / most;
    // Neither is a number for a matrix of zeros.
    if most <= STRETCH && least >= 1.0 / STRETCH { Ok(most) } else { Err(Malformed) }
}

/// What the paths have used of the limits.
struct Meter {
    unit: f64,
    low: [f64; 2],
    high: [f64; 2],
    segments: usize,
    length: f64,
    matrix: [f64; 6],
    /// How wide the layer's lines are, in the view box.
    stroke: f64,
}

impl Meter {
    fn enter(&mut self, matrix: &Matrix) -> Read<f64> {
        self.matrix = matrix.map(f64::from);
        stretch(matrix)
    }

    /// Counts a segment that goes through these points, the first being where it begins.
    fn count(&mut self, points: &[[f64; 2]]) -> Read<()> {
        self.segments += 1;
        self.length += self.stroke;
        let [a, b, c, d, e, f] = self.matrix;
        let mut last: Option<[f64; 2]> = None;
        for [x, y] in points {
            let at = [a * x + c * y + e, b * x + d * y + f];
            if !(0..2).all(|i| (self.low[i]..=self.high[i]).contains(&at[i])) {
                return Err(TooLarge);
            }
            self.length += last.map_or(0.0, |last| (at[0] - last[0]).hypot(at[1] - last[1]));
            last = Some(at);
        }
        if self.segments > SEGMENTS || self.length > LENGTH * self.unit { Err(TooLarge) } else { Ok(()) }
    }
}

struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn eat(&mut self, what: &str) -> bool {
        let found = self.text.as_bytes()[self.at..].starts_with(what.as_bytes());
        self.at += if found { what.len() } else { 0 };
        found
    }

    fn need(&mut self, what: &str) -> Read<()> {
        if self.eat(what) { Ok(()) } else { Err(Malformed) }
    }

    fn end(&self) -> Read<()> {
        if self.at == self.text.len() { Ok(()) } else { Err(Malformed) }
    }

    fn spaces(&mut self) {
        while self.eat(" ") {}
    }

    /// What stands between two numbers. Whether there was a comma, after which one must follow.
    fn gap(&mut self) -> bool {
        self.spaces();
        let comma = self.eat(",");
        self.spaces();
        comma
    }

    /// The name that is found, of those that there are.
    fn one_of<T: Copy>(&mut self, names: &[(&str, T)]) -> Option<T> {
        names.iter().find(|(name, _)| self.eat(name)).map(|n| n.1)
    }

    fn digits(&mut self) -> usize {
        let start = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        self.at - start
    }

    fn number(&mut self) -> Read<f32> {
        let start = self.at;
        let _ = self.eat("-") || self.eat("+");
        let mut digits = self.digits();
        let point = self.at;
        if self.eat(".") {
            match self.digits() {
                0 => self.at = point,
                more => digits += more,
            }
        }
        if digits == 0 {
            return Err(Malformed);
        }
        let exponent = self.at;
        if self.eat("e") || self.eat("E") {
            let _ = self.eat("-") || self.eat("+");
            if self.digits() == 0 {
                self.at = exponent;
            }
        }
        let value: f32 = self.text[start..self.at].parse().map_err(|_| Malformed)?;
        if value.is_finite() { Ok(value) } else { Err(TooLarge) }
    }

    fn numbers<const N: usize>(&mut self) -> Read<[f32; N]> {
        let mut out = [0.0; N];
        for (i, value) in out.iter_mut().enumerate() {
            if i > 0 {
                self.gap();
            }
            *value = self.number()?;
        }
        Ok(out)
    }

    fn header(&mut self) -> Read<(Kind, Matrix)> {
        let kind = if self.eat("fill=") {
            let rule = self.rule()?;
            self.need(",")?;
            Kind::Fill { rule, paint: self.paint()? }
        } else if self.eat("stroke=") {
            let width = self.number()?;
            if width <= 0.0 {
                return Err(Malformed);
            }
            let (cap, join) = self.style()?;
            self.need(",")?;
            Kind::Stroke { width, cap, join, paint: self.paint()? }
        } else if self.eat("clip=") {
            let start = self.at;
            self.digits();
            let layers = self.text[start..self.at].parse().ok().filter(|n| (1..LAYERS).contains(n)).ok_or(Malformed)?;
            self.need(",")?;
            Kind::Clip { layers, rule: self.rule()? }
        } else {
            return Err(Malformed);
        };
        let matrix = if self.eat(",") { self.matrix()?.ok_or(Malformed)? } else { SAME };
        self.end()?;
        Ok((kind, matrix))
    }

    fn matrix(&mut self) -> Read<Option<Matrix>> {
        if !self.eat("m") {
            return Ok(None);
        }
        self.spaces();
        let matrix = self.numbers()?;
        stretch(&matrix)?;
        Ok(Some(matrix))
    }

    fn rule(&mut self) -> Read<Rule> {
        self.one_of(&[("nonzero", Rule::NonZero), ("evenodd", Rule::EvenOdd)]).ok_or(Malformed)
    }

    /// One cap and one join at the most, whichever comes first. `round` is what both are
    /// without a word, so it stands for the one that is not named.
    fn style(&mut self) -> Read<(Cap, Join)> {
        let (mut cap, mut join, mut words) = (None, None, 0);
        while self.eat("/") {
            words += 1;
            if self.eat("round") {
            } else if let Some(one) = self.one_of(&[("butt", Cap::Butt), ("square", Cap::Square)]) {
                if cap.replace(one).is_some() {
                    return Err(Malformed);
                }
            } else {
                let one = if self.eat("bevel") {
                    Join::Bevel
                } else {
                    self.need("miter")?;
                    let limit = if matches!(self.peek(), Some(b',' | b'/')) { 4.0 } else { self.number()? };
                    Join::Miter(Some(limit).filter(|l| (1.0..=1000.0).contains(l)).ok_or(Malformed)?)
                };
                if join.replace(one).is_some() {
                    return Err(Malformed);
                }
            }
        }
        if words > 2 { Err(Malformed) } else { Ok((cap.unwrap_or(Cap::Round), join.unwrap_or(Join::Round))) }
    }

    fn color(&mut self) -> Read<Color> {
        if self.eat("fg") {
            let alpha = if self.eat("@") { self.number()? } else { 1.0 };
            return if (0.0..=1.0).contains(&alpha) { Ok(Color::Text(alpha)) } else { Err(Malformed) };
        }
        self.need("#")?;
        let start = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_hexdigit()) {
            self.at += 1;
        }
        let digits = &self.text[start..self.at];
        let value = match digits.len() {
            6 => u32::from_str_radix(digits, 16).map(|v| v << 8 | 0xff),
            8 => u32::from_str_radix(digits, 16),
            _ => return Err(Malformed),
        };
        value.map(|v| Color::Fixed(v.to_be_bytes())).map_err(|_| Malformed)
    }

    fn paint(&mut self) -> Read<Paint> {
        let (ends, straight) = if self.eat("lin(") {
            self.spaces();
            let [ax, ay, bx, by] = self.numbers()?;
            ([([ax, ay], 0.0), ([bx, by], 0.0)], true)
        } else if self.eat("rad(") {
            self.spaces();
            let [fx, fy, fr, cx, cy, r] = self.numbers()?;
            if fr < 0.0 || r < 0.0 {
                return Err(Malformed);
            }
            ([([fx, fy], fr), ([cx, cy], r)], false)
        } else {
            return self.color().map(Paint::Plain);
        };
        self.spaces();
        let spread = self.one_of(&[("pad", Spread::Pad), ("reflect", Spread::Reflect), ("repeat", Spread::Repeat)]).unwrap_or(Spread::Pad);
        self.spaces();
        let matrix = self.matrix()?.unwrap_or(SAME);
        self.spaces();
        let mut stops: Vec<(f32, Color)> = Vec::new();
        while self.eat("/") {
            if stops.len() == STOPS {
                return Err(TooLarge);
            }
            self.spaces();
            let offset = self.number()?;
            let least = stops.last().map_or(0.0, |s| s.0);
            if !(least..=1.0).contains(&offset) {
                return Err(Malformed);
            }
            self.need(" ")?;
            self.spaces();
            stops.push((offset, self.color()?));
            self.spaces();
        }
        self.need(")")?;
        if stops.len() < 2 { Err(Malformed) } else { Ok(Paint::Gradient(Box::new(Gradient { ends, straight, spread, matrix, stops }))) }
    }

    /// The path data of SVG, all of it.
    fn path(&mut self, meter: &mut Meter) -> Read<Vec<Step>> {
        let mut pen = Pen { meter, steps: Vec::new(), at: [0.0; 2], start: [0.0; 2], open: false, bend: Bend::None };
        self.spaces();
        if !matches!(self.peek(), Some(b'M' | b'm')) {
            return Err(Malformed);
        }
        while let Some(command) = self.peek() {
            self.at += 1;
            self.spaces();
            if matches!(command, b'Z' | b'z') {
                pen.close()?;
                continue;
            }
            let mut command = command;
            loop {
                self.draw(command, &mut pen)?;
                let comma = self.gap();
                if !matches!(self.peek(), Some(b'0'..=b'9' | b'+' | b'-' | b'.')) {
                    if comma {
                        return Err(Malformed);
                    }
                    break;
                }
                // More pairs after the first are lines.
                command = match command {
                    b'M' => b'L',
                    b'm' => b'l',
                    other => other,
                };
            }
        }
        Ok(pen.steps)
    }

    /// One command with one set of its numbers.
    fn draw(&mut self, command: u8, pen: &mut Pen) -> Read<()> {
        let base = if command.is_ascii_lowercase() { pen.at } else { [0.0; 2] };
        let points = |numbers: &[f32], n: usize| [base[0] + f64::from(numbers[2 * n]), base[1] + f64::from(numbers[2 * n + 1])];
        match command.to_ascii_uppercase() {
            b'M' => pen.start_at(points(&self.numbers::<2>()?, 0)),
            b'L' => pen.line(points(&self.numbers::<2>()?, 0)),
            b'H' => pen.line([base[0] + f64::from(self.number()?), pen.at[1]]),
            b'V' => pen.line([pen.at[0], base[1] + f64::from(self.number()?)]),
            b'C' => {
                let n = self.numbers::<6>()?;
                pen.cubic(points(&n, 0), points(&n, 1), points(&n, 2))
            }
            b'S' => {
                let n = self.numbers::<4>()?;
                let first = if let Bend::Cubic(last) = pen.bend { pen.mirrored(last) } else { pen.at };
                pen.cubic(first, points(&n, 0), points(&n, 1))
            }
            b'Q' => {
                let n = self.numbers::<4>()?;
                pen.quad(points(&n, 0), points(&n, 1))
            }
            b'T' => {
                let n = self.numbers::<2>()?;
                let first = if let Bend::Quad(last) = pen.bend { pen.mirrored(last) } else { pen.at };
                pen.quad(first, points(&n, 0))
            }
            b'A' => {
                let [rx, ry, turned] = self.numbers::<3>()?;
                self.gap();
                let large = self.flag()?;
                self.gap();
                let sweep = self.flag()?;
                self.gap();
                let to = points(&self.numbers::<2>()?, 0);
                pen.arc([rx, ry].map(|r| f64::from(r).abs()), f64::from(turned).to_radians(), large, sweep, to)
            }
            _ => Err(Malformed),
        }
    }

    fn flag(&mut self) -> Read<bool> {
        self.one_of(&[("0", false), ("1", true)]).ok_or(Malformed)
    }
}

/// The last control point, which `S` and `T` mirror if theirs is of the same kind.
enum Bend {
    None,
    Cubic([f64; 2]),
    Quad([f64; 2]),
}

struct Pen<'a> {
    meter: &'a mut Meter,
    steps: Vec<Step>,
    at: [f64; 2],
    start: [f64; 2],
    /// Nothing is after a close, and what is drawn then begins anew where that ended.
    open: bool,
    bend: Bend,
}

fn small(point: [f64; 2]) -> Point {
    point.map(|v| v as f32)
}

impl Pen<'_> {
    fn mirrored(&self, control: [f64; 2]) -> [f64; 2] {
        std::array::from_fn(|i| 2.0 * self.at[i] - control[i])
    }

    fn start_at(&mut self, to: [f64; 2]) -> Read<()> {
        self.meter.count(&[to])?;
        self.steps.push(Step::Move(small(to)));
        (self.at, self.start, self.open, self.bend) = (to, to, true, Bend::None);
        Ok(())
    }

    /// Goes on from where the pen is, through these points to the last of them.
    fn go<const N: usize>(&mut self, points: [[f64; 2]; N], step: Step) -> Read<()> {
        if !self.open {
            self.start_at(self.at)?;
        }
        let mut all = [self.at; 4];
        all[1..=N].copy_from_slice(&points);
        self.meter.count(&all[..=N])?;
        self.steps.push(step);
        (self.at, self.bend) = (points[N - 1], Bend::None);
        Ok(())
    }

    fn line(&mut self, to: [f64; 2]) -> Read<()> {
        self.go([to], Step::Line(small(to)))
    }

    fn quad(&mut self, by: [f64; 2], to: [f64; 2]) -> Read<()> {
        self.go([by, to], Step::Quad(small(by), small(to)))?;
        self.bend = Bend::Quad(by);
        Ok(())
    }

    fn cubic(&mut self, one: [f64; 2], two: [f64; 2], to: [f64; 2]) -> Read<()> {
        self.go([one, two, to], Step::Cubic(small(one), small(two), small(to)))?;
        self.bend = Bend::Cubic(two);
        Ok(())
    }

    fn close(&mut self) -> Read<()> {
        if self.open {
            self.meter.count(&[self.at, self.start])?;
            self.steps.push(Step::Close);
        }
        (self.at, self.open, self.bend) = (self.start, false, Bend::None);
        Ok(())
    }

    /// As the notes of SVG 2 have it, with a curve for each quarter turn that is begun.
    fn arc(&mut self, [mut rx, mut ry]: [f64; 2], turned: f64, large: bool, sweep: bool, to: [f64; 2]) -> Read<()> {
        let from = self.at;
        if from == to {
            self.bend = Bend::None;
            return Ok(());
        }
        if rx == 0.0 || ry == 0.0 {
            return self.line(to);
        }
        let (sin, cos) = turned.sin_cos();
        let half = [(from[0] - to[0]) / 2.0, (from[1] - to[1]) / 2.0];
        let (x, y) = (cos * half[0] + sin * half[1], cos * half[1] - sin * half[0]);
        let over = (x / rx).hypot(y / ry);
        if over > 1.0 {
            (rx, ry) = (rx * over, ry * over);
        }
        // The middle, in a circle of radius one.
        let (ux, uy) = (x / rx, y / ry);
        let square = ux * ux + uy * uy;
        let side = if large == sweep { -1.0 } else { 1.0 };
        let far = side * ((1.0 - square).max(0.0) / square).sqrt();
        let (mx, my) = (far * uy, -far * ux);
        let first = (uy - my).atan2(ux - mx);
        let mut whole = (-uy - my).atan2(-ux - mx) - first;
        if sweep && whole < 0.0 {
            whole += TAU;
        } else if !sweep && whole > 0.0 {
            whole -= TAU;
        }
        if !whole.is_finite() {
            return Err(TooLarge);
        }
        let middle = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
        let place = |x: f64, y: f64| {
            let (x, y) = ((x + mx) * rx, (y + my) * ry);
            [middle[0] + cos * x - sin * y, middle[1] + sin * x + cos * y]
        };
        debug_assert!(whole.abs() <= 2.0 * PI + 1e-9);
        // A quarter that rounding made a little longer is still one.
        let count = (whole.abs() / FRAC_PI_2 - 1e-6).ceil().clamp(1.0, 4.0) as usize;
        let part = whole / count as f64;
        let reach = 4.0 / 3.0 * (part / 4.0).tan();
        for n in 0..count {
            let (a, b) = (first + part * n as f64, first + part * (n + 1) as f64);
            let ((sa, ca), (sb, cb)) = (a.sin_cos(), b.sin_cos());
            let end = if n + 1 == count { to } else { place(cb, sb) };
            self.cubic(place(ca - reach * sa, sa + reach * ca), place(cb + reach * sb, sb - reach * cb), end)?;
        }
        // Only a curve that was written as one is mirrored.
        self.bend = Bend::None;
        Ok(())
    }
}
