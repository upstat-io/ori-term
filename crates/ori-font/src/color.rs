//! Glyphs painted from the `COLR` table: solid layers in version 0, and a graph
//! of gradients, transforms and composites in version 1.

mod blend;
pub(crate) mod gradient;

use crate::face::Face;
use crate::image::{Content, Raster};
use blend::{Rgba, blend};
use gradient::Paint;
use harfrust::font::glyph::color::{Brush, Color, ColorGlyph, CompositeMode, PaintSink};
use harfrust::font::glyph::outline::{DrawMemory, DrawOptions, PathSink};
use harfrust::{Font, GlyphId};
use read_fonts::types::{BoundingBox, Matrix};
use swash::zeno::{self, Command, Fill, Mask, Vector};

/// Paints a glyph, or `None` if it leaves no ink.
pub(crate) fn draw(face: &Face, glyph: &ColorGlyph<'_>, size: f32, shift: f32, foreground: [u8; 4]) -> Option<Raster> {
    /// How far from the pen a glyph may reach, in ems. It bounds the memory
    /// that a fill without a clip can take.
    const REACH: f32 = 4.0;
    let scale = size / face.font.units_per_em().max(1) as f32;
    let slant = face.skew.map_or(0.0, |degrees| degrees.to_radians().tan());
    // Fonts measure upwards and images downwards.
    let base = Matrix { xx: scale, xy: scale * slant, yx: 0.0, yy: -scale, dx: shift, dy: 0.0 };
    let reach = (size * REACH).ceil() as i32;
    let mut canvas = Canvas {
        font: &face.font,
        palette: face.font.palettes().get(0).map_or(&[], |p| p.colors()),
        foreground,
        transforms: vec![base],
        clips: vec![Clip { area: Area { left: -reach, top: -reach, right: reach, bottom: reach }, cover: None }],
        layers: vec![Layer::default()],
    };
    glyph.paint(&mut canvas).ok()?;
    canvas.layers.pop()?.finish()
}

/// Whole pixels, with the baseline at zero and rows counted downwards.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Area {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Area {
    fn width(self) -> usize {
        (self.right - self.left).max(0) as usize
    }

    fn height(self) -> usize {
        (self.bottom - self.top).max(0) as usize
    }

    fn is_empty(self) -> bool {
        self.width() == 0 || self.height() == 0
    }

    fn intersect(self, other: Self) -> Self {
        Self { left: self.left.max(other.left), top: self.top.max(other.top), right: self.right.min(other.right), bottom: self.bottom.min(other.bottom) }
    }

    fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self { left: self.left.min(other.left), top: self.top.min(other.top), right: self.right.max(other.right), bottom: self.bottom.max(other.bottom) }
    }

    /// Where a pixel is stored, if it is inside.
    fn index(self, x: i32, y: i32) -> Option<usize> {
        let inside = (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y);
        inside.then(|| (y - self.top) as usize * self.width() + (x - self.left) as usize)
    }

    fn pixels(self) -> impl Iterator<Item = (i32, i32)> {
        (self.top..self.bottom).flat_map(move |y| (self.left..self.right).map(move |x| (x, y)))
    }
}

struct Clip {
    area: Area,
    /// Coverage of each pixel in the area, all of it if absent.
    cover: Option<Vec<u8>>,
}

impl Clip {
    fn cover(&self, index: usize) -> f32 {
        self.cover.as_ref().map_or(1.0, |c| c[index] as f32 / 255.0)
    }
}

/// An image that grows to hold what is painted on it.
#[derive(Default)]
struct Layer {
    area: Area,
    pixels: Vec<Rgba>,
}

impl Layer {
    fn grow(&mut self, area: Area) {
        let area = self.area.union(area);
        if area == self.area {
            return;
        }
        let mut pixels = vec![[0.0; 4]; area.width() * area.height()];
        if !self.area.is_empty() {
            for (y, row) in (self.area.top..).zip(self.pixels.chunks(self.area.width())) {
                let start = area.index(self.area.left, y).expect("the old area is inside the new one");
                pixels[start..start + row.len()].copy_from_slice(row);
            }
        }
        *self = Self { area, pixels };
    }

    fn get(&self, x: i32, y: i32) -> Rgba {
        self.area.index(x, y).map_or([0.0; 4], |i| self.pixels[i])
    }

    /// The part with ink, as bytes with straight alpha.
    fn finish(self) -> Option<Raster> {
        let alpha = |p: &Rgba| (p[3] * 255.0).round() as u8;
        let ink = self.area.pixels().zip(&self.pixels).filter(|(_, p)| alpha(p) > 0);
        let area = ink.fold(Area::default(), |area, ((x, y), _)| area.union(Area { left: x, top: y, right: x + 1, bottom: y + 1 }));
        if area.is_empty() {
            return None;
        }
        let mut data = Vec::with_capacity(area.width() * area.height() * 4);
        for (x, y) in area.pixels() {
            let pixel = self.get(x, y);
            match alpha(&pixel) {
                0 => data.extend([0; 4]),
                a => data.extend([0, 1, 2].map(|i| (pixel[i] / pixel[3] * 255.0).round() as u8).into_iter().chain([a])),
            }
        }
        Some(Raster { content: Content::Color, left: area.left, top: -area.top, width: area.width() as u32, height: area.height() as u32, data })
    }
}

struct Canvas<'a> {
    font: &'a Font,
    palette: &'a [Color],
    foreground: [u8; 4],
    /// From font units to pixels.
    transforms: Vec<Matrix<f32>>,
    clips: Vec<Clip>,
    layers: Vec<Layer>,
}

/// The stacks start with one entry and the paint graph pops only what it pushed.
const BALANCED: &str = "pushes and pops are balanced";

impl Canvas<'_> {
    fn transform(&self) -> Matrix<f32> {
        *self.transforms.last().expect(BALANCED)
    }

    fn clip(&self) -> &Clip {
        self.clips.last().expect(BALANCED)
    }

    /// A palette entry, premultiplied. An index of 0xffff is the text colour.
    fn color(&self, index: u16, alpha: f32) -> Rgba {
        let [r, g, b, a] = match self.palette.get(index as usize) {
            _ if index == 0xffff => self.foreground,
            Some(c) => [c.red, c.green, c.blue, c.alpha],
            None => [0; 4],
        }
        .map(|v| v as f32 / 255.0);
        let alpha = a * alpha.clamp(0.0, 1.0);
        [r * alpha, g * alpha, b * alpha, alpha]
    }

    fn push_path(&mut self, path: &[Command]) {
        /// Pixels from the pen beyond which only a broken font draws.
        const LIMIT: f32 = 30_000.0;
        let bounds = zeno::bounds(path, Fill::NonZero, None);
        let sane = [bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y].iter().all(|v| v.abs() < LIMIT);
        let clip = self.clip();
        let area = if sane {
            clip.area.intersect(Area {
                left: bounds.min.x.floor() as i32,
                top: bounds.min.y.floor() as i32,
                right: bounds.max.x.ceil() as i32,
                bottom: bounds.max.y.ceil() as i32,
            })
        } else {
            Area::default()
        };
        let mut cover = vec![0; area.width() * area.height()];
        if !area.is_empty() {
            let offset = Vector::new(-area.left as f32, -area.top as f32);
            Mask::new(path).size(area.width() as u32, area.height() as u32).offset(offset).render_into(&mut cover, None);
            if clip.cover.is_some() {
                for ((x, y), value) in area.pixels().zip(&mut cover) {
                    let outer = clip.area.index(x, y).map_or(0.0, |i| clip.cover(i));
                    *value = (*value as f32 * outer).round() as u8;
                }
            }
        }
        self.clips.push(Clip { area, cover: Some(cover) });
    }
}

impl PaintSink for Canvas<'_> {
    fn push_transform(&mut self, transform: Matrix<f32>) {
        self.transforms.push(self.transform() * transform);
    }

    fn pop_transform(&mut self) {
        self.transforms.pop();
    }

    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let mut path = Path { transform: self.transform(), commands: Vec::new() };
        if let Some(outline) = self.font.outline_glyphs().get(glyph) {
            // A broken outline leaves an empty clip, which hides its layer only.
            if outline.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut path).is_err() {
                path.commands.clear();
            }
        }
        self.push_path(&path.commands);
    }

    fn push_clip_box(&mut self, clip: BoundingBox<f32>) {
        let mut path = Path { transform: self.transform(), commands: Vec::new() };
        path.move_to(clip.x_min, clip.y_min);
        path.line_to(clip.x_max, clip.y_min);
        path.line_to(clip.x_max, clip.y_max);
        path.line_to(clip.x_min, clip.y_max);
        path.close();
        self.push_path(&path.commands);
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, brush: Brush<'_>) {
        let Some(back) = invert(self.transform()) else { return };
        let paint = Paint::new(&brush, |index, alpha| self.color(index, alpha));
        let clip = self.clips.last().expect(BALANCED);
        let layer = self.layers.last_mut().expect(BALANCED);
        layer.grow(clip.area);
        for (index, (x, y)) in clip.area.pixels().enumerate() {
            let cover = clip.cover(index);
            if cover == 0.0 {
                continue;
            }
            let (u, v) = back.transform(x as f32 + 0.5, y as f32 + 0.5);
            let source = paint.color(u, v).map(|c| c * cover);
            let at = layer.area.index(x, y).expect("the layer holds the clip");
            layer.pixels[at] = blend(CompositeMode::SrcOver, source, layer.pixels[at]);
        }
    }

    fn push_layer(&mut self, _: CompositeMode) {
        // The clip cuts the finished layer. Cutting what is painted on it as
        // well would thin the edges twice.
        let area = self.clip().area;
        self.clips.push(Clip { area, cover: None });
        self.layers.push(Layer::default());
    }

    fn pop_layer_with_mode(&mut self, mode: CompositeMode) {
        self.clips.pop();
        let source = self.layers.pop().expect(BALANCED);
        let clip = self.clips.last().expect(BALANCED);
        let backdrop = self.layers.last_mut().expect(BALANCED);
        let area = source.area.union(backdrop.area).intersect(clip.area);
        backdrop.grow(area);
        for (x, y) in area.pixels() {
            let cover = clip.cover(clip.area.index(x, y).expect("the area is inside the clip"));
            let below = &mut backdrop.pixels[backdrop.area.index(x, y).expect("the backdrop holds the area")];
            let mixed = blend(mode, source.get(x, y), *below);
            *below = std::array::from_fn(|i| below[i] + (mixed[i] - below[i]) * cover);
        }
    }
}

fn invert(m: Matrix<f32>) -> Option<Matrix<f32>> {
    let scale = 1.0 / (m.xx * m.yy - m.xy * m.yx);
    scale.is_finite().then(|| Matrix {
        xx: m.yy * scale,
        xy: -m.xy * scale,
        yx: -m.yx * scale,
        yy: m.xx * scale,
        dx: (m.xy * m.dy - m.yy * m.dx) * scale,
        dy: (m.yx * m.dx - m.xx * m.dy) * scale,
    })
}

/// Collects an outline in pixels.
struct Path {
    transform: Matrix<f32>,
    commands: Vec<Command>,
}

impl Path {
    fn point(&self, x: f32, y: f32) -> Vector {
        self.transform.transform(x, y).into()
    }
}

impl PathSink for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        self.commands.push(Command::MoveTo(self.point(x, y)));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.commands.push(Command::LineTo(self.point(x, y)));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.commands.push(Command::QuadTo(self.point(cx, cy), self.point(x, y)));
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.commands.push(Command::CurveTo(self.point(ax, ay), self.point(bx, by), self.point(x, y)));
    }

    fn close(&mut self) {
        self.commands.push(Command::Close);
    }
}
