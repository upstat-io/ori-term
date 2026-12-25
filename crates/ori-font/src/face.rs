//! One font at one place in its design space.

use fontique::{Blob, QueryFont, SourceCache, SourceId, SourceInfo, SourceKind};
use harfrust::{Font, Tag};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Variation {
    pub axis: [u8; 4],
    pub value: f32,
}

pub struct Face {
    pub(crate) data: Blob<u8>,
    pub(crate) index: u32,
    pub(crate) font: Font,
    pub(crate) variations: Vec<Variation>,
    /// The family has no bold, so strokes are thickened instead.
    pub(crate) embolden: bool,
    /// The family has no italic, so glyphs are slanted by this many degrees.
    pub(crate) skew: Option<f32>,
    pub(crate) color: bool,
    /// The file it was found in.
    pub(crate) path: Option<Arc<Path>>,
}

impl Face {
    pub(crate) fn new(data: Blob<u8>, index: u32, variations: Vec<Variation>) -> Option<Self> {
        let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(data.clone());
        let mut font = Font::new(harfrust::font::Blob::from(shared), index)?;
        if !variations.is_empty() {
            font = font.instance_builder().variations(variations.iter().map(|v| (Tag::new(&v.axis), v.value))).build();
        }
        let table = |tag: &[u8; 4]| swash::FontRef::from_index(data.as_ref(), index as usize).is_some_and(|f| f.table(swash::tag_from_bytes(tag)).is_some());
        let color = [b"COLR", b"CBDT", b"sbix"].into_iter().any(table);
        Some(Self { data, index, font, variations, embolden: false, skew: None, color, path: None })
    }

    /// One whose file is known. Its pages are read when they are needed, as with those of the system.
    pub(crate) fn open(path: &Path, index: u32, variations: Vec<Variation>) -> Option<Self> {
        let path: Arc<Path> = path.into();
        let source = SourceInfo::new(SourceId::new(), SourceKind::Path(path.clone()));
        let mut face = Self::new(SourceCache::default().get(&source)?, index, variations)?;
        face.path = Some(path);
        Some(face)
    }

    /// Whether both draw the same.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        let data = self.data.id() == other.data.id() || self.path.is_some() && self.path == other.path;
        data && (self.index, self.embolden, self.skew) == (other.index, other.embolden, other.skew) && self.variations == other.variations
    }

    pub(crate) fn from_query(found: &QueryFont, extra: &[Variation]) -> Option<Self> {
        let mut variations: Vec<Variation> =
            found.synthesis.variation_settings().iter().map(|(tag, value)| Variation { axis: tag.into_bytes(), value: *value }).collect();
        variations.retain(|v| !extra.iter().any(|e| e.axis == v.axis));
        variations.extend_from_slice(extra);
        let mut face = Self::new(found.blob.clone(), found.index, variations)?;
        face.embolden = found.synthesis.embolden();
        face.skew = found.synthesis.skew();
        Some(face)
    }

    /// Where the ink of a glyph starts and how wide it is, in ems. A picture has none.
    pub(crate) fn ink(&self, glyph: u16) -> Option<(f32, f32)> {
        const EM: f32 = 1024.0;
        let variations = self.variations.iter().map(|v| (swash::tag_from_bytes(&v.axis), v.value));
        let mut context = swash::scale::ScaleContext::new();
        let bounds = context.builder(self.swash()?).size(EM).variations(variations).build().scale_outline(glyph)?.bounds();
        Some((bounds.min.x / EM, bounds.width() / EM)).filter(|(_, width)| *width > 0.0)
    }

    /// The metrics in the font's own units, and how far a digit goes in them.
    pub(crate) fn measures(&self) -> (swash::Metrics, f32) {
        let Some(font) = self.swash() else { return Default::default() };
        let settings = self.variations.iter().map(|v| (swash::tag_from_bytes(&v.axis), v.value));
        let coords: Vec<_> = font.variations().normalized_coords(settings).collect();
        (font.metrics(&coords), font.glyph_metrics(&coords).advance_width(font.charmap().map('0')))
    }

    pub(crate) fn has(&self, c: char) -> bool {
        self.font.charmap().map_unicode(c).is_some_and(|g| g.to_u32() != 0)
    }

    /// Whether narrow and wide letters take the same room.
    pub(crate) fn is_monospaced(&self) -> bool {
        let Some(font) = self.swash() else { return false };
        let (charmap, metrics) = (font.charmap(), font.glyph_metrics(&[]));
        let width = |c: char| Some(charmap.map(c)).filter(|g| *g != 0).map(|g| metrics.advance_width(g));
        let first = width('i');
        first.is_some_and(|w| w > 0.0) && ['M', 'W', '.', '0', 'l'].into_iter().all(|c| width(c) == first)
    }

    pub(crate) fn swash(&self) -> Option<swash::FontRef<'_>> {
        swash::FontRef::from_index(self.data.as_ref(), self.index as usize)
    }
}
