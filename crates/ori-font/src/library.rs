//! Choosing faces, and turning text into glyphs.

use crate::face::{Face, Variation};
use crate::recent::Recent;
use crate::search::{Apart, Finder, Found, Search, System, Wanted, collection, fits, script};
use fontique::Blob;
use harfrust::{Buffer, BufferFlags, ClusterLevel, Direction, Feature, ShapeOptions, ShapePlan, ShaperFont, Tag};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// The family that comes with the app.
pub const BUILT_IN: &str = "IBM Plex Mono";
const PLEX: [&[u8]; 4] = [
    include_bytes!("../../../assets/fonts/IBMPlexMono-Regular.ttf"),
    include_bytes!("../../../assets/fonts/IBMPlexMono-Bold.ttf"),
    include_bytes!("../../../assets/fonts/IBMPlexMono-Italic.ttf"),
    include_bytes!("../../../assets/fonts/IBMPlexMono-BoldItalic.ttf"),
];

/// Means something only to the [`Fonts`] it came from, until their options change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FaceId(pub u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
}

impl Style {
    pub const ALL: [Self; 4] = [
        Self { bold: false, italic: false },
        Self { bold: true, italic: false },
        Self { bold: false, italic: true },
        Self { bold: true, italic: true },
    ];

    /// Its place in a table of all four.
    pub fn index(self) -> usize {
        self.bold as usize + 2 * self.italic as usize
    }
}

/// Family names in order of preference.
pub type Families = Vec<String>;

/// What a text belongs to. Each has a font of its own, and they share the rest: the faces for
/// what their own lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Font {
    /// The terminal's, where each letter has a cell.
    #[default]
    Mono,
    /// That of the interface, whose letters are as wide as they are. Digits have one width, so
    /// that a number that changes moves nothing.
    Interface,
}

/// The degrees by which letters are slanted for a font without an italic, as elsewhere here.
const SLANT: f32 = 14.0;

/// The size in points for which an interface font that has a form for each size is drawn. It
/// holds for all sizes, since what is shaped is measured once and drawn at any of them. The
/// interface has it at 11 to 13, which is where such fonts are made to be read small.
const OPTICAL: f32 = 12.0;

/// Where the fonts of a family are, with the number of each in its file, by `Style::index`.
pub type Files = [Option<(PathBuf, u32)>; 4];

/// The families that some text has instead of the usual ones.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Named {
    /// None are named for whoever has the usual ones.
    pub families: Families,
    /// As in [`Options`].
    pub files: Files,
}

/// Characters that are drawn from a family of their own, whatever others have them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Range {
    pub from: char,
    /// The last of them.
    pub to: char,
    pub family: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub families: Families,
    /// One that is known is opened without the system's fonts being looked through, which takes
    /// a while. Without it, or if it is gone, the families are gone by.
    pub files: Files,
    /// What bold text has. If that is slanted too, it goes by `slanted` first.
    pub bold: Named,
    pub slanted: Named,
    /// Whether slanted text is slanted, or else upright like any.
    pub slants: bool,
    /// In any order. A character in more than one goes by the narrowest. Only for [`Font::Mono`].
    pub ranges: Vec<Range>,
    pub weight: f32,
    pub bold_weight: f32,
    pub ligatures: bool,
    /// OpenType features by tag, such as `ss01` = 1.
    pub features: Vec<([u8; 4], u32)>,
    pub variations: Vec<Variation>,
}

impl Default for Options {
    fn default() -> Self {
        Self { families: vec![BUILT_IN.into()], files: Default::default(), bold: Named::default(), slanted: Named::default(), slants: true, ranges: Vec::new(), weight: 400.0, bold_weight: 700.0, ligatures: true, features: Vec::new(), variations: Vec::new() }
    }
}

/// Unrounded measurements at a size in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub advance: f32,
    pub ascent: f32,
    pub descent: f32,
    pub leading: f32,
    /// From the baseline, positive upwards.
    pub underline: f32,
    pub strikeout: f32,
    pub stroke: f32,
    pub cap_height: f32,
}

/// A placed glyph. Lengths are fractions of the font size, so that shaping is
/// reused when only the size changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    pub face: FaceId,
    pub id: u16,
    /// Byte offset of the grapheme cluster it belongs to.
    pub cluster: u32,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
}

/// The installed families by [`Font`], those that fit a grid of cells and then all, each with the
/// one that comes with the app, in alphabetical order. It opens every font, which takes a while.
pub fn installed() -> [Vec<String>; 2] {
    let mut collection = collection();
    let families: Vec<_> = collection.family_ids().collect();
    let mut names = [(); 2].map(|()| vec![BUILT_IN.to_string()]);
    for id in families {
        let Some(family) = collection.family(id) else { continue };
        // Hidden ones are the system's own.
        if family.name().starts_with('.') || family.name().eq_ignore_ascii_case(BUILT_IN) {
            continue;
        }
        let face = family.default_font().and_then(|font| Face::new(font.load(None)?, font.index(), Vec::new()));
        if face.is_some_and(|f| f.is_monospaced()) {
            names[Font::Mono as usize].push(family.name().into());
        }
        names[Font::Interface as usize].push(family.name().into());
    }
    names.iter_mut().for_each(|n| n.sort_by_cached_key(|name| name.to_lowercase()));
    names
}

impl Options {
    /// How text of a style is drawn.
    fn drawn(&self, style: Style) -> Style {
        Style { italic: style.italic && self.slants, ..style }
    }

    /// The families that are named for a style, in the order they are tried before the usual ones.
    fn named(&self, style: Style) -> impl Iterator<Item = &Named> {
        let slanted = Some(&self.slanted).filter(|_| style.italic);
        let bold = Some(&self.bold).filter(|_| style.bold);
        slanted.into_iter().chain(bold).filter(|named| !named.families.is_empty())
    }
}

/// A style that a font which is known has no file for, made of the nearest that it has. A
/// line must not have letters of two fonts because a word in it is bold.
fn made(options: &Options, files: &Files, style: Style, extra: &[Variation]) -> Option<Face> {
    let nearest = [Style { italic: false, ..style }, Style { bold: false, ..style }, Style::default()];
    let (from, (path, index)) = nearest.into_iter().find_map(|s| Some((s, files[s.index()].as_ref()?)))?;
    let mut variations = extra.to_vec();
    if !extra.iter().any(|v| v.axis == *b"wght") {
        variations.push(Variation { axis: *b"wght", value: if style.bold { options.bold_weight } else { options.weight } });
    }
    let mut face = Face::open(path, *index, variations)?;
    face.embolden = style.bold && !from.bold;
    face.skew = (style.italic && !from.italic).then_some(SLANT);
    Some(face)
}

/// A style of a font whose files are known. None if they are not, or are gone.
pub(crate) fn known(options: &Options, files: &Files, style: Style, extra: &[Variation]) -> Option<Face> {
    let Some((path, index)) = &files[style.index()] else { return made(options, files, style, extra) };
    // A font without the axis takes no notice of it.
    let mut variations = extra.to_vec();
    if !extra.iter().any(|v| v.axis == *b"wght") {
        variations.push(Variation { axis: *b"wght", value: if style.bold { options.bold_weight } else { options.weight } });
    }
    Face::open(path, *index, variations)
}

fn built_in(style: Style) -> Arc<Face> {
    let data = Blob::new(Arc::new(PLEX[style.index()]));
    Arc::new(Face::new(data, 0, Vec::new()).expect("the built-in font is valid"))
}

/// For a face, whether text runs leftwards in it, and a script.
type Plan = ((FaceId, bool, Option<harfrust::Script>), ShapePlan);

/// What stands in where the asked for face lacks something.
#[derive(Clone, Copy)]
enum Fallback {
    Face(FaceId),
    /// It is still looked for.
    Awaited,
    /// No font has it.
    Nowhere,
}

/// The first and the last of some characters, and the place of their family.
type Piece = (char, char, usize);

/// Ranges as pieces that lie apart and in order, and the families they name.
fn pieces(ranges: &[Range]) -> (Vec<Piece>, Vec<Mapped>) {
    let mut families: Vec<Mapped> = Vec::new();
    let mut named: Vec<Piece> = Vec::new();
    for range in ranges.iter().filter(|r| r.from <= r.to) {
        let family = families.iter().position(|f| f.name.eq_ignore_ascii_case(&range.family)).unwrap_or_else(|| {
            families.push(Mapped { name: range.family.as_str().into(), faces: [None; 4] });
            families.len() - 1
        });
        named.push((range.from, range.to, family));
    }
    // Wherever one begins or has ended, another may hold.
    let mut starts: Vec<_> = named.iter().flat_map(|r| [Some(r.0), (r.1..=char::MAX).nth(1)]).flatten().collect();
    starts.sort_unstable();
    starts.dedup();
    let mut pieces = Vec::new();
    for (at, &start) in starts.iter().enumerate() {
        let narrowest = named.iter().filter(|r| (r.0..=r.1).contains(&start)).min_by_key(|r| r.1 as u32 - r.0 as u32);
        // Each that holds here ends before the next start, or goes on there.
        pieces.extend(narrowest.map(|r| (start, starts.get(at + 1).map_or(r.1, |&next| (start..next).next_back().unwrap_or(start)), r.2)));
    }
    (pieces, families)
}

/// A family that has characters of its own, and its face of each style once it is needed.
struct Mapped {
    name: Box<str>,
    faces: [Option<Fallback>; 4],
}

/// The most bytes of the fallbacks that are new, and again of those before them. Marks can be
/// put on a letter in any number, so there is no end to what a program can ask for.
const MOST: usize = 256 << 10;

pub struct Fonts {
    /// By `Font`.
    options: [Options; 2],
    faces: Vec<Arc<Face>>,
    /// The terminal's face of each style, by `Style::index`.
    primary: [FaceId; 4],
    /// The same of the interface, each once it is needed.
    interface: [Option<FaceId>; 4],
    search: Search,
    /// The characters with a family of their own, and these families.
    pieces: Vec<Piece>,
    mapped: Vec<Mapped>,
    /// Which face draws a cluster that the primary one cannot, by style.
    fallback: Recent<Fallback, 4, MOST>,
    /// The faces found for each script, so that its other characters need no search. A style has
    /// its own, or a script first seen in slanted text would be slanted wherever it stands.
    scripts: HashMap<(unicode_script::Script, Style), Vec<FaceId>>,
    /// By `Font`.
    features: [Vec<Feature>; 2],
    /// Which of a face's rules apply to a script and a direction, by `Font`. To find out costs
    /// more than to shape a word by them. The first few serve nearly all words, so they are gone
    /// through in turn, which is cheaper than a table; there are no more than scripts in each face.
    plans: [Vec<Plan>; 2],
    /// Of the regular face, in its own units, with the advance of a digit.
    measures: (swash::Metrics, f32),
    /// The same of the interface's, once it is needed.
    interface_measures: Option<(swash::Metrics, f32)>,
    buffer: Buffer,
}

/// Whether a letter is written joined to others of its word, or hangs with them from one line,
/// so that a word is shaped and placed as a whole.
pub fn joins(c: char) -> bool {
    c >= '\u{600}'
        && matches!(c, '\u{600}'..='\u{65f}' | '\u{66e}'..='\u{6ef}' | '\u{6fa}'..='\u{77f}' | '\u{7ca}'..='\u{7ff}' | '\u{840}'..='\u{8ff}'
            | '\u{900}'..='\u{dff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{18af}' | '\u{1cd0}'..='\u{1cff}' | '\u{a8e0}'..='\u{a8ff}'
            | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefe}')
}

impl Fonts {
    pub fn new(options: Options, interface: Options) -> Self {
        Self::with([options, interface], None, None)
    }

    /// Goes by other options from now on. The system's fonts are looked for again only if one
    /// that is asked for is not among them, since it may have been installed meanwhile.
    pub fn change(&mut self, options: Options, interface: Options) {
        let options = [options, interface];
        let apart = self.search.apart();
        let search = std::mem::replace(&mut self.search, Search::new(Finder::new(options[0].clone(), None), None));
        let known = search.into_system().and_then(|(mut system, seen)| {
            let mut asked = options.iter().flat_map(|o| [&o.families, &o.bold.families, &o.slanted.families]);
            let there = asked.all(|families| families.iter().take_while(|f| !f.eq_ignore_ascii_case(BUILT_IN)).all(|f| system.collection.family_id(f).is_some()));
            let mut mapped = options[Font::Mono as usize].ranges.iter().map(|r| &r.family).filter(|f| !f.eq_ignore_ascii_case(BUILT_IN));
            (there && mapped.all(|f| system.collection.family_id(f).is_some())).then_some((system, seen))
        });
        let (system, seen) = known.unzip();
        *self = Self::with(options, system, apart);
        if let Some(seen) = seen {
            self.search.finder().seen = seen;
        }
    }

    /// Looks for fallback faces on a thread from now on. The place of what it looks for stays
    /// empty until [`arrived`](Self::arrived).
    pub fn search_apart(&mut self, apart: Apart) {
        self.search.set_apart(apart);
    }

    /// Takes in what was found, and says whether anything looks different now.
    pub fn arrived(&mut self) -> bool {
        let found = self.search.arrived();
        // What no font has is drawn as missing from now on.
        let changed = !found.is_empty();
        found.into_iter().for_each(|found| {
            self.take(found);
        });
        changed
    }

    /// The families that ranges name and that turned out not to be there. When that is known
    /// without a look, the thread's own call comes all the same.
    pub fn absent(&self) -> impl Iterator<Item = &str> {
        self.mapped.iter().filter(|m| m.faces.iter().any(|f| matches!(f, Some(Fallback::Nowhere)))).map(|m| &*m.name)
    }

    /// Whether the place of something is empty that may yet be found.
    pub fn is_searching(&self) -> bool {
        self.search.is_busy()
    }

    fn with(options: [Options; 2], system: Option<System>, apart: Option<Apart>) -> Self {
        let features = [Font::Mono, Font::Interface].map(|font| {
            let options = &options[font as usize];
            let feature = |tag: &[u8; 4], value| Feature::new(Tag::new(tag), value, ..);
            let off = [b"liga", b"clig", b"calt", b"dlig"].into_iter().filter(|_| !options.ligatures).map(|tag| feature(tag, 0));
            let even = (font == Font::Interface).then(|| feature(b"tnum", 1));
            off.chain(even).chain(options.features.iter().map(|(tag, value)| feature(tag, *value))).collect()
        });
        let (pieces, mapped) = pieces(&options[Font::Mono as usize].ranges);
        let mut fonts = Self {
            features,
            pieces,
            mapped,
            search: Search::new(Finder::new(options[0].clone(), system), apart),
            options,
            faces: Vec::new(),
            primary: [FaceId(0); 4],
            interface: [None; 4],
            fallback: Recent::default(),
            scripts: HashMap::new(),
            plans: Default::default(),
            measures: Default::default(),
            interface_measures: None,
            buffer: Buffer::new(),
        };
        for style in Style::ALL {
            let face = fonts.load_primary(Font::Mono, style);
            // Signs that plain text lacks are not looked for in what only some text has.
            if fonts.options[Font::Mono as usize].named(style).next().is_none() {
                fonts.search.finder().add(None, &fonts.faces[face.0 as usize]);
            }
            fonts.primary[style.index()] = face;
        }
        fonts.measures = fonts.face(fonts.primary[0]).measures();
        fonts
    }

    #[cfg(test)]
    pub(crate) fn has_read_no_list(&mut self) -> bool {
        self.search.finder().is_unread()
    }

    pub fn face(&self, id: FaceId) -> &Face {
        &self.faces[id.0 as usize]
    }

    fn add(&mut self, face: Arc<Face>) -> FaceId {
        let index = self.faces.iter().position(|f| Arc::ptr_eq(f, &face) || f.is_same(&face)).unwrap_or_else(|| {
            self.faces.push(face);
            self.faces.len() - 1
        });
        FaceId(index as u16)
    }

    fn primary(&mut self, font: Font, style: Style) -> FaceId {
        match font {
            Font::Mono => self.primary[style.index()],
            Font::Interface => self.interface[style.index()].unwrap_or_else(|| {
                let face = self.load_primary(font, style);
                self.interface[style.index()] = Some(face);
                face
            }),
        }
    }

    fn load_primary(&mut self, font: Font, style: Style) -> FaceId {
        let options = self.options[font as usize].clone();
        let drawn = options.drawn(style);
        if drawn != style {
            // The very same face, or its letters would be kept twice. It comes before in `Style::ALL`.
            return self.primary(font, drawn);
        }
        let mut extra = options.variations.clone();
        if font == Font::Interface && !extra.iter().any(|v| v.axis == *b"opsz") {
            extra.push(Variation { axis: *b"opsz", value: OPTICAL });
        }
        // A family that is named for a style and is not there leaves it to the usual ones.
        let usual = (&options.families, &options.files);
        for (families, files) in options.named(style).map(|n| (&n.families, &n.files)).chain([usual]) {
            if let Some(face) = known(&options, files, style, &extra) {
                return self.add(Arc::new(face));
            }
            for family in families {
                if family.eq_ignore_ascii_case(BUILT_IN) {
                    return self.add(built_in(style));
                }
                let face = self.search.finder().named(&options, family, style, &extra);
                if let Some(face) = face {
                    return self.add(Arc::new(face));
                }
            }
        }
        self.add(built_in(style))
    }

    /// The face that draws a grapheme cluster. None for as long as it is looked for.
    #[inline(never)]
    fn face_for(&mut self, cluster: &str, font: Font, style: Style) -> Option<FaceId> {
        let named = if font == Font::Mono { self.face_named_for(cluster, style) } else { Fallback::Nowhere };
        match named {
            Fallback::Face(face) => Some(face),
            // To look for another one meanwhile may have every font opened, for a moment's use.
            Fallback::Awaited => {
                let primary = self.primary(font, style);
                (!wants_color(cluster) && significant(cluster).all(|c| self.face(primary).has(c))).then_some(primary)
            }
            Fallback::Nowhere => self.usual_face(cluster, font, style),
        }
    }

    /// The same where no range names one. It is built into the loop over the letters, as a call
    /// for each is most of what the choice costs.
    #[inline(always)]
    fn usual_face(&mut self, cluster: &str, font: Font, style: Style) -> Option<FaceId> {
        let primary = self.primary(font, style);
        let emoji = wants_color(cluster);
        if !emoji && significant(cluster).all(|c| self.face(primary).has(c)) {
            return Some(primary);
        }
        // The terminal's font is open already, and has the signs of its own kind.
        let mono = self.primary[style.index()];
        if font == Font::Interface && !emoji && significant(cluster).all(|c| self.face(mono).has(c)) {
            return Some(mono);
        }
        match self.fallback.get(style.index(), cluster, |_| 0).unwrap_or_else(|| self.stand_in(cluster, style)) {
            Fallback::Face(face) => Some(face),
            Fallback::Awaited => None,
            Fallback::Nowhere => Some(primary),
        }
    }

    /// The face that a range names for a cluster. Nowhere if none does, or if its family is not
    /// there or lacks a character.
    fn face_named_for(&mut self, cluster: &str, style: Style) -> Fallback {
        let Some(first) = significant(cluster).next() else { return Fallback::Nowhere };
        let after = self.pieces.partition_point(|p| p.1 < first);
        let Some(&(_, _, family)) = self.pieces.get(after).filter(|p| p.0 <= first) else { return Fallback::Nowhere };
        let style = self.options[Font::Mono as usize].drawn(style);
        let found = self.mapped[family].faces[style.index()].unwrap_or_else(|| self.open_mapped(family, style));
        let Fallback::Face(id) = found else { return found };
        let face = self.face(id);
        // Who asks for the colour form by a selector gets it, though the width is the same anyway.
        let serves = significant(cluster).all(|c| face.has(c)) && (face.color || !cluster.contains('\u{fe0f}'));
        if serves { found } else { Fallback::Nowhere }
    }

    /// Looks for the face of a family that has characters of its own.
    fn open_mapped(&mut self, family: usize, style: Style) -> Fallback {
        let what = Wanted::Family(self.mapped[family].name.clone());
        let known = if self.mapped[family].name.eq_ignore_ascii_case(BUILT_IN) { Some(Some(built_in(style))) } else { self.search.recall(&what, style) };
        if matches!(known, Some(None)) {
            self.search.wake();
        }
        let found = match known {
            Some(face) => Some(Found { what, style, face }),
            None => self.search.ask(&what, style),
        };
        match found {
            Some(found) => self.take(found),
            None => {
                self.mapped[family].faces[style.index()] = Some(Fallback::Awaited);
                Fallback::Awaited
            }
        }
    }

    /// Looks for the face of a cluster that the asked for one lacks.
    fn stand_in(&mut self, cluster: &str, asked: Style) -> Fallback {
        let style = self.options[Font::Mono as usize].drawn(asked);
        if style != asked {
            let found = self.fallback.get(style.index(), cluster, |_| 0).unwrap_or_else(|| self.stand_in(cluster, style));
            // One that is still looked for is told by the style that it is looked for in.
            if !matches!(found, Fallback::Awaited) {
                self.fallback.keep(asked.index(), cluster.into(), found, 0);
            }
            return found;
        }
        // Those in use for a script come first, so that a line of it is not drawn twice.
        let used = script(cluster).and_then(|s| self.scripts.get(&(s, style))?.iter().copied().find(|f| fits(self.face(*f), cluster)));
        let found = if let Some(face) = used {
            Fallback::Face(face)
        } else if let Some(Some(face)) = self.search.recall(&Wanted::Text(cluster.into()), style) {
            // What is looked for later has to match it. A thread that is at it looks for what is
            // not remembered, and is not waited for.
            self.search.use_too(cluster, style, &face);
            return self.take(Found { what: Wanted::Text(cluster.into()), style, face: Some(face) });
        } else if let Some(found) = self.search.ask(&Wanted::Text(cluster.into()), style) {
            return self.take(found);
        } else {
            Fallback::Awaited
        };
        self.fallback.keep(style.index(), cluster.into(), found, 0);
        found
    }

    fn take(&mut self, Found { what, style, face }: Found) -> Fallback {
        let cluster = match what {
            Wanted::Text(cluster) => cluster,
            Wanted::Family(name) => {
                let found = face.map_or(Fallback::Nowhere, |face| Fallback::Face(self.add(face)));
                if let Some(family) = self.mapped.iter_mut().find(|m| m.name == name) {
                    family.faces[style.index()] = Some(found);
                }
                return found;
            }
        };
        let found = face.map_or(Fallback::Nowhere, |face| {
            let face = self.add(face);
            if let Some(script) = script(&cluster) {
                let faces = self.scripts.entry((script, style)).or_default();
                if !faces.contains(&face) {
                    faces.push(face);
                }
            }
            Fallback::Face(face)
        });
        self.fallback.keep(style.index(), cluster, found, 0);
        found
    }

    /// Adds the glyphs of a run in the order of its text, whichever way that runs.
    pub fn shape(&mut self, text: &str, kind: (Font, Style), leftwards: bool, out: &mut Vec<Glyph>) {
        // Asked once for a run and not for each letter, as nearly nobody has ranges.
        if self.pieces.is_empty() {
            self.shape_by(Self::usual_face, text, kind, leftwards, out);
        } else {
            self.shape_by(Self::face_for, text, kind, leftwards, out);
        }
    }

    fn shape_by(&mut self, choose: impl Fn(&mut Self, &str, Font, Style) -> Option<FaceId>, text: &str, (font, style): (Font, Style), leftwards: bool, out: &mut Vec<Glyph>) {
        let mut start = 0;
        let mut current = None;
        let mut after_flag = false;
        for (at, cluster) in text.grapheme_indices(true) {
            // Spaces join the run around them, so they never split a ligature.
            let face = if cluster == " " { Some(current.unwrap_or_else(|| self.primary(font, style))) } else { choose(self, cluster, font, style) };
            let Some(face) = face else {
                if let Some(previous) = current.take() {
                    self.shape_run(text, start..at, (previous, font, leftwards), out);
                }
                start = at + cluster.len();
                // A box that is gone a moment later would look like a fault, so its place stays empty.
                let (blank, primary) = (out.len(), self.primary(font, style));
                self.shape_run(" ", 0..1, (primary, font, leftwards), out);
                out[blank..].iter_mut().for_each(|g| g.cluster = at as u32);
                continue;
            };
            // A font looks for the flags that it knows, and would find one across two others.
            let flag = cluster.starts_with(is_regional);
            if let Some(previous) = current.filter(|p| *p != face || flag && after_flag) {
                self.shape_run(text, start..at, (previous, font, leftwards), out);
                start = at;
            }
            (current, after_flag) = (Some(face), flag);
        }
        if let Some(face) = current {
            self.shape_run(text, start..text.len(), (face, font, leftwards), out);
        }
    }

    fn shape_run(&mut self, text: &str, range: std::ops::Range<usize>, (face, font, leftwards): (FaceId, Font, bool), out: &mut Vec<Glyph>) {
        let mut buffer = std::mem::take(&mut self.buffer);
        buffer.clear();
        buffer.set_cluster_level(ClusterLevel::MonotoneGraphemes);
        // A selector the font has no use for would leave a blank glyph.
        buffer.set_flags(BufferFlags::REMOVE_DEFAULT_IGNORABLES);
        buffer.push_str(&text[range.clone()]);
        buffer.guess_segment_properties();
        // Which way it runs is known already, and a letter alone does not always say so.
        buffer.set_direction(if leftwards { Direction::RightToLeft } else { Direction::LeftToRight });
        let (of, features) = (&self.faces[face.0 as usize].font, &self.features[font as usize]);
        let (key, plans) = ((face, leftwards, buffer.script()), &mut self.plans[font as usize]);
        let at = plans.iter().position(|p| p.0 == key).unwrap_or_else(|| {
            plans.push((key, ShapePlan::new(of, buffer.direction(), buffer.script(), buffer.language(), features)));
            plans.len() - 1
        });
        let scale = 1.0 / of.units_per_em().max(1) as f32;
        // Apple's fonts are spaced by the size instead of having a form for it.
        let size = (font == Font::Interface).then_some(OPTICAL);
        let shaped = harfrust::shape(&ShaperFont::new(of), &mut buffer, ShapeOptions::new().features(features).point_size(size).plan(Some(&plans[at].1)));
        if shaped.is_ok() {
            let new = out.len();
            out.extend(buffer.glyph_infos().iter().zip(buffer.glyph_positions()).map(|(info, position)| Glyph {
                face,
                id: info.glyph_id as u16,
                cluster: info.cluster + range.start as u32,
                x: position.x_offset as f32 * scale,
                y: position.y_offset as f32 * scale,
                advance: position.x_advance as f32 * scale,
            }));
            if leftwards {
                // They come as they are to be seen, and those of one letter stay so.
                out[new..].reverse();
                out[new..].chunk_by_mut(|a, b| a.cluster == b.cluster).for_each(<[Glyph]>::reverse);
            }
            if font == Font::Mono && !self.primary.contains(&face) {
                self.trim_signs(text, &mut out[new..]);
            }
        }
        self.buffer = buffer;
    }

    /// Many fonts give an arrow or a diamond the room of two letters, most of it blank. Held
    /// to its cell with all of that, it would be half as large as the signs next to it, so
    /// that only what is drawn counts. Letters keep the room between them.
    fn trim_signs(&self, text: &str, glyphs: &mut [Glyph]) {
        let mut cell = None;
        for group in glyphs.chunk_by_mut(|a, b| a.cluster == b.cluster) {
            let [glyph] = group else { continue };
            let Some(sign) = text[glyph.cluster as usize..].graphemes(true).next() else { continue };
            if sign.width() != 1 || sign.chars().any(char::is_alphanumeric) {
                continue;
            }
            if glyph.advance > *cell.get_or_insert_with(|| self.metrics(1.0).advance) * 1.05 {
                trim(self.face(glyph.face), glyph);
            }
        }
    }

    /// The measurements of the regular face, which set the size of a cell.
    pub fn metrics(&self, size: f32) -> Metrics {
        measured(&self.measures, size)
    }

    /// The same of the interface's font, which is opened for it.
    pub fn interface_metrics(&mut self, size: f32) -> Metrics {
        let regular = self.primary(Font::Interface, Style::default());
        let known = self.interface_measures.unwrap_or_else(|| self.face(regular).measures());
        measured(self.interface_measures.insert(known), size)
    }
}

fn measured((all, digit): &(swash::Metrics, f32), size: f32) -> Metrics {
    let m = all.scale(size);
    let advance = digit * if all.units_per_em != 0 { size / all.units_per_em as f32 } else { 1.0 };
    Metrics {
        advance: if advance > 0.0 { advance } else { m.average_width.max(1.0) },
        ascent: m.ascent,
        descent: m.descent.abs(),
        leading: m.leading,
        underline: m.underline_offset,
        strikeout: m.strikeout_offset,
        stroke: m.stroke_size.max(1.0),
        cap_height: m.cap_height,
    }
}

/// Characters a font needs a glyph for: joiners, selectors and the signs that turn the text are
/// handled by shaping and may be missing.
pub(crate) fn significant(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter(|c| !matches!(c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0020}'..='\u{e007f}'))
}

/// Whether it is one of the signs of which two are a flag.
fn is_regional(c: char) -> bool {
    matches!(c, '\u{1f1e6}'..='\u{1f1ff}')
}

/// Whether a cluster asks for its colour form: by a selector, or because one of
/// its characters is an emoji unless told otherwise. That may be a later one,
/// such as a skin tone.
pub(crate) fn wants_color(cluster: &str) -> bool {
    if cluster.contains('\u{fe0e}') {
        return false;
    }
    let pictograph = |c| matches!(c, '\u{1f1e6}'..='\u{1f1ff}' | '\u{1f300}'..='\u{1f64f}' | '\u{1f680}'..='\u{1f6ff}' | '\u{1f7e0}'..='\u{1f7eb}' | '\u{1f90c}'..='\u{1f9ff}' | '\u{1fa70}'..='\u{1faff}');
    let symbol = |c| matches!(c, '⌚' | '⌛' | '⏩'..='⏬' | '⏰' | '⏳' | '◽' | '◾' | '☔' | '☕' | '♈'..='♓' | '♿' | '⚓' | '⚡' | '⚪' | '⚫' | '⚽' | '⚾' | '⛄' | '⛅' | '⛎' | '⛔' | '⛪' | '⛲' | '⛳' | '⛵' | '⛺' | '⛽' | '✅' | '✊' | '✋' | '✨' | '❌' | '❎' | '❓'..='❕' | '❗' | '➕'..='➗' | '➰' | '➿' | '⬛' | '⬜' | '⭐' | '⭕' | '🀄' | '🃏' | '🆎' | '🆑'..='🆚' | '🈁' | '🈚' | '🈯' | '🈲'..='🈶' | '🈸'..='🈺' | '🉐' | '🉑');
    cluster.chars().any(|c| c == '\u{fe0f}' || pictograph(c) || symbol(c))
}

/// Takes the blank on both sides from the room of a glyph.
fn trim(face: &Face, glyph: &mut Glyph) {
    if let Some((left, width)) = face.ink(glyph.id) {
        glyph.x = -left;
        glyph.advance = width;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use fontique::{Collection, CollectionOptions, GenericFamily, SourceCache};

    fn shape(fonts: &mut Fonts, text: &str, style: Style) -> Vec<Glyph> {
        let mut out = Vec::new();
        fonts.shape(text, (Font::Mono, style), false, &mut out);
        out
    }

    #[test]
    fn a_character_looks_the_same_whatever_came_before_it() {
        let data = |before: &str| {
            let mut fonts = Fonts::new(Options::default(), Options::default());
            before.graphemes(true).for_each(|c| {
                fonts.face_for(c, Font::Mono, Style::default());
            });
            let face = fonts.face_for("漢", Font::Mono, Style::default()).unwrap();
            fonts.face(face).data.as_ref().to_vec()
        };
        assert!(data("") == data("あア"));
        assert!(data("") == data("가あ"));
    }

    #[test]
    fn plain_text_uses_the_built_in_font_without_loading_the_system() {
        let mut fonts = Fonts::new(Options::default(), Options::default());
        let glyphs = shape(&mut fonts, "fn main() -> i32", Style::default());
        assert_eq!(glyphs.len(), 16);
        assert!(glyphs.iter().all(|g| g.id != 0 && g.face == fonts.primary[0] && (g.advance - 0.6).abs() < 1e-4));
        assert!(fonts.search.finder().is_unread());
        let bold = shape(&mut fonts, "x", Style { bold: true, italic: false });
        assert_ne!(bold[0].face, glyphs[0].face);
    }

    /// The built-in font with twice the room for each of its glyphs.
    fn roomy() -> Face {
        let mut data = PLEX[0].to_vec();
        let word = |data: &[u8], at: usize| u16::from_be_bytes([data[at], data[at + 1]]);
        let table = |data: &[u8], name: &[u8]| {
            let entry = (0..word(data, 4) as usize).map(|n| 12 + n * 16).find(|&at| &data[at..at + 4] == name).unwrap();
            u32::from_be_bytes(*data[entry + 8..].first_chunk().unwrap()) as usize
        };
        let (count, start) = (word(&data, table(&data, b"hhea") + 34) as usize, table(&data, b"hmtx"));
        for at in (0..count).map(|n| start + n * 4) {
            let doubled = word(&data, at) * 2;
            data[at..at + 2].copy_from_slice(&doubled.to_be_bytes());
        }
        Face::new(Blob::new(Arc::new(data)), 0, Vec::new()).unwrap()
    }

    #[test]
    fn blank_room_around_a_sign_does_not_make_it_small() {
        let mut fonts = Fonts::new(Options::default(), Options::default());
        let face = fonts.add(Arc::new(roomy()));
        let mut lay = |text: &str| {
            let mut out = Vec::new();
            fonts.shape_run(text, 0..text.len(), (face, Font::Mono, false), &mut out);
            out
        };
        let sign = lay("→")[0];
        let (left, width) = roomy().ink(sign.id).unwrap();
        assert!(width > 0.4 && width < 0.7, "{width}");
        assert_eq!((sign.x, sign.advance), (-left, width));
        // Letters would touch without the room between them.
        assert!((lay("a")[0].advance - 1.2).abs() < 1e-3);
    }

    #[test]
    fn metrics_scale_with_size() {
        let fonts = Fonts::new(Options::default(), Options::default());
        let (small, large) = (fonts.metrics(10.0), fonts.metrics(20.0));
        assert!((small.advance - 6.0).abs() < 1e-3 && (large.advance - 12.0).abs() < 1e-3);
        assert!(small.ascent > 5.0 && small.descent > 0.0);
    }

    /// A font whose letters fill their room, 600 units wide at the size 8 and 540 at 12. In bold
    /// they have 120 more. One of the four styles has no file any more.
    fn optical() -> Options {
        let file = |name: &str| Some((format!("{}/tests/fonts/{name}", env!("CARGO_MANIFEST_DIR")).into(), 0));
        Options { files: [file("optical.ttf"), file("optical.ttf"), file("gone.ttf"), None], ..Options::default() }
    }

    #[test]
    fn a_font_with_a_form_for_each_size_has_one_width_and_is_drawn_that_wide() {
        let mut fonts = Fonts::new(Options::default(), optical());
        for (style, width) in [(Style::default(), 0.54), (Style { bold: true, italic: false }, 0.66)] {
            let mut glyphs = Vec::new();
            fonts.shape("a", (Font::Interface, style), false, &mut glyphs);
            assert!((glyphs[0].advance - width).abs() < 1e-3, "{style:?} {}", glyphs[0].advance);
            for size in [8.0, 11.0, 13.0, 28.0, 100.0] {
                let image = crate::Rasterizer::default().draw(fonts.face(glyphs[0].face), glyphs[0].id, size, 0.0, false, crate::Antialias::Grey).unwrap();
                let row = &image.data[..2 * image.width as usize][image.width as usize..];
                let drawn = row.iter().map(|&c| c as f32 / 255.0).sum::<f32>();
                assert!((drawn - width * size).abs() < 0.05, "{style:?} {size}: {drawn}");
            }
        }
        assert!(fonts.search.finder().is_unread());
    }

    const SLANTED: Style = Style { bold: false, italic: true };
    const BOLD: Style = Style { bold: true, italic: false };
    const BOTH: Style = Style { bold: true, italic: true };

    /// The terminal's face of a style: the name of its file, its weight, and how it is slanted.
    fn face_of(fonts: &Fonts, style: Style) -> (String, Option<f32>, Option<f32>) {
        let face = fonts.face(fonts.primary[style.index()]);
        let file = face.path.as_ref().map_or(String::new(), |p| p.file_name().unwrap().to_string_lossy().into());
        (file, face.variations.iter().find(|v| v.axis == *b"wght").map(|v| v.value), face.skew)
    }

    /// One that is named, with a file for plain and for bold text.
    fn named(file: &str) -> Named {
        let path = format!("{}/tests/fonts/{file}", env!("CARGO_MANIFEST_DIR"));
        Named { families: vec!["Some".into()], files: [Some((path.clone().into(), 0)), Some((path.into(), 0)), None, None] }
    }

    #[test]
    fn bold_and_slanted_text_have_the_families_named_for_them() {
        let main = || Options { files: named("optical.ttf").files, bold_weight: 400.0, ..Options::default() };
        let plain = face_of(&Fonts::new(main(), Options::default()), Style::default());
        let some = |skew| ("paints.ttf".to_owned(), Some(400.0), skew);

        // At the weight that is set, even if that is no heavier than the rest.
        let fonts = Fonts::new(Options { bold: named("paints.ttf"), ..main() }, Options::default());
        assert_eq!([Style::default(), BOLD, BOTH].map(|s| face_of(&fonts, s)), [plain.clone(), some(None), some(Some(SLANT))]);
        assert_eq!(face_of(&fonts, SLANTED).0, "optical.ttf");
        assert!(!fonts.face(fonts.primary[BOLD.index()]).embolden);

        // What is slanted goes by that first.
        let fonts = Fonts::new(Options { slanted: named("paints.ttf"), bold: named("optical.ttf"), ..main() }, Options::default());
        assert_eq!([SLANTED, BOLD, BOTH].map(|s| face_of(&fonts, s).0), ["paints.ttf", "optical.ttf", "paints.ttf"]);

        // One that is not there leaves it to the usual ones.
        let gone = || Named { families: vec!["No Such Family".into()], files: Default::default() };
        let fonts = Fonts::new(Options { bold: gone(), slanted: gone(), ..main() }, Options::default());
        let usual = Fonts::new(main(), Options::default());
        assert_eq!(Style::ALL.map(|s| face_of(&fonts, s)), Style::ALL.map(|s| face_of(&usual, s)));
        // What is both has the one for bold text then.
        let fonts = Fonts::new(Options { bold: named("paints.ttf"), slanted: gone(), ..main() }, Options::default());
        assert_eq!([SLANTED, BOTH].map(|s| face_of(&fonts, s).0), ["optical.ttf", "paints.ttf"]);
    }

    #[test]
    fn slanted_text_can_be_upright() {
        let mut fonts = Fonts::new(Options { slants: false, slanted: named("optical.ttf"), ..Options::default() }, Options::default());
        assert_eq!([fonts.primary[SLANTED.index()], fonts.primary[BOTH.index()]], [fonts.primary[0], fonts.primary[BOLD.index()]]);
        // Also what the font lacks, in whichever style it is seen first.
        let [slanted, plain] = [SLANTED, Style::default()].map(|s| fonts.face_for("漢", Font::Mono, s));
        assert_eq!(slanted, plain);
        assert_eq!(fonts.face(slanted.unwrap()).skew, None);
        // The interface has its own say.
        assert_ne!(fonts.primary(Font::Interface, SLANTED), fonts.primary(Font::Interface, Style::default()));
    }

    #[test]
    fn the_interface_has_a_font_of_its_own_and_the_terminal_does_not_take_it() {
        let mut fonts = Fonts::new(Options::default(), optical());
        let face = |fonts: &mut Fonts, font, style| fonts.face_for("a", font, style).unwrap();
        let italic = Style { bold: false, italic: true };
        let own = face(&mut fonts, Font::Interface, Style::default());
        assert_ne!(own, face(&mut fonts, Font::Mono, Style::default()));
        // Its file is gone, so that it goes by the families.
        let slanted = face(&mut fonts, Font::Interface, italic);
        assert!(fonts.face(slanted).data.as_ref() == PLEX[italic.index()]);
        // A sign that only the terminal's font has.
        assert_eq!(fonts.face_for("─", Font::Interface, Style::default()), Some(fonts.primary[0]));
        assert!(fonts.search.finder().is_unread());
        assert!((fonts.metrics(10.0).advance - 6.0).abs() < 1e-3 && (fonts.interface_metrics(10.0).advance - 5.4).abs() < 1e-3);
        // What the person asks for comes before what is best for the size.
        let wanted = Options { variations: vec![Variation { axis: *b"opsz", value: 28.0 }], ..optical() };
        fonts.change(Options::default(), wanted);
        assert!((fonts.interface_metrics(10.0).advance - 3.0).abs() < 1e-3);
    }

    #[test]
    fn a_known_font_without_a_style_has_it_made_of_its_own_letters() {
        let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/IBMPlexMono-Regular.ttf"));
        let mut options = Options { files: [Some((path.clone(), 0)), None, None, None], ..Options::default() };
        let of = |options: &Options| {
            let fonts = Fonts::new(options.clone(), Options::default());
            fonts.primary.map(|id| (fonts.face(id).path.as_deref() == Some(path.as_path()), fonts.face(id).embolden, fonts.face(id).skew))
        };
        assert_eq!(of(&options), [(true, false, None), (true, true, None), (true, false, Some(SLANT)), (true, true, Some(SLANT))]);
        // With a bold of its own only the slant is made.
        options.files[1] = options.files[0].clone();
        assert_eq!(of(&options)[3], (true, false, Some(SLANT)));
    }

    #[test]
    fn signs_that_turn_the_text_need_no_font() {
        let mut fonts = Fonts::new(Options::default(), Options::default());
        assert_eq!(shape(&mut fonts, "a\u{200e}\u{202e}b\u{202c}", Style::default()).len(), 2);
        assert!(fonts.search.finder().is_unread());
    }

    #[test]
    fn combining_marks_share_a_cluster() {
        let mut fonts = Fonts::new(Options::default(), Options::default());
        let glyphs = shape(&mut fonts, "xe\u{301}y", Style::default());
        assert_eq!(glyphs.last().unwrap().cluster, 4);
        assert!(glyphs.iter().filter(|g| g.cluster == 1).count() >= 1);
    }

    #[test]
    fn a_font_fits_the_grid_if_its_signs_are_all_as_wide() {
        let face = |data: &'static [u8]| Face::new(Blob::new(Arc::new(data)), 0, Vec::new()).unwrap();
        assert!(PLEX.into_iter().all(|data| face(data).is_monospaced()));
        // It has no letters at all.
        assert!(!face(include_bytes!("../tests/fonts/emoji.ttf")).is_monospaced());
        let [fixed, all] = installed();
        for names in [&fixed, &all] {
            assert_eq!(names.iter().filter(|n| *n == BUILT_IN).count(), 1);
            assert!(names.is_sorted_by_key(|n| n.to_lowercase()));
        }
        assert!(fixed.iter().all(|n| all.contains(n)));
    }

    /// Needs fonts beyond the built-in one, so it reports what is absent.
    #[test]
    fn missing_characters_fall_back() {
        let mut fonts = Fonts::new(Options::default(), Options::default());
        let installed = fonts.search.finder().system().collection.family_names().any(|n| n.contains("CJK"));
        if installed {
            let glyphs = shape(&mut fonts, "a\u{4e2d}b", Style::default());
            assert!(glyphs.iter().all(|g| g.id != 0));
            assert_ne!(glyphs[0].face, glyphs[1].face);
            assert_eq!(glyphs[0].face, glyphs[2].face);
        } else {
            eprintln!("no CJK font installed; fallback not checked");
        }
    }

    /// The system is replaced by one emoji font, the same on every machine.
    fn with_emoji() -> Fonts {
        let mut collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
        let added = collection.register_fonts(Blob::new(Arc::new(include_bytes!("../tests/fonts/emoji.ttf"))), None);
        collection.set_generic_families(GenericFamily::Emoji, added.iter().map(|family| family.0));
        Fonts::with([Options::default(), Options::default()], Some(System { collection, sources: SourceCache::default() }), None)
    }

    /// The built-in font under a name as long as its own, with one glyph for all these signs.
    fn with_signs(name: &str, signs: &[char]) -> Blob<u8> {
        let mut data = PLEX[0].to_vec();
        let wide = |text: &str| text.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<_>>();
        for (old, new) in [(wide("IBM Plex Mono"), wide(name)), (b"IBM Plex Mono".to_vec(), name.as_bytes().to_vec())] {
            assert_eq!(old.len(), new.len());
            for at in 0..data.len() - old.len() {
                if data[at..].starts_with(&old) {
                    data[at..at + new.len()].copy_from_slice(&new);
                }
            }
        }
        let word = |data: &[u8], at: usize| u16::from_be_bytes([data[at], data[at + 1]]);
        let entry = (0..word(&data, 4) as usize).map(|n| 12 + n * 16).find(|&at| &data[at..at + 4] == b"cmap").unwrap();
        // One table of ranges, each of one sign.
        let mut map = [0u16, 1, 3, 10, 0, 12, 12, 0].iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>();
        let numbers = [16 + 12 * signs.len() as u32, 0, signs.len() as u32];
        map.extend(numbers.iter().flat_map(|v| v.to_be_bytes()));
        map.extend(signs.iter().flat_map(|&c| [c as u32, c as u32, 40]).flat_map(u32::to_be_bytes));
        data.resize(data.len().next_multiple_of(4), 0);
        let place = [data.len() as u32, map.len() as u32];
        data[entry + 8..entry + 16].copy_from_slice(&place.map(u32::to_be_bytes).concat());
        data.extend(map);
        Blob::new(Arc::new(data))
    }

    #[test]
    fn an_icon_comes_from_a_font_of_icons_whatever_was_used_before() {
        let family = |before: &str, asked: &[&str]| {
            let mut collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
            // A font of a script, with a letter of its own where the other has an icon.
            collection.register_fonts(with_signs("AAA Letters A", &['\u{f40}', '\u{f800}', '\u{f801}']), None);
            // Not each font of icons has them all.
            collection.register_fonts(with_signs("ABB Few Icons", &['\u{e0b0}']), None);
            // One for text has its own letter there too.
            collection.register_fonts(with_signs("ACC Of Letter", &['\u{e0b0}', '\u{f800}']), None);
            collection.register_fonts(with_signs("BBB Of Icons ", &['\u{e0b0}', '\u{f120}', '\u{f800}']), None);
            let mut fonts = Fonts::with([Options { families: asked.iter().map(|f| f.to_string()).collect(), ..Options::default() }, Options::default()], Some(System { collection, sources: SourceCache::default() }), None);
            before.graphemes(true).for_each(|c| {
                fonts.face_for(c, Font::Mono, Style::default());
            });
            let mut from = |sign| {
                let face = fonts.face_for(sign, Font::Mono, Style::default()).unwrap();
                fonts.face(face).has('\u{f120}')
            };
            (from("\u{f800}"), from("\u{f801}"))
        };
        assert_eq!(family("", &[]), (true, false));
        assert_eq!(family("\u{f40}\u{f801}", &[]), (true, false));
        // Who names a font wants its signs.
        assert!(!family("", &[BUILT_IN, "AAA Letters A"]).0);
    }

    fn range(from: char, to: char, family: &str) -> Range {
        Range { from, to, family: family.into() }
    }

    #[test]
    fn a_character_goes_by_the_narrowest_range() {
        let of = |ranges: &[Range]| {
            let (pieces, families) = pieces(ranges);
            pieces.into_iter().map(|(from, to, family)| (from, to, families[family].name.to_string())).collect::<Vec<_>>()
        };
        let [a, b, c] = ["A", "B", "C"].map(String::from);
        let wide = range('a', 'z', "A");
        let expected = vec![('a', 'c', a.clone()), ('d', 'f', b.clone()), ('g', 'g', c.clone()), ('h', 'h', b), ('i', 'z', a.clone())];
        assert_eq!(of(&[wide.clone(), range('d', 'h', "B"), range('g', 'g', "C")]), expected);
        assert_eq!(of(&[range('g', 'g', "C"), range('d', 'h', "B"), wide]), expected);
        // To the last character there is, and over those that are none.
        assert_eq!(of(&[range('\u{d7ff}', '\u{e000}', "C"), range('b', char::MAX, "A")]), [('b', '\u{d7fe}', a.clone()), ('\u{d7ff}', '\u{e000}', c), ('\u{e001}', char::MAX, a)]);
        assert!(of(&[range('b', 'a', "A")]).is_empty());
    }

    #[test]
    fn a_range_of_characters_has_the_family_named_for_it() {
        let folder = with_icons("ranges");
        std::fs::write(folder.0.join("fonts/letters.ttf"), with_signs("AAA Letters A", &['a', '★', '\u{f120}'])).unwrap();
        let options = Options { ranges: vec![range('a', 'b', "AAA Letters A"), range('★', '★', "aaa letters a"), range('\u{f000}', '\u{f200}', "AAA Letters A"), range('x', 'x', "No Such Font")], ..Options::default() };
        let plain = Style::default();
        let (mut fonts, woken) = beside_with(&folder, true, options.clone());
        let usual = fonts.primary[0];
        // Until the family is found, a letter is drawn as usual, and a place that would be empty stays so.
        assert_eq!(["c", "a", "x", ICON].map(|c| fonts.face_for(c, Font::Mono, plain)), [Some(usual), Some(usual), Some(usual), None]);
        while fonts.is_searching() {
            woken.recv().unwrap();
            fonts.arrived();
        }
        let own = fonts.face_for("a", Font::Mono, plain).unwrap();
        assert!(own != usual && fonts.face(own).has('★'));
        // What it lacks goes the usual way, and so does what has a family that is not there.
        assert_eq!(["b", "c", "x", "★", ICON].map(|c| fonts.face_for(c, Font::Mono, plain)), [usual, usual, usual, own, own].map(Some));
        // The interface keeps its own letters.
        let interface = fonts.primary(Font::Interface, plain);
        assert_eq!(fonts.face_for("a", Font::Interface, plain), Some(interface));
        // The next start knows both without a look at any font but the one.
        let (mut fonts, woken) = beside_with(&folder, false, options.clone());
        assert_eq!(fonts.absent().count(), 0);
        let own = fonts.face_for("a", Font::Mono, plain).unwrap();
        assert!(own != fonts.primary[0] && fonts.face(own).has('★'));
        assert_eq!(fonts.face_for("x", Font::Mono, plain), Some(fonts.primary[0]));
        assert!(!fonts.is_searching());
        // Who tells of it hears so again.
        woken.try_recv().unwrap();
        assert_eq!(fonts.absent().collect::<Vec<_>>(), ["No Such Font"]);
        // Another font may have come under that name.
        at_a_later_time(&folder.0.join("fonts"), || std::fs::write(folder.0.join("fonts/more.ttf"), with_signs("No Such Font ", &['x'])).unwrap());
        let (mut fonts, _woken) = beside_with(&folder, false, options);
        fonts.face_for("x", Font::Mono, plain);
        assert!(fonts.is_searching());
    }

    /// Has a folder changed so that its time shows it. That moves in steps, and what is done within
    /// one of them leaves it as it was.
    fn at_a_later_time(folder: &Path, change: impl FnOnce()) {
        let time = || std::fs::metadata(folder).unwrap().modified().unwrap();
        let before = time();
        change();
        while time() == before {
            let passing = folder.join("passing");
            std::fs::write(&passing, "").unwrap();
            std::fs::remove_file(&passing).unwrap();
        }
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test").join(format!("fonts-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const ICON: &str = "\u{f120}";

    /// The fonts are those of the folder, or none at all.
    fn beside(folder: &Folder, full: bool) -> (Fonts, std::sync::mpsc::Receiver<()>) {
        beside_with(folder, full, Options::default())
    }

    fn beside_with(folder: &Folder, full: bool, options: Options) -> (Fonts, std::sync::mpsc::Receiver<()>) {
        let (wake, woken) = std::sync::mpsc::channel();
        std::fs::create_dir_all(folder.0.join("state")).unwrap();
        let apart = Apart { memory: Some(folder.0.join("state/found")), wake: Arc::new(move || _ = wake.send(())) };
        let fonts = Fonts::with([options, Options::default()], None, Some(apart));
        goes_by(&fonts, folder);
        fonts.search.finder().open(|| {
            let mut collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
            if full {
                collection.load_fonts_from_paths([folder.0.join("fonts")]);
                note(folder);
            }
            System { collection, sources: SourceCache::default() }
        });
        (fonts, woken)
    }

    fn goes_by(fonts: &Fonts, folder: &Folder) {
        std::fs::create_dir_all(folder.0.join("notes")).unwrap();
        let mut finder = fonts.search.finder();
        (finder.folders, finder.notes_from) = (["fonts", "notes"].map(|f| folder.0.join(f)).into(), 1);
    }

    /// Notes which fonts there are, if they are others than last time, as fontconfig does.
    fn note(folder: &Folder) {
        let mut names = Vec::new();
        let mut left = vec![folder.0.join("fonts")];
        while let Some(at) = left.pop() {
            for path in std::fs::read_dir(at).unwrap().map(|e| e.unwrap().path()) {
                if path.is_dir() { left.push(path) } else { names.push(path.file_name().unwrap().to_str().unwrap().to_string()) }
            }
        }
        names.sort();
        let note = folder.0.join("notes").join(names.join("+"));
        if !note.exists() {
            at_a_later_time(&folder.0.join("notes"), || std::fs::write(note, "").unwrap());
        }
    }

    fn with_icons(name: &str) -> Folder {
        let folder = Folder::new(name);
        std::fs::create_dir_all(folder.0.join("fonts")).unwrap();
        std::fs::write(folder.0.join("fonts/icons.ttf"), with_signs("BBB Of Icons ", &['\u{e0b0}', '\u{f120}'])).unwrap();
        let (mut fonts, woken) = beside(&folder, true);
        assert_eq!(fonts.face_for(ICON, Font::Mono, Style::default()), None);
        woken.recv().unwrap();
        assert!(fonts.arrived());
        folder
    }

    /// Whether a new start knows where the icon is, without a look at any other font.
    fn is_known(folder: &Folder) -> bool {
        let (mut fonts, woken) = beside(folder, false);
        let face = fonts.face_for(ICON, Font::Mono, Style::default());
        if face.is_none() {
            woken.recv().unwrap();
        }
        face.is_some_and(|f| fonts.face(f).has('\u{f120}'))
    }

    #[test]
    fn each_style_has_its_own_form_of_a_font_for_a_script_whichever_is_seen_first() {
        let plain = Style::default();
        for order in [[SLANTED, plain, BOLD], [BOLD, plain, SLANTED], [plain, BOLD, SLANTED]] {
            let folder = Folder::new("first-seen");
            std::fs::create_dir_all(folder.0.join("fonts")).unwrap();
            // It has neither a bold nor an italic, so they are made of it.
            std::fs::write(folder.0.join("fonts/han.ttf"), with_signs("BBB OfChinese", &['字', '漢'])).unwrap();
            let look = |fonts: &mut Fonts, text, style| fonts.face_for(text, Font::Mono, style).map(|f| (fonts.face(f).embolden, fonts.face(f).skew.is_some()));
            for style in order {
                // Each start knows what the ones before it found, and takes none of it for this.
                let (mut fonts, woken) = beside(&folder, true);
                assert_eq!(look(&mut fonts, "漢", style), None, "{style:?} of {order:?}");
                woken.recv().unwrap();
                assert!(fonts.arrived());
                assert_eq!(look(&mut fonts, "漢", style), Some((style.bold, style.italic)), "{style:?} of {order:?}");
            }
            // Without any font of the system, so that all comes from what is remembered.
            let (mut fonts, _) = beside(&folder, false);
            for (style, text) in order.into_iter().flat_map(|s| [(s, "漢"), (s, "字")]) {
                assert_eq!(look(&mut fonts, text, style), Some((style.bold, style.italic)), "{style:?} {text} of {order:?}");
            }
        }
    }

    #[test]
    fn the_place_of_a_sign_stays_empty_until_its_font_is_found() {
        let folder = with_icons("apart");
        for full in [true, false] {
            std::fs::remove_dir_all(folder.0.join("state")).unwrap();
            let (mut fonts, woken) = beside(&folder, full);
            let text = format!("a{ICON}b");
            let early = shape(&mut fonts, &text, Style::default());
            assert_eq!(early.iter().map(|g| g.cluster).collect::<Vec<_>>(), [0, 1, 4]);
            let image = crate::Rasterizer::default().draw(fonts.face(early[1].face), early[1].id, 20.0, 0.0, false, crate::Antialias::Grey);
            assert!(image.is_none());
            // It is asked for once, however often it is drawn meanwhile.
            assert_eq!(shape(&mut fonts, &text, Style::default()), early);
            woken.recv().unwrap();
            assert!(fonts.is_searching() && fonts.arrived());
            assert!(!fonts.is_searching() && !fonts.arrived());
            let late = shape(&mut fonts, &text, Style::default());
            assert_eq!((late[0], late[2]), (early[0], early[2]));
            // What no font has is a box in the font asked for.
            assert_eq!(fonts.face(late[1].face).has('\u{f120}'), full);
            assert_eq!((late[1].face == fonts.primary[0], late[1].id == 0), (!full, !full));
        }
    }

    #[test]
    fn what_was_found_is_known_at_the_next_start_until_the_fonts_change() {
        assert!(is_known(&with_icons("known")));

        // Another font may be the better one now.
        let more = with_icons("more");
        at_a_later_time(&more.0.join("fonts"), || std::fs::write(more.0.join("fonts/other.ttf"), with_signs("ABB Few Icons", &['\u{e0b0}'])).unwrap());
        assert!(!is_known(&more));

        let less = with_icons("less");
        at_a_later_time(&less.0.join("fonts"), || std::fs::remove_file(less.0.join("fonts/icons.ttf")).unwrap());
        assert!(!is_known(&less));

        // The folder does not show that the file has another content.
        let other = with_icons("other");
        std::fs::write(other.0.join("fonts/icons.ttf"), with_signs("BBB Of Icons ", &['\u{e0b0}', '\u{f121}', '\u{f122}'])).unwrap();
        assert!(!is_known(&other));

        let broken = with_icons("broken");
        let memory = broken.0.join("state/found");
        let whole = std::fs::read(&memory).unwrap();
        for damaged in [&whole[..whole.len() / 2], b"\xff\xfe\0", b""] {
            std::fs::write(&memory, damaged).unwrap();
            assert!(!is_known(&broken));
        }
    }

    #[test]
    fn a_font_that_comes_after_the_list_was_read_is_looked_for_at_the_next_start() {
        // Other settings go on with the same list, and a font below the folder shows in the notes alone.
        for (changes, place) in [(false, "fonts/other.ttf"), (true, "fonts/other.ttf"), (false, "fonts/sub/other.ttf")] {
            let folder = with_icons("meanwhile");
            at_a_later_time(&folder.0.join("fonts"), || std::fs::create_dir_all(folder.0.join("fonts/sub")).unwrap());
            let (mut fonts, woken) = beside(&folder, true);
            at_a_later_time(folder.0.join(place).parent().unwrap(), || std::fs::write(folder.0.join(place), with_signs("ABB Few Icons", &['\u{f120}'])).unwrap());
            note(&folder);
            if changes {
                fonts.change(Options::default(), Options::default());
                goes_by(&fonts, &folder);
            }
            assert_eq!(fonts.face_for(ICON, Font::Mono, Style::default()), None);
            woken.recv().unwrap();
            assert!(fonts.arrived());
            assert!(!is_known(&folder), "the new one was never looked at: {changes} {place}");
        }
    }

    #[test]
    fn once_the_fonts_have_changed_one_start_looks_and_the_next_one_knows() {
        let folder = with_icons("once");
        let notes = || std::fs::read_dir(folder.0.join("notes")).unwrap().count();
        for name in ["one.ttf", "two.ttf"] {
            at_a_later_time(&folder.0.join("fonts"), || std::fs::write(folder.0.join("fonts").join(name), with_signs("ABB Few Icons", &['\u{e0b0}'])).unwrap());
            assert!(!is_known(&folder));
            let before = notes();
            let (mut fonts, woken) = beside(&folder, true);
            assert_eq!(notes(), before + 1, "to read the list has the system note it");
            assert_eq!(fonts.face_for(ICON, Font::Mono, Style::default()), None);
            woken.recv().unwrap();
            assert!(is_known(&folder), "looked for again after {name}");
        }
    }

    /// The folder tells nothing of a font that went into one below it.
    #[test]
    fn that_no_font_has_a_sign_is_forgotten_when_the_app_ends() {
        let folder = with_icons("later");
        let sub = folder.0.join("fonts/sub");
        at_a_later_time(&folder.0.join("fonts"), || std::fs::create_dir_all(&sub).unwrap());
        let ask = |sign: &str| {
            let (mut fonts, woken) = beside(&folder, true);
            assert_eq!(fonts.face_for(sign, Font::Mono, Style::default()), None);
            woken.recv().unwrap();
            assert!(fonts.arrived());
            fonts.face_for(sign, Font::Mono, Style::default()) != Some(fonts.primary[0])
        };
        assert!(ask(ICON));
        assert!(!ask("\u{f121}"));
        let before = std::fs::metadata(folder.0.join("fonts")).unwrap().modified().unwrap();
        std::fs::write(sub.join("more.ttf"), with_signs("ABB Few Icons", &['\u{e0b0}', '\u{f121}'])).unwrap();
        assert_eq!(std::fs::metadata(folder.0.join("fonts")).unwrap().modified().unwrap(), before);
        assert!(ask("\u{f121}"));
    }

    #[test]
    fn what_stands_in_is_kept_up_to_a_bound() {
        let mut fonts = Fonts::with([Options::default(), Options::default()], Some(System { collection: Collection::new(CollectionOptions { shared: false, system_fonts: false }), sources: SourceCache::default() }), None);
        for n in 0..40_000u32 {
            let marks: String = (0..6).map(|at| char::from_u32(0x1ab0 + (n >> (2 * at)) % 4).unwrap()).collect();
            fonts.face_for(&format!("{}{marks}", char::from_u32(0x4e00 + n % 20_000).unwrap()), Font::Mono, Style::default());
        }
        let (count, bytes) = fonts.fallback.size();
        assert!(count > 1000 && bytes <= 2 * MOST, "{count} {bytes}");
    }

    #[test]
    fn emoji_sequences_are_one_glyph_with_colour() {
        let mut fonts = with_emoji();
        let mut rasterizer = crate::Rasterizer::default();
        for text in ["😀", "😀\u{fe0f}", "👩\u{200d}💻", "🇩🇪", "1\u{fe0f}\u{20e3}", "👍🏽", "☝🏽", "❤\u{fe0f}", "❤\u{fe0f}\u{200d}🔥", "❤\u{200d}🔥"] {
            let glyphs = shape(&mut fonts, text, Style::default());
            assert_eq!(glyphs.len(), 1, "{text}");
            let face = fonts.face(glyphs[0].face);
            assert!(glyphs[0].id != 0 && face.color, "{text}");
            let image = rasterizer.draw(face, glyphs[0].id, 20.0, 0.0, false, crate::Antialias::Grey).expect(text);
            assert_eq!(image.content, crate::Content::Color, "{text}");
        }
        let mixed = shape(&mut fonts, "1😀1", Style::default());
        let faces: Vec<bool> = mixed.iter().map(|g| fonts.face(g.face).color).collect();
        assert_eq!(faces, [false, true, false]);
    }

    /// What each letter of a text gives when it is shaped alone.
    fn apart(fonts: &mut Fonts, text: &str) -> Vec<Glyph> {
        let alone = |(at, letter): (usize, &str)| {
            shape(fonts, letter, Style::default()).into_iter().map(move |g| Glyph { cluster: at as u32, ..g }).collect::<Vec<_>>()
        };
        text.grapheme_indices(true).flat_map(alone).collect()
    }

    #[test]
    fn flags_in_a_row_are_paired_as_unicode_has_it_and_not_as_the_font_would() {
        let mut fonts = with_emoji();
        // The font knows DE alone. In ED ED it would find one across the two.
        for text in ["🇪🇩🇪🇩", "🇩🇩🇪🇪", "a🇪🇩🇪🇩🇩🇪b", "🇩🇪🇪🇩🇪"] {
            assert_eq!(shape(&mut fonts, text, Style::default()), apart(&mut fonts, text), "{text}");
        }
        let flag = shape(&mut fonts, "🇩🇪", Style::default())[0];
        let row = shape(&mut fonts, "🇩🇪🇩🇪🇩🇪", Style::default());
        assert_eq!(row, [0, 8, 16].map(|cluster| Glyph { cluster, ..flag }));
    }

    #[test]
    fn a_selector_or_the_character_itself_decides_on_colour() {
        for text in ["❤\u{fe0f}", "©\u{fe0f}", "😀", "🇩🇪", "🆗", "🈚", "🃏", "☝🏽", "❤\u{200d}🔥", "⚡"] {
            assert!(wants_color(text), "{text}");
        }
        for text in ["❤\u{fe0e}", "❤", "😀\u{fe0e}", "©", "1", "a", "→", "中"] {
            assert!(!wants_color(text), "{text}");
        }
    }
}
