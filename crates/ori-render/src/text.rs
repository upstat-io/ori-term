//! From characters to quads: shaping, glyph images and their atlases.

use crate::atlas::Atlas;
use crate::image::Pictures;
use crate::quad::{Fill, Quad, Rect, Rgba};
use crate::sprite::{self, Pattern};
use crate::words::{Kind, Words};
use ori_font::{Antialias, Apart, Content, Drawing, FaceId, Font, Fonts, Glyph, Metrics, Options, Raster, Rasterizer, Style};
use ori_vt::bidi::turns;
use ori_vt::block::Block;
use ori_vt::cell::LineSize;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Range;
use std::sync::Arc;
use unicode_bidi::ParagraphBidiInfo;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, PartialEq)]
pub struct TextOptions {
    pub font: Options,
    /// Those of the interface.
    pub interface: Options,
    pub antialias: Antialias,
    pub hint: bool,
    /// How thick lines under text are, as a share of what the font says.
    pub underline: f32,
    /// How wide a column is, as a share of the room that the font gives a letter. The letters
    /// stay as large as they are.
    pub letter_spacing: f32,
}

impl Default for TextOptions {
    fn default() -> Self {
        Self { font: Options::default(), interface: Options::default(), antialias: Antialias::default(), hint: false, underline: 1.0, letter_spacing: 1.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    /// `size` is the bits of a float; `shift` is in quarters of a pixel, and [`WIDE`] more for a
    /// glyph of double width.
    Glyph { face: FaceId, id: u16, size: u32, shift: u8 },
    Sprite { c: char, width: u16, height: u16, light: u16 },
    Underline { pattern: Pattern, width: u16, height: u16, thick: u16 },
    Ring { width: u16, height: u16, light: u16 },
    /// By the number of the drawing.
    Drawing { id: u64, side: u16, tint: Option<Rgba> },
}

/// A character that a program loaded, by its number. `ink` is the colour of the text for those
/// that have others too, and nothing for the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Loaded {
    id: u64,
    size: (u16, u16),
    ink: Option<[u8; 3]>,
}

/// Part of the shift, so that a glyph is looked up in as many steps as without it.
const WIDE: u8 = 1 << 2;

/// Mixes a key's few numbers. Every letter on show is looked up when its line changes, and the
/// standard hasher took a quarter of that. That one withstands text made to collide, which
/// these keys do not need: there are no more of them than the fonts have glyphs.
#[derive(Default)]
struct Mix(u64);

impl Mix {
    fn add(&mut self, number: u64) {
        self.0 = (self.0.rotate_left(5) ^ number).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

impl Hasher for Mix {
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|b| self.add(*b as u64));
    }

    fn write_u8(&mut self, n: u8) {
        self.add(n as u64);
    }

    fn write_u16(&mut self, n: u16) {
        self.add(n as u64);
    }

    fn write_u32(&mut self, n: u32) {
        self.add(n as u64);
    }

    fn write_u64(&mut self, n: u64) {
        self.add(n);
    }

    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }

    /// The table goes by the lowest and the highest bits, and only the high ones are mixed well.
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }
}

#[derive(Debug, Clone, Copy)]
struct Image {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    at: (u16, u16),
    fill: Fill,
}

/// Sizes of a grid's cell in whole pixels, all from the cell's top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cells {
    pub size: f32,
    pub width: i32,
    pub height: i32,
    pub baseline: i32,
    /// The thickness of a light line.
    pub light: i32,
    pub underline: i32,
    /// The thickness of a line under text.
    pub under: i32,
    pub strike: i32,
}

impl Cells {
    /// The thickness of a cursor that is a bar or a line, if the person wants this one. At 0
    /// it goes by the text.
    pub fn thin(&self, wanted: i32) -> i32 {
        if wanted > 0 { wanted } else { self.light + 1 }
    }

    /// The room for lines under text, which keep off the letters.
    fn below(&self) -> i32 {
        self.height - self.underline.min(self.baseline + 1)
    }

    /// The tops of two lines under text and how thick each is, with as much between them if there
    /// is room.
    pub(crate) fn double(&self) -> ([i32; 2], i32) {
        let (light, room) = (self.light, self.below());
        let (mut thick, mut apart, mut lower) = (light, light, self.underline + light);
        if self.under != light {
            thick = self.under.min(light.max((room - light) / 2));
            apart = thick.min(room - 2 * thick).max(light);
            lower = (self.underline + thick).max(self.height - room + thick + apart);
        }
        let lower = lower.min(self.height - thick);
        ([lower - thick - apart, lower], thick)
    }

    /// How high a patterned line under text is, and how thick.
    fn patterned(&self, pattern: Pattern) -> (i32, i32) {
        let wave = |thick: i32| thick * 3 + 1;
        match pattern {
            Pattern::Curly if self.under == self.light => (wave(self.light), self.light),
            Pattern::Curly => {
                // Flatter where there is no room to swing, but never straight.
                let room = self.below().max(wave(self.light));
                let thick = self.under.min(room - 2);
                (wave(thick).min(room), thick)
            }
            // Dots that are wider than half a column would run into each other.
            Pattern::Dotted => [self.under.min(self.light.max(self.width / 2)); 2].into(),
            Pattern::Dashed => (self.under, self.under),
        }
    }

    /// Those of a line whose letters are as large as said. An upper or a lower half has cells of
    /// the whole height.
    pub fn large(&self, size: LineSize) -> Self {
        match size {
            LineSize::Ordinary => *self,
            LineSize::Wide => Self { width: self.width * 2, ..*self },
            // Twice the pixels each, so that both kinds stand in the same columns.
            LineSize::Upper | LineSize::Lower => Self {
                size: self.size * 2.0,
                width: self.width * 2,
                height: self.height * 2,
                baseline: self.baseline * 2,
                light: self.light * 2,
                underline: self.underline * 2,
                under: self.under * 2,
                strike: self.strike * 2,
            },
        }
    }

    /// Those that the letters of a block are in, and where the first begins from the top left
    /// of the block.
    pub fn of(&self, block: &Block) -> (Self, (f32, i32)) {
        let (n, d) = block.part.unwrap_or((1, 1));
        let by = block.scale as f32 * n as f32 / d as f32;
        let all = |cell: i32, many: usize| cell * many as i32;
        let (width, height) = (all(self.width, block.columns()), all(self.height, block.rows()));
        let columns = block.text.width().max(1) as f32;
        // Text that is too long for its block gets smaller, and keeps the line it stands on.
        let fit = (width as f32 / (columns * self.width as f32 * by)).min(1.0);
        let scaled = |length: i32, by: f32| (length as f32 * by).round() as i32;
        let cells = Self {
            size: self.size * by * fit,
            width: scaled(self.width, by * fit).max(1),
            height: scaled(self.height, by).max(1),
            baseline: scaled(self.baseline, by),
            light: scaled(self.light, by).max(1),
            underline: scaled(self.underline, by),
            under: scaled(self.under, by).max(1),
            strike: scaled(self.strike, by),
        };
        let taken = columns * self.width as f32 * by * fit;
        let room = (width as f32 - taken).max(0.0).round() as i32;
        (cells, (block.across.before(room) as f32, block.down.before((height - cells.height).max(0))))
    }
}

/// Sizes of a line of text in whole pixels, from its top.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heights {
    pub height: i32,
    pub baseline: i32,
    /// The thickness of a light line.
    pub light: i32,
    pub underline: i32,
}

impl Heights {
    /// `line` stretches the height.
    fn of(m: &Metrics, line: f32) -> Self {
        let natural = m.ascent + m.descent + m.leading;
        let height = (natural * line).round().max(1.0);
        let baseline = ((height - natural + m.leading) / 2.0 + m.ascent).round();
        let light = m.stroke.round().max(1.0);
        let underline = (baseline - m.underline).round().min(height - light);
        Self { height: height as i32, baseline: baseline as i32, light: light as i32, underline: underline as i32 }
    }
}

/// A line of text that is shaped, for any size: lengths are fractions of that. It holds until
/// the options change, and is cheap to ask for again.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// From left to right.
    glyphs: Arc<[Glyph]>,
}

impl Line {
    pub fn width(&self) -> f32 {
        self.glyphs.iter().map(|g| g.advance).sum()
    }

    /// Where each letter begins in the text, in that order, with where its left edge is.
    pub fn stops(&self) -> Vec<(u32, f32)> {
        let mut pen = 0.0;
        let mut stops = Vec::with_capacity(self.glyphs.len());
        for letter in self.glyphs.chunk_by(|a, b| a.cluster == b.cluster) {
            stops.push((letter[0].cluster, pen));
            pen += letter.iter().map(|g| g.advance).sum::<f32>();
        }
        stops.sort_by_key(|s| s.0);
        stops
    }
}

/// Where the text of a run came from: the byte each cell's text starts at, with
/// its column, and the column after the last. Columns go down in one that runs from right
/// to left, and `end` is the one after its first letter.
pub struct Run<'a> {
    pub text: &'a str,
    pub style: Style,
    pub starts: &'a [(u32, u16)],
    pub end: u16,
    pub color: Rgba,
    pub leftwards: bool,
}

/// The fonts, the images made from them so far and programs' pictures. Quads point into these,
/// so all that is drawn together comes from one.
pub struct Text {
    fonts: Fonts,
    rasterizer: Rasterizer,
    options: TextOptions,
    /// The room that the font gives a letter, for the size 1, where columns are narrower than
    /// that, and else 0. A letter may stand out of its columns by as much.
    least: f32,
    words: Words,
    /// The glyph of each ASCII letter that stands alone, by style, where that is one. Pictures made of
    /// letters give each cell a colour of its own, and so ask for them one by one.
    alone: Vec<Option<Option<Glyph>>>,
    /// Everything that draws with this keeps a copy, so the count tells when one is gone.
    users: Arc<()>,
    most: usize,
    images: HashMap<Key, Option<Image>, BuildHasherDefault<Mix>>,
    /// Apart from those, so that no letter pays for these when it is looked up.
    loaded: HashMap<Loaded, Option<Image>, BuildHasherDefault<Mix>>,
    masks: Atlas,
    colors: Atlas,
    pictures: Pictures,
    generation: u64,
    full: bool,
    /// How many frames were built since the atlases were empty.
    frames: u32,
}

/// Quads keep places in an atlas in 16 bits.
const MOST: u32 = 1 << 15;
/// An atlas that is full again within so few frames is too small for what is on show, in all
/// windows by turns. To empty it for each of them would draw every letter anew each time.
const FEW: u32 = 8;

/// How much wider than high letters are made.
const fn across(twice: bool) -> f32 {
    if twice { 2.0 } else { 1.0 }
}

fn least(fonts: &Fonts, options: &TextOptions) -> f32 {
    if options.letter_spacing < 1.0 { fonts.metrics(1.0).advance } else { 0.0 }
}

/// How large a letter is drawn that is wider than its columns, and how far from their left side,
/// where `own` is the room that the font would give it. Apart, as letters seldom are.
#[cold]
fn fit(advance: f32, room: f32, own: f32) -> (f32, f32) {
    let most = room.max(own);
    let scale = if advance > most + 0.5 { most / advance } else { 1.0 };
    (scale, ((room - advance * scale) / 2.0).round())
}

impl Text {
    /// `limit` is the longest side of a texture the GPU takes.
    pub fn new(options: TextOptions, limit: u32) -> Self {
        let limit = limit.min(MOST);
        let fonts = Fonts::new(options.font.clone(), options.interface.clone());
        Self {
            least: least(&fonts, &options),
            fonts,
            rasterizer: Rasterizer::default(),
            options,
            words: Words::default(),
            alone: vec![None; 4 << 7],
            users: Arc::default(),
            most: 0,
            images: HashMap::default(),
            loaded: HashMap::default(),
            masks: Atlas::new(512, limit, 1),
            colors: Atlas::new(256, limit, 4),
            pictures: Pictures::default(),
            generation: 0,
            full: false,
            frames: 0,
        }
    }

    /// For when the GPU is known only later. Never below what is in use.
    pub fn set_limit(&mut self, limit: u32) {
        self.masks.set_limit(limit.min(MOST));
        self.colors.set_limit(limit.min(MOST));
    }

    /// Changes whenever quads made earlier no longer point at their images.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether letters may have a coverage of its own for each colour channel.
    pub fn has_subpixels(&self) -> bool {
        self.options.antialias != Antialias::Grey
    }

    pub fn set_options(&mut self, options: TextOptions) {
        if (&options.font, &options.interface) != (&self.options.font, &self.options.interface) {
            self.fonts.change(options.font.clone(), options.interface.clone());
            self.unlearn();
        }
        if options != self.options {
            self.least = least(&self.fonts, &options);
            self.options = options;
            self.forget();
        }
    }

    /// Looks for fonts on a thread from now on, for what the ones that are set lack.
    /// Its place stays empty until [`arrived`](Self::arrived).
    pub fn search_apart(&mut self, apart: Apart) {
        self.fonts.search_apart(apart);
    }

    /// Call when the thread says so. True if something looks different now: quads made
    /// earlier are old, and the images they point at stay.
    pub fn arrived(&mut self) -> bool {
        let changed = self.fonts.arrived();
        if changed {
            self.unlearn();
            self.generation += 1;
        }
        changed
    }

    /// The families named for ranges of characters that are not there, once one was needed. Ask
    /// when the thread says that something came.
    pub fn absent(&self) -> impl Iterator<Item = &str> {
        self.fonts.absent()
    }

    /// Whether the place of something is empty that may yet be found, which a picture of the
    /// screen should wait for.
    pub fn is_searching(&self) -> bool {
        self.fonts.is_searching()
    }

    fn unlearn(&mut self) {
        self.alone.fill(None);
        self.words = Words::default();
    }

    fn forget(&mut self) {
        self.images.clear();
        self.loaded.clear();
        self.masks.clear();
        self.colors.clear();
        self.generation += 1;
        self.full = false;
        self.frames = 0;
    }

    /// Call when a frame's quads are built. If an atlas overflowed, both are
    /// emptied, and `true` asks for the frame to be built once more.
    pub fn make_room(&mut self) -> bool {
        // The words of a terminal that is closed go with it. Lines on show are quads by now,
        // so to forget theirs too costs nothing until they change.
        let users = Arc::strong_count(&self.users);
        if users < std::mem::replace(&mut self.most, users) {
            self.words = Words::default();
        }
        let full = self.full;
        if full {
            self.forget();
        } else {
            self.frames = self.frames.saturating_add(1);
        }
        full
    }

    pub fn atlases(&mut self) -> (&mut Atlas, &mut Atlas) {
        (&mut self.masks, &mut self.colors)
    }

    pub fn pictures(&self) -> &Pictures {
        &self.pictures
    }

    pub fn pictures_mut(&mut self) -> &mut Pictures {
        &mut self.pictures
    }

    /// The masks and the colours, to read.
    pub fn sheets(&self) -> (&Atlas, &Atlas) {
        (&self.masks, &self.colors)
    }

    /// To be kept by what draws with this, for as long as it does.
    pub(crate) fn user(&self) -> Arc<()> {
        self.users.clone()
    }

    /// Cell sizes for a font size in pixels. `line` stretches the height.
    pub fn cells(&self, size: f32, line: f32) -> Cells {
        let m = self.fonts.metrics(size);
        let Heights { height, baseline, light, underline } = Heights::of(&m, line);
        let strike = (baseline as f32 - m.strikeout).round() as i32;
        let cells = Cells { size, width: (m.advance * self.options.letter_spacing).round().max(1.0) as i32, height, baseline, light, underline, under: light, strike };
        let under = ((m.stroke * self.options.underline).round() as i32).clamp(1, light.max(cells.below()));
        if self.options.underline == 1.0 { cells } else { Cells { under, underline: underline.min(height - under), ..cells } }
    }

    /// The sizes of a line in one of the fonts, for a font size in pixels.
    pub fn heights(&mut self, font: Font, size: f32) -> Heights {
        let metrics = match font {
            Font::Mono => self.fonts.metrics(size),
            Font::Interface => self.fonts.interface_metrics(size),
        };
        Heights::of(&metrics, 1.0)
    }

    /// A whole line, since the room between two letters goes by both of them, blanks too.
    pub fn line(&mut self, font: Font, style: Style, text: &str) -> Line {
        let kind = Kind::Line { font, style };
        if let Some(glyphs) = self.words.get(text, kind) {
            return Line { glyphs };
        }
        let mut glyphs = Vec::new();
        if text.chars().any(turns) {
            let order = ParagraphBidiInfo::new(text, None);
            let (levels, runs) = order.visual_runs(0..text.len());
            for run in runs {
                let (leftwards, start) = (levels[run.start].is_rtl(), glyphs.len());
                self.fonts.shape(&text[run.clone()], (font, style), leftwards, &mut glyphs);
                let new = &mut glyphs[start..];
                new.iter_mut().for_each(|g| g.cluster += run.start as u32);
                if leftwards {
                    // The first letter stands at the right, and the glyphs of each stay in order.
                    new.reverse();
                    new.chunk_by_mut(|a, b| a.cluster == b.cluster).for_each(<[Glyph]>::reverse);
                }
            }
        } else {
            self.fonts.shape(text, (font, style), false, &mut glyphs);
        }
        let glyphs: Arc<[Glyph]> = glyphs.into();
        self.words.insert(text, kind, glyphs.clone());
        Line { glyphs }
    }

    /// Adds a line at a size in pixels, from its left end and its baseline. `color` is asked
    /// for each letter by where that begins in the text.
    pub fn draw_line(&mut self, line: &Line, size: f32, (mut pen, baseline): (f32, i32), color: impl Fn(u32) -> Rgba, under: Rgba, out: &mut Vec<Quad>) {
        for letter in line.glyphs.chunk_by(|a, b| a.cluster == b.cluster) {
            pen = self.set::<false>(letter, (pen, baseline, size), (color(letter[0].cluster), under), out);
        }
    }

    fn shape(&mut self, text: &str, style: Style, leftwards: bool) -> Arc<[Glyph]> {
        let kind = Kind::Word { style, leftwards };
        if let Some(glyphs) = self.words.get(text, kind) {
            return glyphs;
        }
        let mut glyphs = Vec::new();
        self.fonts.shape(text, (Font::Mono, style), leftwards, &mut glyphs);
        let glyphs: Arc<[Glyph]> = glyphs.into();
        self.words.insert(text, kind, glyphs.clone());
        glyphs
    }

    fn image(&mut self, key: Key) -> Option<Image> {
        if let Some(known) = self.images.get(&key) {
            return *known;
        }
        self.make(key)
    }

    /// Apart from the search, which each letter pays for and which is a few steps by itself.
    #[inline(never)]
    fn make(&mut self, key: Key) -> Option<Image> {
        let made = self.draw(key).and_then(|raster| self.store(raster));
        self.keep(key, made)
    }

    fn keep(&mut self, key: Key, made: Option<Image>) -> Option<Image> {
        // Without room, the frame is built again, so nothing may stick.
        if !self.full {
            self.images.insert(key, made);
        }
        made
    }

    fn draw(&mut self, key: Key) -> Option<Raster> {
        let mask = |s: sprite::Canvas| Raster { content: Content::Mask, left: 0, top: 0, width: s.width as u32, height: s.height as u32, data: s.data };
        match key {
            Key::Glyph { face, id, size, shift } => {
                let face = self.fonts.face(face);
                let draw = if shift & WIDE == 0 { Rasterizer::draw } else { Rasterizer::draw_wide };
                draw(&mut self.rasterizer, face, id, f32::from_bits(size), (shift & !WIDE) as f32 / 4.0, self.options.hint, self.options.antialias)
            }
            Key::Sprite { c, width, height, light } => sprite::draw(c, width as i32, height as i32, light as i32).map(mask),
            Key::Underline { pattern, width, height, thick } => Some(mask(sprite::underline(pattern, (width as i32, height as i32), thick as i32))),
            Key::Ring { width, height, light } => Some(mask(sprite::ring(width as i32, height as i32, light as i32))),
            // Only who has it can draw it.
            Key::Drawing { .. } => None,
        }
    }

    fn store(&mut self, raster: Raster) -> Option<Image> {
        let Raster { content, left, top, width, height, data } = raster;
        let (atlas, fill) = match content {
            Content::Mask => (&mut self.masks, Fill::Mask),
            Content::Subpixel => (&mut self.colors, Fill::Subpixel),
            Content::Color => (&mut self.colors, Fill::Image),
        };
        let Some(at) = atlas.insert(width, height, &data, self.frames < FEW) else {
            self.full = true;
            return None;
        };
        Some(Image { left, top, width: width as i32, height: height as i32, at, fill })
    }

    /// Adds the glyphs of a run, each held to the cells its text came from.
    /// `under` gives the colour beneath a column.
    pub fn run(&mut self, cells: &Cells, run: &Run, under: impl Fn(u16) -> Rgba, out: &mut Vec<Quad>) {
        self.runs::<false>(cells, run, under, out);
    }

    /// The same with letters twice as wide as they are by their height.
    pub fn wide_run(&mut self, cells: &Cells, run: &Run, under: impl Fn(u16) -> Rgba, out: &mut Vec<Quad>) {
        self.runs::<true>(cells, run, under, out);
    }

    fn runs<const TWICE: bool>(&mut self, cells: &Cells, run: &Run, under: impl Fn(u16) -> Rgba, out: &mut Vec<Quad>) {
        if let ([letter @ 0..0x80], [(_, column)], false) = (run.text.as_bytes(), run.starts, run.leftwards)
            && let Some(glyph) = self.alone(*letter, run.style)
        {
            let columns = *column..run.end;
            return self.place::<TWICE>(cells, (0.0, 0, cells.width as f32), (&[glyph], columns), (run.color, under(*column)), out);
        }
        self.lay::<TWICE>(cells, (0.0, 0, cells.width as f32), run, under, out);
    }

    fn alone(&mut self, letter: u8, style: Style) -> Option<Glyph> {
        let at = style.index() << 7 | letter as usize;
        if let Some(known) = self.alone[at] {
            return known;
        }
        let mut glyphs = Vec::new();
        self.fonts.shape(char::from(letter).encode_utf8(&mut [0; 4]), (Font::Mono, style), false, &mut glyphs);
        let glyph = if let [glyph] = glyphs[..] { Some(glyph) } else { None };
        self.alone[at] = Some(glyph);
        glyph
    }

    /// The same from a place on, with columns of a width that need not be whole pixels.
    fn lay<const TWICE: bool>(&mut self, cells: &Cells, from: (f32, i32, f32), run: &Run, under: impl Fn(u16) -> Rgba, out: &mut Vec<Quad>) {
        let glyphs = self.shape(run.text, run.style, run.leftwards);
        let mut start = 0;
        let mut rest = &glyphs[..];
        while let Some(first) = rest.first() {
            let count = rest.iter().take_while(|g| g.cluster == first.cluster).count();
            let (group, after) = rest.split_at(count);
            rest = after;
            while run.starts.get(start + 1).is_some_and(|s| s.0 <= first.cluster) {
                start += 1;
            }
            let next = after.first().and_then(|g| run.starts[start..].iter().position(|s| s.0 >= g.cluster)).map(|n| start + n);
            let (column, until) = if run.leftwards {
                // Each letter stands on the left of the one before it.
                (run.starts[next.unwrap_or(run.starts.len()) - 1].1, start.checked_sub(1).map_or(run.end, |s| run.starts[s].1))
            } else {
                (run.starts[start].1, next.map_or(run.end, |n| run.starts[n].1))
            };
            self.place::<TWICE>(cells, from, (group, column..until), (run.color, under(column)), out);
        }
    }

    /// Adds the glyphs of one letter, held to its columns.
    fn place<const TWICE: bool>(&mut self, cells: &Cells, (left, top, width): (f32, i32, f32), (group, columns): (&[Glyph], Range<u16>), colors: (Rgba, Rgba), out: &mut Vec<Quad>) {
        let room = (columns.end.max(columns.start + 1) - columns.start) as f32 * width;
        let advance = group.iter().map(|g| g.advance).sum::<f32>() * cells.size * across(TWICE);
        // A fallback font has its own widths: shrink to fit, or centre.
        let (scale, inset) = if advance > room + 0.5 {
            fit(advance, room, room / width * self.least * cells.size * across(TWICE))
        } else {
            (1.0, if advance > 0.0 && advance < room - 1.0 { ((room - advance) / 2.0).round() } else { 0.0 })
        };
        let pen = left + columns.start as f32 * width + inset;
        self.set::<TWICE>(group, (pen, top + cells.baseline, cells.size * scale), colors, out);
    }

    /// Adds glyphs one after the other from a place on, and gives the place after them.
    fn set<const TWICE: bool>(&mut self, glyphs: &[Glyph], (mut pen, baseline, size): (f32, i32, f32), (color, under): (Rgba, Rgba), out: &mut Vec<Quad>) -> f32 {
        for glyph in glyphs {
            let wide = size * across(TWICE);
            let quarters = ((pen + glyph.x * wide) * 4.0).round() as i32;
            let y = baseline - (glyph.y * size).round() as i32;
            let key = Key::Glyph { face: glyph.face, id: glyph.id, size: size.to_bits(), shift: quarters.rem_euclid(4) as u8 | if TWICE { WIDE } else { 0 } };
            if let Some(image) = self.image(key) {
                // Emoji are never stretched, and stand in the middle of the room.
                let inset = if TWICE && image.fill == Fill::Image { (glyph.advance * size / 2.0).round() as i32 } else { 0 };
                let rect = Rect { x: quarters.div_euclid(4) + image.left + inset, y: y - image.top, width: image.width, height: image.height };
                out.push(Quad::textured(rect, image.at, image.fill, color, under));
            }
            pen += glyph.advance * wide;
        }
        pen
    }

    /// Adds a word whose letters are joined, within its columns. Letters held to a cell each
    /// would come apart.
    pub fn word(&mut self, cells: &Cells, word: (&str, Style, bool), columns: Range<usize>, colors: (Rgba, Rgba), out: &mut Vec<Quad>) {
        self.words::<false>(cells, word, columns, colors, out);
    }

    /// The same with letters twice as wide as they are by their height.
    pub fn wide_word(&mut self, cells: &Cells, word: (&str, Style, bool), columns: Range<usize>, colors: (Rgba, Rgba), out: &mut Vec<Quad>) {
        self.words::<true>(cells, word, columns, colors, out);
    }

    fn words<const TWICE: bool>(&mut self, cells: &Cells, (word, style, leftwards): (&str, Style, bool), columns: Range<usize>, colors: (Rgba, Rgba), out: &mut Vec<Quad>) {
        let glyphs = self.shape(word, style, leftwards);
        let room = (columns.len() as i32 * cells.width) as f32;
        let advance = glyphs.iter().map(|g| g.advance).sum::<f32>() * cells.size * across(TWICE);
        let size = cells.size * if advance > room { room / advance } else { 1.0 };
        let left = (columns.start as i32 * cells.width) as f32;
        let mut pen = if leftwards { left + room - advance.min(room) } else { left };
        let mut set = |group: &[Glyph]| pen = self.set::<TWICE>(group, (pen, cells.baseline, size), colors, out);
        let groups = glyphs.chunk_by(|a, b| a.cluster == b.cluster);
        if leftwards { groups.rev().for_each(&mut set) } else { groups.for_each(&mut set) }
    }

    /// Adds the text of a block, from the top left of that.
    pub fn block(&mut self, cells: &Cells, block: &Block, style: Style, (color, under): (Rgba, Rgba), out: &mut Vec<Quad>) {
        let (own, (left, top)) = cells.of(block);
        // Not whole pixels, or a row of blocks would have gaps or overlap.
        let width = cells.width as f32 * own.size / cells.size;
        if block.text.chars().all(sprite::covers) {
            for (column, c) in block.text.chars().enumerate() {
                let edge = |column: usize| (left + column as f32 * width).round() as i32;
                let key = Key::Sprite { c, width: (edge(column + 1) - edge(column)).max(1) as u16, height: own.height as u16, light: own.light as u16 };
                self.stamp(key, edge(column), top, color, under, out);
            }
            return;
        }
        let (mut starts, mut end) = (Vec::new(), 0);
        for (at, letter) in block.text.grapheme_indices(true) {
            if letter.width() > 0 {
                starts.push((at as u32, end));
                end += letter.width() as u16;
            }
        }
        if !starts.is_empty() {
            self.lay::<false>(&own, (left, top, width), &Run { text: &block.text, style, starts: &starts, end, color, leftwards: false }, |_| under, out);
        }
    }

    /// Whether any font has a character, or may turn out to.
    pub fn has(&mut self, c: char, style: Style) -> bool {
        self.shape(c.encode_utf8(&mut [0; 4]), style, false).iter().all(|g| g.id != 0)
    }

    /// Adds a character drawn to fit the cell. See [`sprite::covers`].
    pub fn sprite(&mut self, cells: &Cells, c: char, column: u16, color: Rgba, under: Rgba, out: &mut Vec<Quad>) {
        let key = Key::Sprite { c, width: cells.width as u16, height: cells.height as u16, light: cells.light as u16 };
        self.stamp(key, column as i32 * cells.width, 0, color, under, out);
    }

    /// Adds a line around the letter in some columns.
    pub fn ring(&mut self, cells: &Cells, columns: Range<usize>, (color, under): (Rgba, Rgba), out: &mut Vec<Quad>) {
        let key = Key::Ring { width: columns.len() as u16 * cells.width as u16, height: cells.height as u16, light: cells.light as u16 };
        self.stamp(key, columns.start as i32 * cells.width, 0, color, under, out);
    }

    /// Adds one cell of a patterned underline.
    pub fn underline(&mut self, cells: &Cells, pattern: Pattern, column: u16, color: Rgba, under: Rgba, out: &mut Vec<Quad>) {
        self.underline_at(cells, pattern, (column as i32 * cells.width, 0), (color, under), out);
    }

    /// The same for a cell whose top left is there.
    pub fn underline_at(&mut self, cells: &Cells, pattern: Pattern, (x, top): (i32, i32), (color, under): (Rgba, Rgba), out: &mut Vec<Quad>) {
        let (height, thick) = cells.patterned(pattern);
        let y = top + cells.underline.min(cells.height - height);
        let key = Key::Underline { pattern, width: cells.width as u16, height: height as u16, thick: thick as u16 };
        self.stamp(key, x, y, color, under, out);
    }

    /// Adds a drawing in a square with its top left there, in one colour if there is a tint.
    pub fn drawing(&mut self, drawing: &Drawing, (x, y): (i32, i32), side: i32, tint: Option<Rgba>, under: Rgba, out: &mut Vec<Quad>) {
        let key = Key::Drawing { id: drawing.id, side: side.clamp(1, u16::MAX as i32) as u16, tint };
        if !self.images.contains_key(&key) {
            let made = self.store(drawing.draw(side.max(1) as u32, tint));
            self.keep(key, made);
        }
        self.stamp(key, x, y, [255; 4], under, out);
    }

    /// Adds a character that a program loaded, over all of `area`, making its image if there
    /// is none for that size and `ink` yet.
    #[inline(never)]
    pub fn loaded(&mut self, (id, ink): (u64, Option<[u8; 3]>), area: Rect, (color, under): (Rgba, Rgba), draw: impl FnOnce() -> Raster, out: &mut Vec<Quad>) {
        let key = Loaded { id, size: (area.width as u16, area.height as u16), ink };
        let image = self.loaded.get(&key).copied().unwrap_or_else(|| {
            let made = self.store(draw());
            // As with letters, nothing sticks that found no room.
            if !self.full {
                self.loaded.insert(key, made);
            }
            made
        });
        if let Some(image) = image {
            out.push(Quad::textured(area, image.at, image.fill, color, under));
        }
    }

    fn stamp(&mut self, key: Key, x: i32, y: i32, color: Rgba, under: Rgba, out: &mut Vec<Quad>) {
        if let Some(image) = self.image(key) {
            out.push(Quad::textured(Rect { x, y, width: image.width, height: image.height }, image.at, image.fill, color, under));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &mut Text, cells: &Cells, line: &str) -> Vec<Quad> {
        let starts: Vec<_> = line.char_indices().enumerate().map(|(i, (at, _))| (at as u32, i as u16)).collect();
        let mut out = Vec::new();
        let run = Run { text: line, style: Style::default(), starts: &starts, end: starts.len() as u16, color: [255; 4], leftwards: false };
        text.run(cells, &run, |_| [0; 4], &mut out);
        out
    }

    #[test]
    fn the_same_letter_lands_on_the_same_pixels_of_every_cell() {
        let mut text = Text::new(TextOptions::default(), 4096);
        for size in [11.0, 13.0, 14.5, 16.0, 21.3] {
            let cells = text.cells(size, 1.0);
            let quads = run(&mut text, &cells, "nnnnnnnnnnnnnnnnnnnn");
            assert_eq!(quads.len(), 20);
            for (i, q) in quads.iter().enumerate() {
                assert_eq!((q.x as i32 - i as i32 * cells.width, q.u, q.v), (quads[0].x as i32, quads[0].u, quads[0].v), "size {size}");
            }
            assert!(cells.underline + cells.light <= cells.height && cells.strike < cells.baseline);
        }
    }

    #[test]
    fn letters_keep_their_size_and_the_middle_of_their_columns_whatever_room_they_have() {
        for size in [11.0, 14.5, 16.0, 27.0] {
            let mut usual = Text::new(TextOptions::default(), 4096);
            let own = usual.cells(size, 1.0);
            let wanted = run(&mut usual, &own, "nMg-");
            for spacing in [0.5, 0.8, 0.9, 1.2, 2.0] {
                let mut text = Text::new(TextOptions { letter_spacing: spacing, ..TextOptions::default() }, 4096);
                let cells = text.cells(size, 1.0);
                assert_eq!(Cells { width: own.width, ..cells }, own);
                assert!((cells.width as f32 - own.width as f32 * spacing).abs() <= 1.0, "{size} {spacing}: {}", cells.width);
                let quads = run(&mut text, &cells, "nMg-");
                assert_eq!(quads.len(), wanted.len());
                for (at, (is, was)) in quads.iter().zip(&wanted).enumerate() {
                    assert_eq!((is.width, is.height, is.y), (was.width, was.height, was.y), "{size} {spacing}");
                    let middle = |x: i16, width: i32| x as f32 - (at as f32 + 0.5) * width as f32;
                    assert!((middle(is.x, cells.width) - middle(was.x, own.width)).abs() <= 1.0, "{size} {spacing} {at}");
                }
                // What makes up lines still reaches from one side of its cell to the other.
                let mut lines = Vec::new();
                text.sprite(&cells, '─', 3, [255; 4], [0; 4], &mut lines);
                assert_eq!((lines[0].x as i32, lines[0].width as i32), (3 * cells.width, cells.width));
            }
        }
    }

    #[test]
    fn lines_under_text_get_thicker_downwards_and_leave_all_else_as_it_is() {
        for size in [8.0, 11.0, 15.0, 22.5, 40.0] {
            for line in [0.5, 0.8, 1.0, 1.5] {
                let usual = Text::new(TextOptions::default(), 4096).cells(size, line);
                assert_eq!(usual.under, usual.light);
                let mut last = 0;
                for thick in [0.5, 1.0, 1.5, 2.0, 3.0, 5.0] {
                    let cells = Text::new(TextOptions { underline: thick, ..TextOptions::default() }, 4096).cells(size, line);
                    let about = format!("{size} px, line {line}, {thick}: {cells:?}");
                    assert_eq!(Cells { under: usual.under, underline: usual.underline, ..cells }, usual, "{about}");
                    if thick == 1.0 {
                        assert_eq!(cells, usual);
                    }
                    assert!(cells.under >= last.max(1), "{about}");

                    last = cells.under;
                    let (tops, each) = cells.double();
                    let mut all = vec![(cells.underline, cells.under), (tops[0], tops[1] + each - tops[0])];
                    all.extend([Pattern::Curly, Pattern::Dotted, Pattern::Dashed].map(|p| (cells.underline.min(cells.height - cells.patterned(p).0), cells.patterned(p).0)));
                    let own = [(usual.underline, usual.light), (usual.double().0[0], usual.light * 3), (usual.underline.min(usual.height - usual.patterned(Pattern::Curly).0), 0)];
                    // Where the font leaves less room than this, they are where they always were.
                    let least = own.iter().map(|o| o.0).fold(cells.baseline + 1, i32::min);
                    assert!(all.iter().all(|(top, high)| *top >= least && top + high <= cells.height.max(usual.underline + usual.light)), "{all:?} {least} {about}");
                    if line >= 1.0 && size >= 15.0 {
                        assert!(cells.underline > cells.baseline, "{about}");
                    }
                    let (high, thick) = cells.patterned(Pattern::Curly);
                    assert!(high > thick, "a wave without room: {about}");
                    assert!(cells.patterned(Pattern::Dotted).1 <= usual.light.max(cells.width / 2), "{about}");
                }
            }
        }
    }

    /// A line that is wider than it says would run into what stands after it.
    #[test]
    fn a_line_ends_where_its_width_says() {
        let file = format!("{}/../ori-font/tests/fonts/optical.ttf", env!("CARGO_MANIFEST_DIR"));
        let interface = Options { files: std::array::from_fn(|_| Some((file.clone().into(), 0))), ..Options::default() };
        let mut text = Text::new(TextOptions { interface, ..TextOptions::default() }, 4096);
        for style in [Style::default(), Style { bold: true, italic: false }] {
            let line = text.line(Font::Interface, style, "abcabcabcab");
            for (size, x) in [(11.0, 3.0), (12.5, 0.3), (13.0, 7.0), (19.5, 2.8)] {
                let mut quads = Vec::new();
                text.draw_line(&line, size, (x, 20), |_| [255; 4], [0; 4], &mut quads);
                assert_eq!(quads.len(), 11);
                // The letters are boxes, so a row of the last one shows where both its sides are.
                let last = quads.last().unwrap();
                let (left, row) = (last.u as usize, last.v as usize + 1);
                let row: Vec<_> = (left..left + last.width as usize).map(|x| text.sheets().0.at(x, row)[0] as f32 / 255.0).collect();
                let end = last.x as f32 + 1.0 - row[0] + row.iter().sum::<f32>();
                assert!((end - x - line.width() * size).abs() <= 0.2, "{style:?} {size}: {end}");
            }
        }
    }

    #[test]
    fn a_line_says_where_each_letter_stands_and_asks_for_its_colour() {
        let mut text = Text::new(TextOptions::default(), 4096);
        // The last three are told to run from the right.
        let line = text.line(Font::Interface, Style::default(), "ab \u{202e}cde");
        let stops: Vec<_> = line.stops().into_iter().map(|(at, x)| (at, (x * 10.0).round() as i32)).collect();
        assert_eq!(stops, [(0, 0), (1, 6), (2, 12), (6, 30), (7, 24), (8, 18)]);
        assert!((line.width() - 3.6).abs() < 1e-3);
        let mut quads = Vec::new();
        text.draw_line(&line, 20.0, (0.0, 20), |at| [at as u8; 4], [0; 4], &mut quads);
        let seen: Vec<_> = quads.iter().map(|q| q.color[0]).collect();
        assert_eq!(seen, [0, 1, 8, 7, 6]);
        assert!(quads.is_sorted_by_key(|q| q.x));
    }

    #[test]
    fn letters_spread_over_the_table_that_holds_their_images() {
        use std::hash::BuildHasher;
        let build = BuildHasherDefault::<Mix>::default();
        let keys = (0..1 << 14).flat_map(|id| (0..4).map(move |shift| Key::Glyph { face: FaceId(1), id, size: 16f32.to_bits(), shift }));
        // The table finds a place by the lowest bits, and tells keys there apart by the highest.
        let mut places = vec![0; 1 << 12];
        let mut tags = vec![0; 1 << 7];
        for hash in keys.map(|key| build.hash_one(key)) {
            places[hash as usize % (1 << 12)] += 1;
            tags[(hash >> 57) as usize] += 1;
        }
        assert!(places.iter().all(|n| (1..64).contains(n)), "{:?}", places.iter().max());
        assert!(tags.iter().all(|n| (256..1024).contains(n)), "{:?}", tags.iter().max());
    }

    #[test]
    fn the_words_of_a_terminal_that_is_closed_go_with_it() {
        let mut text = Text::new(TextOptions::default(), 4096);
        let cells = text.cells(16.0, 1.0);
        let (one, other) = (text.user(), text.user());
        let known = |text: &mut Text| text.words.get("prompt", Kind::Word { style: Style::default(), leftwards: false }).is_some();
        run(&mut text, &cells, "prompt");
        assert!(!text.make_room() && known(&mut text));
        drop(one);
        assert!(!text.make_room() && !known(&mut text));
        run(&mut text, &cells, "prompt");
        assert!(!text.make_room() && known(&mut text));
        drop(other);
    }

    #[test]
    fn a_letter_alone_looks_as_if_it_was_shaped_like_any_other_word() {
        let mut text = Text::new(TextOptions::default(), 4096);
        for (letter, style) in (0..0x80u8).flat_map(|l| Style::ALL.map(|s| (l, s))) {
            for size in [9.5, 16.0] {
                let cells = text.cells(size, 1.0);
                let letter = char::from(letter).to_string();
                let run = Run { text: &letter, style, starts: &[(0, 3)], end: 4, color: [1, 2, 3, 255], leftwards: false };
                let (mut short, mut long) = (Vec::new(), Vec::new());
                text.run(&cells, &run, |column| [column as u8; 4], &mut short);
                text.lay::<false>(&cells, (0.0, 0, cells.width as f32), &run, |column| [column as u8; 4], &mut long);
                assert_eq!(short, long, "{letter:?} {style:?} {size}");
            }
        }
    }

    #[test]
    fn an_overflowing_atlas_asks_for_one_more_build() {
        let mut text = Text::new(TextOptions::default(), 256);
        let cells = text.cells(60.0, 1.0);
        let letters: String = ('!'..='~').collect();
        run(&mut text, &cells, &letters);
        let before = text.generation();
        assert!(text.make_room() && text.generation() > before && !text.make_room());
        assert_eq!(run(&mut text, &cells, "ab").len(), 2);
    }

    #[test]
    fn what_is_seen_no_longer_is_let_go_of_and_what_is_on_show_always_fits() {
        // Each frame has other letters, as many as a size of its own gives.
        let letters: String = ('!'..='~').collect();
        let frame = |text: &mut Text, size: f32| {
            let cells = text.cells(size, 1.0);
            (0..2).map(|_| (run(text, &cells, &letters).len(), text.make_room())).find(|(_, again)| !again)
        };
        let mut text = Text::new(TextOptions::default(), 8192);
        let (mut most, mut emptied) = (0, 0);
        for n in 0..300 {
            let before = text.generation();
            let drawn = frame(&mut text, 60.0 + n as f32 / 10.0);
            assert_eq!(drawn, Some((letters.len(), false)), "frame {n}");
            emptied += text.generation() - before;
            most = most.max(text.masks.side());
        }
        assert!(most == 2048 && emptied > 1, "{most} a side, emptied {emptied} times");
        // One frame that needs more has it at once, and those after it stay.
        let before = text.generation();
        for _ in 0..FEW + 2 {
            assert_eq!(frame(&mut text, 400.0), Some((letters.len(), false)));
        }
        assert!(text.masks.side() > 2048 && text.generation() - before <= 1);
    }
}
