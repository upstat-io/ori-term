//! Characters that a program loads: the small dots of DEC's soft fonts, and the outlines of
//! the Glyph Protocol. What is printed keeps the character that stood there at the time, so
//! nothing that is loaded later changes text that a person has read already.
//!
//! All of it is bounded. A pane holds [`MOST`] bytes of these at the most, and what only its
//! scrollback still shows counts too.

mod paths;
pub mod protocol;
mod soft;

pub use paths::{Cap, Color, Gradient, Join, Kind, Layer, Paint, Rule, Spread, Step};
pub use protocol::{Fit, Inks, Paths, Place};
pub use soft::{Dots, SoftSet};

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// What a pane may hold. A thousand icons of the usual size take a quarter of it.
pub const MOST: usize = 4 << 20;

/// The characters that the Glyph Protocol may load.
pub const BLOCK: std::ops::RangeInclusive<char> = '\u{100000}'..='\u{1003ff}';

/// Numbers that are given once in the whole process.
fn fresh() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// One character. It never changes, so its number says all that an image of it depends on.
#[derive(Debug)]
pub struct Loaded {
    pub id: u64,
    pub shape: Shape,
    /// Drawn over the next cell too, if that is blank.
    pub wide: bool,
    /// Gives the room back with the last cell that shows it, whichever thread drops that.
    _share: Share,
}

impl PartialEq for Loaded {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Dots(Dots),
    Paths(Paths),
}

impl Shape {
    /// What it takes, with the counts and the number around it.
    fn bytes(&self) -> usize {
        let own = match self {
            Self::Dots(dots) => size_of_val(&*dots.rows),
            Self::Paths(paths) => paths.text.len(),
        };
        size_of::<Loaded>() + 2 * size_of::<usize>() + own
    }
}

impl Loaded {
    /// All of it as printable ASCII, for whoever takes the pane over.
    pub fn told(&self) -> String {
        match &self.shape {
            Shape::Dots(dots) => format!("dots;{}", dots.told()),
            Shape::Paths(paths) => format!("paths;{}", paths.told(self.wide)),
        }
    }

    /// The same character, held by another pane and within the limits of that.
    pub fn from_told(store: &mut Option<Box<Store>>, text: &str) -> Option<Arc<Self>> {
        let (shape, wide) = match text.split_once(';')? {
            ("dots", rest) => (Shape::Dots(Dots::from_told(rest)?), false),
            ("paths", rest) => {
                let (keys, outline) = rest.rsplit_once(';')?;
                let (paths, wide) = Paths::read(&keys.split(';').collect::<Vec<_>>(), outline.as_bytes()).ok()?;
                (Shape::Paths(paths), wide)
            }
            _ => return None,
        };
        store.get_or_insert_default().room.take(shape, wide)
    }
}

/// How much of a pane's limit is in use.
#[derive(Debug, Clone, Default)]
struct Room(Arc<AtomicUsize>);

impl Room {
    fn take(&self, shape: Shape, wide: bool) -> Option<Arc<Loaded>> {
        let bytes = shape.bytes();
        let more = |held: usize| held.checked_add(bytes).filter(|all| *all <= MOST);
        self.0.fetch_update(Ordering::Relaxed, Ordering::Relaxed, more).ok()?;
        Some(Arc::new(Loaded { id: fresh(), shape, wide, _share: Share { bytes, room: self.clone() } }))
    }
}

#[derive(Debug)]
struct Share {
    bytes: usize,
    room: Room,
}

impl Drop for Share {
    fn drop(&mut self) {
        self.room.0.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// What a pane has loaded. It is made with the first of it.
#[derive(Debug, Default)]
pub struct Store {
    fonts: soft::Fonts,
    /// By their place in the block, and no longer than the last of them needs.
    glossary: Vec<Option<Arc<Loaded>>>,
    room: Room,
    revision: u64,
}

impl Store {
    /// Another number after each change, and never one that any store had before.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The bytes held, with what only cells still show.
    pub fn held(&self) -> usize {
        self.room.0.load(Ordering::Relaxed)
    }

    /// Forgets all that was loaded. The count stays for as long as text shows any of it, or a
    /// program could go over the limit by loading and resetting in turn.
    pub fn reset(store: &mut Option<Box<Self>>) {
        if let Some(this) = store {
            this.fonts = soft::Fonts::default();
            this.glossary = Vec::new();
            this.revision = fresh();
            if this.held() == 0 {
                *store = None;
            }
        }
    }

    /// DECDLD, with its parameters and all that follows the `{`.
    pub fn soft(store: &mut Option<Box<Self>>, params: &[Option<u16>], body: &[u8]) {
        let Some(load) = soft::Load::read(params, body) else { return };
        let this = store.get_or_insert_default();
        if this.fonts.load(load, &this.room) {
            this.revision = fresh();
        }
    }

    /// The set with this name, the one that was loaded last if there are two.
    pub fn set_named(&self, before: &[u8], end: u8, wide: bool) -> Option<SoftSet> {
        self.fonts.named(before, end, wide)
    }

    /// The character at a byte from 20 to 7F.
    pub fn in_set(&self, set: SoftSet, byte: u8) -> Option<&Arc<Loaded>> {
        self.fonts.at(set, byte)
    }

    /// The one that stands for a character of the [`BLOCK`].
    pub fn at(&self, c: char) -> Option<&Arc<Loaded>> {
        self.glossary.get(slot(c)?)?.as_ref()
    }

    /// Whether there was room for it. The same again keeps what is there, and its image.
    fn put(&mut self, slot: usize, paths: Paths, wide: bool) -> bool {
        let shape = Shape::Paths(paths);
        if self.glossary.get(slot).is_some_and(|old| old.as_ref().is_some_and(|o| o.wide == wide && o.shape == shape)) {
            return true;
        }
        let Some(loaded) = self.room.take(shape, wide) else { return false };
        if self.glossary.len() <= slot {
            self.glossary.resize(slot + 1, None);
        }
        self.glossary[slot] = Some(loaded);
        self.revision = fresh();
        true
    }

    fn clear(&mut self, slot: Option<usize>) {
        match slot {
            None => self.glossary = Vec::new(),
            Some(slot) => {
                if let Some(held) = self.glossary.get_mut(slot) {
                    *held = None;
                }
            }
        }
        self.revision = fresh();
    }

    /// Which character stands where, as numbers with spaces between. The characters are told
    /// apart from it, once each, under the numbers that are given here.
    pub fn told(&self, mut number: impl FnMut(&Arc<Loaded>) -> usize) -> String {
        let mut out = self.fonts.told(&mut number);
        for (slot, loaded) in self.glossary.iter().enumerate() {
            if let Some(loaded) = loaded {
                out.extend([slot, number(loaded)]);
            }
        }
        out.iter().map(usize::to_string).collect::<Vec<_>>().join(" ")
    }

    /// Takes over what another store told, with the characters by their numbers. Nothing
    /// changes if that is not understood.
    pub fn hear_told(&mut self, text: &str, loaded: impl Fn(usize) -> Option<Arc<Loaded>>) -> bool {
        self.read_told(text, loaded).is_some()
    }

    fn read_told(&mut self, text: &str, loaded: impl Fn(usize) -> Option<Arc<Loaded>>) -> Option<()> {
        let mut numbers = text.split(' ').map(|n| n.parse::<usize>().ok());
        let fonts = soft::Fonts::from_told(&mut numbers, &loaded)?;
        let mut glossary = Vec::new();
        while let Some(at) = numbers.next() {
            let at = at.filter(|at| *at < SLOTS)?;
            let one = loaded(numbers.next()??).filter(|l| matches!(l.shape, Shape::Paths(_)))?;
            if glossary.len() <= at {
                glossary.resize(at + 1, None);
            }
            glossary[at] = Some(one);
        }
        (self.fonts, self.glossary, self.revision) = (fonts, glossary, fresh());
        Some(())
    }
}

const SLOTS: usize = *BLOCK.end() as usize - *BLOCK.start() as usize + 1;

fn slot(c: char) -> Option<usize> {
    BLOCK.contains(&c).then(|| c as usize - *BLOCK.start() as usize)
}
