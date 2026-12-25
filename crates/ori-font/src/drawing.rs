//! Small drawings from SVG files: filled and stroked shapes in plain colours, which is what
//! desktops have for the buttons of windows. A file with anything else in it is refused, so
//! that none is ever shown in part.

use crate::canvas::{Canvas, Cap, Command, Fill, Join, Paint, Stroke, Style, Transform};
use crate::image::Raster;
use std::hash::{DefaultHasher, Hash, Hasher};
use swash::zeno::{PathBuilder, PathData, validate_svg};

type Rgba = [u8; 4];

/// A file longer than this is no button.
const LONGEST: usize = 1 << 16;
/// Pixels of a side.
const MOST: u32 = 512;

#[derive(Debug, Clone)]
pub struct Drawing {
    /// The same for the same drawing, whoever read it.
    pub id: u64,
    size: (f32, f32),
    shapes: Vec<Shape>,
}

#[derive(Debug, Clone)]
struct Shape {
    path: Vec<Command>,
    transform: Transform,
    color: Rgba,
    how: How,
}

#[derive(Debug, Clone, Copy)]
enum How {
    Fill(Fill),
    Line { width: f32, cap: Cap, join: Join, miter: f32 },
}

impl PartialEq for Drawing {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// What an element takes over from those around it.
#[derive(Debug, Clone, Copy)]
struct Pen {
    fill: Option<[u8; 3]>,
    fill_opacity: f32,
    rule: Fill,
    stroke: Option<[u8; 3]>,
    stroke_opacity: f32,
    width: f32,
    cap: Cap,
    join: Join,
    miter: f32,
    transform: Transform,
}

impl Drawing {
    pub fn parse(svg: &str) -> Option<Self> {
        if svg.len() > LONGEST {
            return None;
        }
        let mut out = Self { id: hash(svg), size: (0.0, 0.0), shapes: Vec::new() };
        let first = Pen { fill: Some([0; 3]), fill_opacity: 1.0, rule: Fill::NonZero, stroke: None, stroke_opacity: 1.0, width: 1.0, cap: Cap::Butt, join: Join::Miter, miter: 4.0, transform: Transform::IDENTITY };
        let mut pens = vec![first];
        let mut rest = svg;
        while let Some((_, tag)) = rest.split_once('<') {
            if let Some(comment) = tag.strip_prefix("!--") {
                rest = comment.split_once("-->")?.1;
                continue;
            }
            let (tag, after) = tag.split_once('>')?;
            rest = after;
            if tag.starts_with(['?', '!']) {
                continue;
            }
            if tag.starts_with('/') {
                pens.pop().filter(|_| !pens.is_empty())?;
                continue;
            }
            let (tag, single) = tag.strip_suffix('/').map_or((tag, false), |t| (t, true));
            let (name, attributes) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
            let attributes = attributes_of(attributes)?;
            let get = |name: &str| attributes.iter().find(|a| a.0 == name).map(|a| a.1);
            let number = |name: &str| get(name).map_or(Some(0.0), measure);
            let pen = pens.last()?.with(&attributes)?;
            let mut path = Vec::new();
            match name {
                "svg" => {
                    // One within another would have a place and a scale of its own.
                    if pens.len() > 1 {
                        return None;
                    }
                    let whole = match get("viewBox") {
                        Some(all) => numbers(all)?,
                        None => vec![0.0, 0.0, number("width")?, number("height")?],
                    };
                    let [0.0, 0.0, width, height] = whole[..] else { return None };
                    out.size = (width, height);
                }
                "g" | "title" | "desc" | "defs" => {}
                "path" => {
                    let data = get("d")?;
                    validate_svg(data).ok()?;
                    path.extend(data.commands());
                }
                "circle" => {
                    path.add_circle([number("cx")?, number("cy")?], number("r")?);
                }
                "ellipse" => {
                    path.add_ellipse([number("cx")?, number("cy")?], number("rx")?, number("ry")?);
                }
                "rect" if number("rx")? == 0.0 && number("ry")? == 0.0 => {
                    path.add_rect([number("x")?, number("y")?], number("width")?, number("height")?);
                }
                "rect" => {
                    let round = number("rx")?.max(number("ry")?);
                    path.add_round_rect([number("x")?, number("y")?], number("width")?, number("height")?, round, round);
                }
                "line" => {
                    path.move_to([number("x1")?, number("y1")?]).line_to([number("x2")?, number("y2")?]);
                }
                "polyline" | "polygon" => {
                    let points = numbers(get("points")?)?;
                    for (i, point) in points.chunks_exact(2).enumerate() {
                        let point = [point[0], point[1]];
                        if i == 0 { path.move_to(point) } else { path.line_to(point) };
                    }
                    if name == "polygon" {
                        path.close();
                    }
                }
                _ => return None,
            }
            if !path.is_empty() {
                pen.draw(path, &mut out.shapes);
            }
            if !single {
                pens.push(pen);
            }
        }
        let good = |side: f32| (1.0..10_000.0).contains(&side);
        (pens.len() == 1 && good(out.size.0) && good(out.size.1) && !out.shapes.is_empty()).then_some(out)
    }

    /// A disc that fills its square.
    pub fn disc() -> Self {
        Self::parse("<svg viewBox=\"0 0 2 2\"><circle cx=\"1\" cy=\"1\" r=\"1\"/></svg>").expect("it is one of those that are read")
    }

    /// The colour it has, if that is one alone.
    pub fn color(&self) -> Option<Rgba> {
        let first = self.shapes.first()?.color;
        self.shapes.iter().all(|s| s.color == first).then_some(first)
    }

    /// Draws it within a square of so many pixels, in one colour if there is a tint.
    pub fn draw(&self, side: u32, tint: Option<Rgba>) -> Raster {
        let side = side.min(MOST);
        let scale = side as f32 / self.size.0.max(self.size.1);
        // In the middle of the square, if it is none itself.
        let whole = Transform::new(scale, 0.0, 0.0, scale, (side as f32 - self.size.0 * scale) / 2.0, (side as f32 - self.size.1 * scale) / 2.0);
        let mut canvas = Canvas::new(side, side);
        for shape in &self.shapes {
            let style = match shape.how {
                How::Fill(rule) => Style::Fill(rule),
                How::Line { width, cap, join, miter } => Style::Stroke(*Stroke::new(width).cap(cap).join(join).miter_limit(miter)),
            };
            let color = Paint::Solid(tint.unwrap_or(shape.color).map(|v| v as f32 / 255.0));
            canvas.paint(&shape.path, style, shape.transform.then(&whole), &color, Transform::IDENTITY);
        }
        canvas.picture()
    }
}

impl Pen {
    fn with(mut self, attributes: &[(&str, &str)]) -> Option<Self> {
        for &(name, value) in attributes {
            match name {
                "fill" => self.fill = color(value)?,
                "stroke" => self.stroke = color(value)?,
                "fill-opacity" => self.fill_opacity = measure(value)?,
                "stroke-opacity" => self.stroke_opacity = measure(value)?,
                "stroke-width" => self.width = measure(value)?,
                "stroke-miterlimit" => self.miter = measure(value)?,
                "fill-rule" => self.rule = if value == "evenodd" { Fill::EvenOdd } else { Fill::NonZero },
                "stroke-linecap" => {
                    self.cap = match value {
                        "round" => Cap::Round,
                        "square" => Cap::Square,
                        _ => Cap::Butt,
                    }
                }
                "stroke-linejoin" => {
                    self.join = match value {
                        "round" => Join::Round,
                        "bevel" => Join::Bevel,
                        _ => Join::Miter,
                    }
                }
                "transform" => {
                    let values = value.trim().strip_prefix("matrix(")?.strip_suffix(')')?;
                    let [a, b, c, d, e, f] = numbers(values)?[..] else { return None };
                    self.transform = Transform::new(a, b, c, d, e, f).then(&self.transform);
                }
                // These change what is seen, in ways that are not drawn here.
                "style" | "class" | "opacity" | "filter" | "mask" | "clip-path" | "stroke-dasharray" | "display" | "visibility" => {
                    if !matches!((name, value), ("opacity", "1") | ("stroke-dasharray", "none")) {
                        return None;
                    }
                }
                _ => {}
            }
        }
        Some(self)
    }

    fn draw(&self, path: Vec<Command>, out: &mut Vec<Shape>) {
        let with = |[r, g, b]: [u8; 3], opacity: f32| [r, g, b, (opacity.clamp(0.0, 1.0) * 255.0).round() as u8];
        if let Some(color) = self.fill {
            out.push(Shape { path: path.clone(), transform: self.transform, color: with(color, self.fill_opacity), how: How::Fill(self.rule) });
        }
        if let Some(color) = self.stroke.filter(|_| self.width > 0.0) {
            let how = How::Line { width: self.width, cap: self.cap, join: self.join, miter: self.miter };
            out.push(Shape { path, transform: self.transform, color: with(color, self.stroke_opacity), how });
        }
    }
}

fn hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Names and values. One without the other is a mistake.
fn attributes_of(mut text: &str) -> Option<Vec<(&str, &str)>> {
    let mut out = Vec::new();
    while !text.trim_start().is_empty() {
        let (name, rest) = text.trim_start().split_once('=')?;
        let rest = rest.trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, rest) = rest[1..].split_once(quote)?;
        out.push((name.trim_end(), value));
        text = rest;
    }
    Some(out)
}

fn measure(text: &str) -> Option<f32> {
    let text = text.trim();
    text.strip_suffix("px").unwrap_or(text).parse().ok().filter(|v: &f32| v.abs() < 100_000.0)
}

fn numbers(text: &str) -> Option<Vec<f32>> {
    text.split(|c: char| c == ',' || c.is_whitespace()).filter(|t| !t.is_empty()).map(measure).collect()
}

/// Nothing at all for a colour that is not known, and nothing within for `none`.
fn color(text: &str) -> Option<Option<[u8; 3]>> {
    let digits = match text.trim() {
        "none" | "transparent" => return Some(None),
        "black" => "000000",
        "white" => "ffffff",
        other => other.strip_prefix('#')?,
    };
    let value = u32::from_str_radix(digits, 16).ok()?;
    let [_, r, g, b] = value.to_be_bytes();
    match digits.len() {
        6 => Some(Some([r, g, b])),
        3 => Some(Some([value >> 8, value >> 4 & 15, value & 15].map(|v| v as u8 * 17))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(raster: &Raster, x: u32, y: u32) -> &[u8] {
        let at = 4 * (y * raster.width + x) as usize;
        &raster.data[at..at + 4]
    }

    /// As Qt writes them.
    const CLOSE: &str = r##"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<svg viewBox="0 0 50 50"
 xmlns="http://www.w3.org/2000/svg" version="1.2" baseProfile="tiny">
<title>Qt SVG Document</title>
<defs>
</defs>
<g fill="none" stroke="black" stroke-width="1" fill-rule="evenodd" stroke-linecap="square" stroke-linejoin="bevel" >
<g fill="#ff98a2" fill-opacity="1" stroke="none" transform="matrix(2.5,0,0,2.5,2.5,2.5)"
font-family="Noto Sans" font-size="10" >
<circle cx="9" cy="9" r="9"/>
</g>
<g fill="none" stroke="#272c31" stroke-opacity="1" stroke-width="1.01" stroke-linecap="round" transform="matrix(2.5,0,0,2.5,2.5,2.5)" >
<polyline fill="none" vector-effect="none" points="5,5 13,13 " />
<polyline fill="none" vector-effect="none" points="13,5 5,13 " />
</g>
</g>
</svg>"##;

    #[test]
    fn a_button_is_drawn_as_the_desktop_has_it() {
        let drawing = Drawing::parse(CLOSE).unwrap();
        assert_eq!((drawing.shapes.len(), drawing.color()), (3, None));
        for side in [20, 40, 50] {
            let raster = drawing.draw(side, None);
            assert_eq!((raster.width, raster.height), (side, side));
            assert_eq!(pixel(&raster, 0, 0)[3], 0, "nothing outside the disc");
            assert_eq!(pixel(&raster, side / 2, side / 5), [0xff, 0x98, 0xa2, 255]);
        }
        assert_eq!(pixel(&drawing.draw(50, None), 25, 25), [0x27, 0x2c, 0x31, 255]);
        let tinted = drawing.draw(50, Some([1, 2, 3, 128]));
        assert_eq!(pixel(&tinted, 25, 10), [1, 2, 3, 128]);
    }

    #[test]
    fn a_symbol_has_one_colour() {
        let symbol = Drawing::parse(r##"<svg xmlns="http://www.w3.org/2000/svg" width="16px" height="16px"><path d="m 4 10 h 8 v 2 h -8 z" fill="#2e3436"/></svg>"##).unwrap();
        assert_eq!(symbol.color(), Some([0x2e, 0x34, 0x36, 255]));
        let raster = symbol.draw(16, Some([9, 8, 7, 255]));
        assert_eq!((pixel(&raster, 4, 10), pixel(&raster, 4, 9)[3], pixel(&raster, 12, 10)[3]), (&[9, 8, 7, 255][..], 0, 0));
        assert_eq!(pixel(&Drawing::disc().draw(24, Some([5; 4])), 12, 12), [5; 4]);
    }

    #[test]
    fn what_is_not_understood_is_refused_whole() {
        let within = |text: &str| Drawing::parse(&format!("<svg viewBox=\"0 0 9 9\"><path d=\"M0 0h9v9z\"/>{text}</svg>"));
        assert!(within("").is_some());
        for bad in ["<image href=\"x.png\"/>", "<use href=\"#a\"/>", "<text>a</text>", "<g opacity=\"0.5\"></g>", "<g transform=\"rotate(9)\"></g>", "<path d=\"M0 0 bad\"/>", "<path fill=\"url(#g)\" d=\"M0 0h1\"/>", "<g>", "</g></g>", "<circle r=\"1e30\"/>", "<circle r=1/>"] {
            assert!(within(bad).is_none(), "{bad}");
        }
        for bad in ["", "<svg", "<svg></svg>", "<svg viewBox=\"0 0 0 0\"><path d=\"M0 0h9\"/></svg>", "not a drawing"] {
            assert!(Drawing::parse(bad).is_none(), "{bad}");
        }
        assert!(Drawing::parse(&CLOSE.repeat(100)).is_none());
    }
}
