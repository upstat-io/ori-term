//! Paths in colours and gradients, laid one over the other: the buttons of windows, and the
//! outlines that programs load.

pub use crate::color::gradient::{Paint, Shape};
use crate::image::{Content, Raster};
pub use harfrust::font::glyph::color::Extend;
pub use read_fonts::types::Point;
use swash::zeno::Mask;
pub use swash::zeno::{Cap, Command, Fill, Join, Stroke, Style, Transform, Vector};

pub struct Canvas {
    width: u32,
    height: u32,
    /// Multiplied by their alpha.
    pixels: Vec<[f32; 4]>,
    cover: Vec<u8>,
    clip: Option<Vec<u8>>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        let count = width as usize * height as usize;
        Self { width, height, pixels: vec![[0.0; 4]; count], cover: vec![0; count], clip: None }
    }

    fn cover(&mut self, path: &[Command], style: Style, transform: Transform) {
        self.cover.fill(0);
        Mask::new(path).style(style).transform(Some(transform)).size(self.width, self.height).render_into(&mut self.cover, None);
    }

    /// Holds what is painted from now on within a path, and no longer within the one before.
    pub fn clip(&mut self, path: &[Command], rule: Fill, transform: Transform) {
        self.cover(path, Style::Fill(rule), transform);
        self.clip = Some(self.cover.clone());
    }

    pub fn unclip(&mut self) {
        self.clip = None;
    }

    /// Paints a path in colours that are not multiplied by their alpha. `inner` leads from
    /// pixels to where a gradient lies, and is of no matter to a plain colour.
    pub fn paint(&mut self, path: &[Command], style: Style, transform: Transform, paint: &Paint, inner: Transform) {
        self.cover(path, style, transform);
        if let Some(clip) = &self.clip {
            for (cover, clip) in self.cover.iter_mut().zip(clip) {
                *cover = ((u32::from(*cover) * u32::from(*clip) + 127) / 255) as u8;
            }
        }
        for (at, (pixel, cover)) in self.pixels.iter_mut().zip(&self.cover).enumerate().filter(|(_, (_, c))| **c > 0) {
            let [r, g, b, a] = match paint {
                Paint::Solid(color) => *color,
                Paint::Gradient { .. } => {
                    let (x, y) = (at as u32 % self.width, at as u32 / self.width);
                    let point = inner.transform_point(Vector::new(x as f32 + 0.5, y as f32 + 0.5));
                    paint.color(point.x, point.y)
                }
            };
            let alpha = a * *cover as f32 / 255.0;
            let over = [r * alpha, g * alpha, b * alpha, alpha];
            *pixel = std::array::from_fn(|i| over[i] + pixel[i] * (1.0 - alpha));
        }
    }

    pub fn picture(self) -> Raster {
        let straight = |p: [f32; 4]| [p[0] / p[3].max(1e-6), p[1] / p[3].max(1e-6), p[2] / p[3].max(1e-6), p[3]].map(|v| (v * 255.0).round() as u8);
        self.raster(Content::Color, |pixels| pixels.into_iter().flat_map(straight).collect())
    }

    /// How much was painted, whatever the colours were.
    pub fn mask(self) -> Raster {
        self.raster(Content::Mask, |pixels| pixels.into_iter().map(|p| (p[3] * 255.0).round() as u8).collect())
    }

    fn raster(self, content: Content, data: impl FnOnce(Vec<[f32; 4]>) -> Vec<u8>) -> Raster {
        Raster { content, left: 0, top: 0, width: self.width, height: self.height, data: data(self.pixels) }
    }
}
