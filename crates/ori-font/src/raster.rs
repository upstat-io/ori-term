//! Glyph images.

use crate::color;
use crate::face::Face;
use crate::image::{Content, Raster};
use swash::scale::image::Content as SwashContent;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Angle, Format, Transform, Vector};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Antialias {
    #[default]
    Grey,
    /// Red, green and blue are sampled a third of a pixel apart.
    Subpixel,
    /// The same, for panels wired blue first.
    SubpixelBgr,
}

pub struct Rasterizer {
    context: ScaleContext,
    /// Red, green, blue and alpha for the parts of a colour glyph that take
    /// the colour of the text.
    pub foreground: [u8; 4],
}

impl Default for Rasterizer {
    /// Grey shows on light and dark backgrounds alike.
    fn default() -> Self {
        Self { context: ScaleContext::default(), foreground: [128, 128, 128, 255] }
    }
}

impl Rasterizer {
    /// Draws a glyph at a size in pixels, moved right by a fraction of one.
    /// `None` means it has no image, as for a space.
    pub fn draw(&mut self, face: &Face, glyph: u16, size: f32, shift: f32, hint: bool, antialias: Antialias) -> Option<Raster> {
        self.render(face, glyph, size, shift, hint, antialias, 1.0)
    }

    /// The same twice as wide, but for one in colours, which stays as it is.
    pub fn draw_wide(&mut self, face: &Face, glyph: u16, size: f32, shift: f32, hint: bool, antialias: Antialias) -> Option<Raster> {
        self.render(face, glyph, size, shift, hint, antialias, 2.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn render(&mut self, face: &Face, glyph: u16, size: f32, shift: f32, hint: bool, antialias: Antialias, across: f32) -> Option<Raster> {
        if let Some(painted) = face.font.color_glyphs().get(glyph.into()) {
            return color::draw(face, &painted, size, shift, self.foreground);
        }
        /// How much heavier a synthesized bold is, as a share of the size.
        const BOLD: f32 = 1.0 / 36.0;
        let variations = face.variations.iter().map(|v| (swash::tag_from_bytes(&v.axis), v.value));
        let scaler = self.context.builder(face.swash()?).size(size).hint(hint && face.skew.is_none());
        // An axis that is not set would stay as the font before this one had it.
        let mut scaler = scaler.normalized_coords(None::<i16>).variations(variations).build();
        let format = match antialias {
            Antialias::Grey => Format::Alpha,
            Antialias::Subpixel => Format::Subpixel,
            Antialias::SubpixelBgr => Format::subpixel_bgra(),
        };
        let mut render = Render::new(&[Source::ColorBitmap(StrikeWith::BestFit), Source::Outline, Source::Bitmap(StrikeWith::BestFit)]);
        render.format(format).offset(Vector::new(shift, 0.0));
        if face.embolden {
            render.embolden(size * BOLD);
        }
        let slant = face.skew.map(|degrees| Transform::skew(Angle::from_degrees(degrees), Angle::ZERO));
        // The outline, so that its edges are as sharp as those of any letter.
        let stretch = (across != 1.0).then(|| Transform::scale(across, 1.0));
        render.transform(match (slant, stretch) {
            (Some(slant), Some(stretch)) => Some(slant.then(&stretch)),
            (slant, stretch) => slant.or(stretch),
        });
        let image = render.render(&mut scaler, glyph)?;
        let place = image.placement;
        if place.width == 0 || place.height == 0 {
            return None;
        }
        let content = match image.content {
            SwashContent::Mask => Content::Mask,
            SwashContent::SubpixelMask => Content::Subpixel,
            SwashContent::Color => Content::Color,
        };
        Some(Raster { content, left: place.left, top: place.top, width: place.width, height: place.height, data: image.data })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::face::Variation;
    use crate::library::{Font, Fonts, Options, Style};
    use fontique::Blob;
    use std::sync::Arc;

    fn draw(text: &str, antialias: Antialias) -> Option<Raster> {
        let mut fonts = Fonts::new(Options::default(), Options::default());
        let mut glyphs = Vec::new();
        fonts.shape(text, (Font::Mono, Style::default()), false, &mut glyphs);
        Rasterizer::default().draw(fonts.face(glyphs[0].face), glyphs[0].id, 32.0, 0.0, false, antialias)
    }

    #[test]
    fn a_letter_has_ink_where_it_should() {
        let image = draw("l", Antialias::Grey).unwrap();
        assert_eq!(image.content, Content::Mask);
        assert_eq!(image.data.len(), (image.width * image.height) as usize);
        assert!(image.top > 15 && image.height > 15 && image.data.contains(&255));
        assert!(draw(" ", Antialias::Grey).is_none());
    }

    fn face(data: &'static [u8], variations: Vec<Variation>) -> Face {
        Face::new(Blob::new(Arc::new(data)), 0, variations).unwrap()
    }

    fn paint(face: &Face, c: char, size: f32) -> Option<Raster> {
        let glyph = face.font.charmap().map_unicode(c).unwrap().to_u32() as u16;
        Rasterizer::default().draw(face, glyph, size, 0.0, false, Antialias::Grey)
    }

    fn emoji(c: char, size: f32) -> Raster {
        paint(&face(include_bytes!("../tests/fonts/emoji.ttf"), Vec::new()), c, size).unwrap()
    }

    /// A glyph of the test font for paints, which are 1000 units to the em.
    fn sample(c: char, variations: Vec<Variation>) -> Option<Raster> {
        paint(&face(include_bytes!("../tests/fonts/paints.ttf"), variations), c, 100.0)
    }

    impl Raster {
        /// The pixel right of the pen and above the baseline.
        fn at(&self, x: i32, y: i32) -> [u8; 4] {
            let (column, row) = (x - self.left, self.top - 1 - y);
            if !(0..self.width as i32).contains(&column) || !(0..self.height as i32).contains(&row) {
                return [0; 4];
            }
            let at = (row * self.width as i32 + column) as usize * 4;
            self.data[at..at + 4].try_into().unwrap()
        }
    }

    fn near(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3)
    }

    #[test]
    fn a_grinning_face_is_yellow_and_sits_on_the_line() {
        for size in [12.0, 20.0, 32.0, 64.0] {
            let image = emoji('😀', size);
            assert_eq!(image.content, Content::Color);
            assert_eq!(image.data.len(), (image.width * image.height * 4) as usize);
            let (width, height) = (image.width as f32 / size, image.height as f32 / size);
            assert!((1.0..1.25).contains(&width) && (1.0..1.25).contains(&height), "{width} by {height} at {size}");
            let below = image.height as i32 - image.top;
            assert!(image.left >= 0 && (0.1..0.3).contains(&(below as f32 / size)), "{below} below the line at {size}");
            let solid: Vec<_> = image.data.chunks(4).filter(|p| p[3] == 255).collect();
            let yellow = solid.iter().filter(|p| p[0] > 180 && p[1] > 110 && p[2] < 130).count();
            assert!(solid.len() * 2 > image.data.len() / 4, "{} solid pixels at {size}", solid.len());
            assert!(yellow * 2 > solid.len(), "{yellow} of {} pixels are yellow at {size}", solid.len());
        }
    }

    #[test]
    fn the_german_flag_has_its_stripes_in_order() {
        let face = face(include_bytes!("../tests/fonts/emoji.ttf"), Vec::new());
        let mut buffer = harfrust::Buffer::new();
        buffer.push_str("🇩🇪");
        buffer.guess_segment_properties();
        harfrust::shape(&harfrust::ShaperFont::new(&face.font), &mut buffer, harfrust::ShapeOptions::new()).unwrap();
        let glyph = buffer.glyph_infos()[0].glyph_id as u16;
        let image = Rasterizer::default().draw(&face, glyph, 20.0, 0.0, false, Antialias::Grey).unwrap();
        let stripe = |sixths: i32| image.at(image.left + image.width as i32 / 2, image.top - image.height as i32 * sixths / 6 - 1);
        let (black, red, gold) = (stripe(1), stripe(3), stripe(5));
        assert!(black[0] < 80 && black[1] < 80 && black[2] < 80, "{black:?}");
        assert!(red[0] > 180 && red[1] < 80 && red[2] < 80, "{red:?}");
        assert!(gold[0] > 200 && gold[1] > 150 && gold[2] < 100, "{gold:?}");
    }

    #[test]
    fn edges_keep_their_colour_and_fade_in_alpha_only() {
        // The heart is red to its rim, so a darkened edge is one that was
        // left multiplied by its alpha.
        let image = emoji('❤', 24.0);
        let edge: Vec<_> = image.data.chunks(4).filter(|p| (30..200).contains(&p[3])).collect();
        assert!(edge.len() > 20);
        assert!(edge.iter().all(|p| p[0] > 170 && p[1] < 110), "{edge:?}");
    }

    #[test]
    fn a_letter_looks_the_same_whichever_variable_font_was_drawn_before() {
        let optical = |variations| face(include_bytes!("../tests/fonts/optical.ttf"), variations);
        let (plain, other) = (optical(Vec::new()), optical(vec![Variation { axis: *b"opsz", value: 72.0 }]));
        let glyph = plain.font.charmap().map_unicode('a').unwrap().to_u32() as u16;
        let mut rasterizer = Rasterizer::default();
        let mut draw = |face| rasterizer.draw(face, glyph, 40.0, 0.0, false, Antialias::Grey).unwrap();
        let [first, between, last] = [&plain, &other, &plain].map(&mut draw);
        assert_ne!(first.data, between.data);
        assert_eq!(first.data, last.data);
    }

    #[test]
    fn a_fraction_of_a_pixel_moves_the_image() {
        let face = face(include_bytes!("../tests/fonts/emoji.ttf"), Vec::new());
        let glyph = face.font.charmap().map_unicode('❤').unwrap().to_u32() as u16;
        let draw = |shift| Rasterizer::default().draw(&face, glyph, 20.0, shift, false, Antialias::Grey).unwrap();
        let (still, whole) = (draw(0.0), draw(1.0));
        assert_ne!(still.data, draw(0.5).data);
        assert_eq!((still.left + 1, still.top, &still.data), (whole.left, whole.top, &whole.data));
    }

    #[test]
    fn every_kind_of_paint_puts_its_colours_in_place() {
        const CLEAR: [u8; 4] = [0; 4];
        const RED: [u8; 4] = [255, 0, 0, 255];
        const LINEN: [u8; 4] = [250, 240, 230, 255];
        const SLATE: [u8; 4] = [47, 79, 79, 255];
        const YELLOW: [u8; 4] = [255, 220, 1, 255];
        const SKY: [u8; 4] = [104, 199, 232, 255];
        const VIOLET: [u8; 4] = [238, 130, 238, 255];
        type Points = &'static [(i32, i32, [u8; 4])];
        let cases: [(&str, char, Points); 10] = [
            ("linear, repeated", '\u{f0501}', &[(15, 50, [255, 254, 254, 255]), (30, 50, RED), (31, 50, [13, 135, 13, 255])]),
            ("radial, one centre", '\u{f0503}', &[(16, 76, [6, 131, 6, 255]), (29, 76, [255, 253, 253, 255]), (80, 50, RED)]),
            ("radial, two circles", '\u{f0506}', &[(5, 50, CLEAR), (29, 50, [0, 128, 0, 255]), (95, 50, RED), (95, 95, CLEAR)]),
            ("sweep", '\u{f0202}', &[(75, 61, LINEN), (69, 79, [128, 0, 128, 255]), (49, 80, SLATE), (75, 55, SLATE)]),
            ("source in", '\u{f0a05}', &[(48, 48, SKY), (20, 80, CLEAR), (80, 25, CLEAR)]),
            ("multiply", '\u{f0a17}', &[(48, 48, [104, 172, 1, 255]), (20, 80, YELLOW), (80, 25, SKY)]),
            ("translated", '\u{f0903}', &[(60, 70, [255, 165, 0, 179]), (49, 70, [0, 0, 255, 128])]),
            ("text colour", '\u{f0b06}', &[(50, 60, [128, 128, 128, 255])]),
            ("version 0 layers", '\u{f0e00}', &[(72, 82, RED), (51, 62, VIOLET)]),
            ("version 1 layers", '\u{f0e01}', &[(72, 82, RED), (51, 62, VIOLET)]),
        ];
        for (name, c, points) in cases {
            let image = sample(c, Vec::new()).expect(name);
            assert_eq!(image.content, Content::Color, "{name}");
            for &(x, y, expected) in points {
                let got = image.at(x, y);
                assert!(near(got, expected), "{name} at {x}, {y}: {got:?}, not {expected:?}");
            }
        }
    }

    #[test]
    fn a_clip_box_bounds_the_image() {
        let image = sample('\u{f0c04}', Vec::new()).unwrap();
        assert_eq!((image.left, image.top, image.width, image.height), (25, 75, 50, 50));
    }

    #[test]
    fn variations_move_a_paint() {
        let moved = sample('\u{f0903}', vec![Variation { axis: *b"TLDX", value: 100.0 }]).unwrap();
        assert!(near(moved.at(70, 70), [255, 165, 0, 179]), "{:?}", moved.at(70, 70));
        assert_eq!(moved.at(60, 70), [0; 4]);
    }

    #[test]
    fn a_colour_glyph_without_paint_shows_no_outline_instead() {
        // A gradient that covers nothing, and glyphs that contain each other.
        assert!(sample('\u{f1301}', Vec::new()).is_none());
        assert!(sample('\u{f1100}', Vec::new()).is_none());
    }

    #[test]
    fn subpixel_coverage_differs_between_channels() {
        let image = draw("/", Antialias::Subpixel).unwrap();
        assert_eq!(image.content, Content::Subpixel);
        assert_eq!(image.data.len(), (image.width * image.height * 4) as usize);
        assert!(image.data.chunks(4).any(|p| p[0] != p[2]));
    }
}
