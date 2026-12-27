//! Pictures on a screen: what was sent, where it is shown, and how much is kept.
//! Which protocol they came by is not known here.
//!
//! A picture is tied to the stable number of the row it starts in, so that it
//! goes with the text into the scrollback without being touched.

mod animation;
mod diacritics;
mod film;
mod frames;
mod placeholder;
mod placement;

pub use animation::{Direction, Pace};
use animation::{Motion, USUAL};
use frames::{compose, over, serial};
pub(crate) use film::{After, Inks, Part};
pub use film::Film;
pub use frames::{Blend, Frame};
pub use placeholder::{PLACEHOLDER, Run, Tie, runs};
pub use placement::{Area, Fixed, Placement};

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

/// The longest side of a picture, in pixels.
pub const MOST_SIDE: u32 = 10_000;
/// The most bytes of pixels a terminal keeps unless it is told another number: a few pictures
/// as large as the largest displays.
pub const MOST_HELD: usize = 160 << 20;
/// What a picture counts for beside its pixels, so that a flood of tiny ones
/// meets the same bound.
const OVERHEAD: usize = 1024;
const MOST_PLACEMENTS: usize = 4096;
/// This part of the bound may be let go of beyond what is needed, or each of many small
/// pictures would have all others looked through once it is reached.
pub(crate) const SPARED: usize = 64;
pub(crate) const MOST_FRAMES: usize = 4096;
/// Layers of larger pictures stay apart, since making one of them takes longer than a
/// frame.
const MOST_MERGED: usize = 10 << 20;

/// Why something could not be done. No words of the program's are kept: a reply
/// that repeated them could type into a shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Invalid,
    Unsupported,
    Missing,
    TooLittle,
    TooLarge,
    Full,
    /// What it is to be tied to is not there, hangs on it in turn, or on too many others.
    NoParent,
    Cycle,
    TooDeep,
    /// A file that was named could not be read. Why is not told, as that says which there are.
    Unreadable,
    Forbidden,
    /// More of a picture of which nothing came before.
    Stray,
}

/// The bytes a picture of this size takes, if that is no more than `most` with all it needs.
pub fn bytes(width: u32, height: u32, most: usize) -> Result<usize, Fault> {
    if width == 0 || height == 0 {
        return Err(Fault::Invalid);
    }
    if width > MOST_SIDE || height > MOST_SIDE {
        return Err(Fault::TooLarge);
    }
    let bytes = width as usize * height as usize * 4;
    if bytes + OVERHEAD > most { Err(Fault::TooLarge) } else { Ok(bytes) }
}

#[derive(Debug)]
pub struct Image {
    /// What a program calls it; several may have the same number, but not id.
    pub number: u32,
    /// Whether a program can still speak of it when it is shown nowhere.
    named: bool,
    pub width: u32,
    pub height: u32,
    frames: Vec<Frame>,
    current: usize,
    motion: Motion,
    /// The numbers of its colours, if it changes with those of the terminal.
    indexed: Option<Indexed>,
    /// Its only frame is drawn from this as it moves.
    film: Option<Box<Film>>,
    /// It is needed for a short time only, so it goes before others.
    pub brief: bool,
    /// Older pictures make room first.
    age: u64,
}

impl Image {
    /// `frame` has as many bytes as `bytes` gives for the size.
    pub fn new(number: u32, named: bool, width: u32, height: u32, frame: Frame) -> Self {
        let age = frame.serial;
        Self { number, named, width, height, frames: vec![frame], current: 0, motion: Motion::default(), indexed: None, film: None, brief: false, age }
    }

    /// One of colours that have numbers, with an opacity after each if there are two bytes
    /// for a pixel.
    pub fn indexed(number: u32, named: bool, width: u32, height: u32, data: Vec<u8>, colors: &Colors) -> Self {
        let indexed = Indexed { alpha: data.len() > width as usize * height as usize, data };
        let frame = Frame::new(indexed.paint(colors));
        Self { indexed: Some(indexed), ..Self::new(number, named, width, height, frame) }
    }

    /// One that moves without end. The frame it was made with is the first.
    pub fn with_film(self, film: Film) -> Self {
        let mut image = Self { film: Some(Box::new(film)), ..self };
        image.motion.pace = Pace::Looping;
        image
    }

    /// Whether its pixels are made from something else, so that nobody else may change them.
    fn is_made(&self) -> bool {
        self.indexed.is_some() || self.film.is_some()
    }

    /// The memory that takes long to give back.
    fn into_memory(self) -> impl Iterator<Item = Arc<Vec<u8>>> {
        self.frames.into_iter().map(|f| f.pixels).chain(self.film.into_iter().flat_map(|f| f.into_memory()))
    }

    pub(crate) fn held(&self) -> usize {
        OVERHEAD + self.film.as_ref().map_or(0, |f| f.held()) + self.indexed.as_ref().map_or(0, |i| i.data.len()) + self.frames.iter().map(|f| f.pixels.len()).sum::<usize>()
    }

    pub fn whole(&self) -> Area {
        Area { x: 0, y: 0, width: self.width, height: self.height }
    }

    /// The one that is shown.
    pub fn frame(&self) -> &Frame {
        &self.frames[self.current]
    }
}

/// What each number of a colour stands for.
pub type Colors = [[u8; 3]; 256];

#[derive(Debug)]
struct Indexed {
    alpha: bool,
    data: Vec<u8>,
}

impl Indexed {
    fn paint(&self, colors: &Colors) -> Vec<u8> {
        let paint = |index: u8, alpha: u8| {
            let [r, g, b] = colors[index as usize];
            [r, g, b, alpha]
        };
        if self.alpha { self.data.as_chunks::<2>().0.iter().flat_map(|&[i, a]| paint(i, a)).collect() } else { self.data.iter().flat_map(|&i| paint(i, 255)).collect() }
    }
}

/// Two pictures at one place, which can become one.
pub struct Layers {
    above: u32,
    below: u32,
    top: Arc<Vec<u8>>,
    bottom: Arc<Vec<u8>>,
}

impl Layers {
    /// The pixels of both together.
    pub fn merge(&self) -> Vec<u8> {
        let pairs = self.top.as_chunks::<4>().0.iter().zip(self.bottom.as_chunks::<4>().0);
        pairs.flat_map(|(top, bottom)| over(*top, *bottom)).collect()
    }
}

/// Which frame to put pixels into. Zero is a new one.
#[derive(Debug, Clone, Copy, Default)]
pub struct Drawing {
    pub frame: usize,
    /// What a new one starts as: another, or for zero this colour.
    pub base: usize,
    pub ground: [u8; 4],
    /// For how many milliseconds it shows, less than zero for not at all. Zero leaves it.
    pub gap: i32,
}

/// Which placements to take away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    OnScreen,
    /// All of a picture's, or the one of this name.
    Image { id: u32, placement: u32 },
    Ids { first: u32, last: u32 },
    Cell { line: u64, column: usize, z: Option<i32> },
    Column(usize),
    Line(u64),
    Layer(i32),
}

fn signed(lines: Range<u64>) -> Range<i64> {
    lines.start as i64..lines.end as i64
}

const ALL: u8 = u8::MAX;

/// One screen's pictures. Without any it holds no memory.
#[derive(Debug)]
pub struct Graphics {
    images: BTreeMap<u32, Image>,
    /// Those of them that no program can speak of.
    nameless: Vec<u32>,
    /// So many of the last of those were not looked for yet. The others are shown somewhere, as
    /// nothing went since. From `ALL` on it may be any of them.
    ///
    /// A byte, as this and `free` have room beside the flags. Where this struct is larger the compiler
    /// may lay out the terminal otherwise, and then each line of plain output can cost more.
    new: u8,
    /// No id above this one is free.
    free: u32,
    /// How many there are of each size, in bytes of a frame.
    sizes: BTreeMap<usize, usize>,
    placements: Vec<Placement>,
    held: usize,
    /// The most that may be held here, which is what other screens leave.
    most: usize,
    revision: u64,
    /// Whether any placement may belong to its cells.
    fixed: bool,
    /// Whether any may have no row of its own.
    loose: bool,
    /// Whether any picture may move.
    moving: bool,
    /// The colours that those pictures have that change with them.
    colors: Option<Box<Colors>>,
    /// The last that a placement got.
    key: u64,
    /// What a picture that went was kept in, as long as another of its size stays.
    /// A film sends dozens of those a second, and new memory costs more for each
    /// than reading it does.
    spare: Option<Arc<Vec<u8>>>,
    /// Pixels of pictures that went. Giving large memory back takes long, which is left
    /// to whoever takes them.
    gone: Vec<Arc<Vec<u8>>>,
}

impl Default for Graphics {
    fn default() -> Self {
        Self::new(MOST_HELD)
    }
}

impl Graphics {
    /// One that keeps so many bytes at the most.
    pub(crate) fn new(most: usize) -> Self {
        Self { most, images: BTreeMap::new(), nameless: Vec::new(), new: 0, free: u32::MAX, sizes: BTreeMap::new(), placements: Vec::new(), held: 0, revision: 0, fixed: false, loose: false, moving: false, colors: None, key: 0, spare: None, gone: Vec::new() }
    }

    /// The memory of all pictures.
    pub(crate) fn held(&self) -> usize {
        self.held + self.spare.as_ref().map_or(0, |s| s.len())
    }

    /// The memory of one picture.
    pub(crate) fn held_by(&self, id: u32) -> usize {
        self.images.get(&id).map_or(0, Image::held)
    }

    /// The bytes that a new frame takes, if this makes one.
    pub(crate) fn needs(&self, id: u32, new: Drawing) -> usize {
        let grows = |i: &&Image| (new.frame == 0 || new.frame > i.frames.len()) && new.base <= i.frames.len() && !i.is_made();
        self.images.get(&id).filter(grows).map_or(0, |i| i.width as usize * i.height as usize * 4)
    }

    pub(crate) fn may_hold(&mut self, most: usize) {
        self.most = most;
    }

    /// Lets go of what is more than this at once.
    pub(crate) fn keep_at_most(&mut self, most: usize) {
        self.most = most;
        let _ = self.make_room(0, None);
    }

    /// Whether nothing is shown, so that scrolling has nothing to move.
    pub fn is_empty(&self) -> bool {
        self.placements.is_empty()
    }

    /// Changes whenever something else may be shown.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn image(&self, id: u32) -> Option<&Image> {
        self.images.get(&id)
    }

    /// The newest picture with a number.
    pub fn numbered(&self, number: u32) -> Option<u32> {
        self.images.iter().filter(|(_, i)| i.number == number).max_by_key(|(_, i)| i.age).map(|(id, _)| *id)
    }

    /// An id for a picture whose program gave none. Counted from the top, away
    /// from those that programs choose, and on from where the last was found.
    pub(crate) fn spare_id(&mut self) -> u32 {
        let taken = self.images.range(..=self.free).rev().zip((1..=self.free).rev());
        self.free -= taken.take_while(|((id, _), free)| *id == free).count() as u32;
        self.free
    }

    /// What has a place of its own in some rows, the lowest layer first.
    pub fn visible(&self, lines: Range<u64>) -> Vec<(&Placement, &Image)> {
        let lines = signed(lines);
        let seen = self.placements.iter().filter(|p| p.loose.is_none() && p.seen_in(&lines));
        let mut seen: Vec<_> = seen.filter_map(|p| Some((p, self.images.get(&p.image)?))).collect();
        // Those that belong to their cells have no name to go by: the latest is on top.
        seen.sort_by_key(|(p, i)| (p.z, p.is_fixed(), if p.is_fixed() { i.age } else { p.image as u64 }));
        seen
    }

    /// Keeps a picture, in place of any with the same id.
    pub fn add(&mut self, id: u32, image: Image) -> Result<(), Fault> {
        let before = self.images.get(&id).map(|i| i.frame().pixels.clone());
        self.remove(id);
        self.make_room(image.held(), None)?;
        self.held += image.held();
        *self.sizes.entry(image.frame().pixels.len()).or_default() += 1;
        if !image.named {
            self.nameless.push(id);
            self.new = self.new.saturating_add(1);
        }
        self.moving |= image.film.is_some();
        self.images.insert(id, image);
        self.keep_spare(before);
        Ok(())
    }

    /// Whether any picture changes with the colours of the terminal.
    pub(crate) fn has_indexed(&self) -> bool {
        self.images.values().any(|i| i.indexed.is_some())
    }

    /// Gives those the colours that there are now.
    pub(crate) fn recolor(&mut self, colors: &Colors) {
        if self.colors.as_deref() == Some(colors) {
            return;
        }
        self.colors = Some(Box::new(*colors));
        for image in self.images.values_mut() {
            if let Some(indexed) = &image.indexed {
                image.frames = vec![Frame::new(indexed.paint(colors))];
                self.revision += 1;
            }
        }
    }

    /// Memory for so many bytes of pixels. What is in it is of no use.
    pub fn room(&mut self, bytes: usize) -> Vec<u8> {
        let spare = self.spare.take_if(|s| s.len() == bytes);
        // A renderer may still be showing it.
        spare.and_then(|s| Arc::try_unwrap(s).ok()).unwrap_or_default()
    }

    fn keep_spare(&mut self, newer: Option<Arc<Vec<u8>>>) {
        let useful = |s: &Arc<Vec<u8>>| self.held + s.len() <= self.most && self.sizes.contains_key(&s.len());
        let (newer, older) = (newer.filter(useful), self.spare.take());
        let kept = newer.or_else(|| older.clone().filter(useful));
        self.gone.extend(older);
        self.spare = kept;
    }

    /// Whatever is no longer needed.
    pub fn let_go(&mut self) -> Vec<Arc<Vec<u8>>> {
        std::mem::take(&mut self.gone)
    }

    /// Forgets all there is.
    pub(crate) fn clear(&mut self) {
        self.placements.clear();
        self.nameless.clear();
        self.sizes.clear();
        self.gone.extend(self.spare.take());
        self.gone.extend(std::mem::take(&mut self.images).into_values().flat_map(Image::into_memory));
        (self.held, self.new, self.free) = (0, 0, u32::MAX);
        (self.fixed, self.loose, self.moving) = (false, false, false);
        self.revision += 1;
    }

    fn remove(&mut self, id: u32) {
        if let Some(image) = self.images.remove(&id) {
            self.forget(id, &image);
            self.nameless.retain(|n| *n != id);
            self.keep_placements(|p| p.image != id);
            self.drop_orphans();
            self.revision += 1;
            self.keep_spare(Some(image.frame().pixels.clone()));
            self.gone.extend(image.into_memory());
        }
    }

    /// Drops the oldest pictures until so many bytes more fit, first those that are
    /// needed for a short time only, then those that are shown nowhere.
    fn make_room(&mut self, more: usize, keep: Option<u32>) -> Result<(), Fault> {
        self.gone.extend(self.spare.take_if(|s| self.held + more + s.len() > self.most));
        // Nothing goes for what does not fit even so.
        if keep.map_or(0, |id| self.held_by(id)) + more > self.most {
            return Err(Fault::Full);
        }
        let (over, spared) = ((self.held + more).saturating_sub(self.most), self.most / SPARED);
        if over > 0 {
            drop_oldest(&mut [self], over, spared, keep);
        }
        Ok(())
    }

    /// Takes away all placements but these, which is done nowhere else, and says whether any went.
    fn keep_placements(&mut self, keep: impl FnMut(&Placement) -> bool) -> bool {
        let count = self.placements.len();
        self.placements.retain(keep);
        let went = count != self.placements.len();
        if went {
            self.new = ALL;
        }
        went
    }

    /// Counts a picture no longer.
    fn forget(&mut self, id: u32, image: &Image) {
        self.new = ALL;
        self.free = self.free.max(id);
        self.held -= image.held();
        let size = image.frame().pixels.len();
        if let Some(count) = self.sizes.get_mut(&size) {
            *count -= 1;
            if *count == 0 {
                self.sizes.remove(&size);
            }
        }
    }

    /// Lets go of several, which are in order.
    fn remove_all(&mut self, ids: &[u32]) {
        let goes = |id: &u32| ids.binary_search(id).is_ok();
        let mut last = None;
        for id in ids {
            let Some(image) = self.images.remove(id) else { continue };
            self.forget(*id, &image);
            last = Some(image.frame().pixels.clone());
            self.gone.extend(image.into_memory());
        }
        if last.is_some() {
            self.nameless.retain(|id| !goes(id));
            self.keep_placements(|p| !goes(&p.image));
            self.drop_orphans();
            self.revision += 1;
            self.keep_spare(last);
        }
    }

    /// Lets go of what is only kept to be used again.
    pub(crate) fn drop_spare(&mut self) {
        self.gone.extend(self.spare.take());
    }

    /// The columns and rows that a picture would take.
    pub fn span(&self, placement: &Placement, cell: (u16, u16)) -> Result<(usize, usize), Fault> {
        let image = self.images.get(&placement.image).ok_or(Fault::Missing)?;
        if placement.source.within(image.width, image.height) { Ok(placement.clone().measured(cell).span) } else { Err(Fault::Invalid) }
    }

    /// Shows a picture, in place of the placement of the same name. Rows above `seen` do
    /// not show it.
    pub(crate) fn place(&mut self, mut placement: Placement, cell: (u16, u16), seen: i64) -> Result<(), Fault> {
        self.span(&placement, cell)?;
        placement.measure(cell);
        placement.shown.start = placement.shown.start.max(seen);
        self.loose |= placement.loose.is_some();
        let same = |p: &Placement| placement.id != 0 && (p.image, p.id) == (placement.image, placement.id);
        if let Some(old) = self.placements.iter().position(same) {
            // What is tied to the old one is tied to the new one.
            placement.key = self.placements[old].key;
            self.placements[old] = placement;
            self.revision += 1;
            return Ok(());
        }
        if self.placements.len() >= MOST_PLACEMENTS {
            return Err(Fault::Full);
        }
        self.key += 1;
        placement.key = self.key;
        self.placements.push(placement);
        self.revision += 1;
        Ok(())
    }

    /// Shows a picture that belongs to its cells. What it hides is let go of, or a film
    /// would keep every picture it ever sent. `opaque` is whether nothing shows through it.
    /// If it can become one with the picture below it, that is returned, to be done for
    /// the same reason.
    pub fn lay(&mut self, placement: Placement, opaque: bool) -> Result<Option<Layers>, Fault> {
        let id = placement.image;
        self.images.get(&id).ok_or(Fault::Missing)?;
        if opaque {
            self.keep_placements(|p| !placement.hides(p));
        }
        if self.placements.len() >= MOST_PLACEMENTS {
            self.sweep();
            return Err(Fault::Full);
        }
        self.placements.push(placement);
        self.fixed = true;
        self.revision += 1;
        self.sweep();
        Ok(self.below(id).filter(|_| !opaque))
    }

    /// The picture right below one that belongs to its cells, if both take the same place.
    fn below(&self, id: u32) -> Option<Layers> {
        let at = self.placements.iter().position(|p| p.image == id && p.is_fixed())?;
        let above = &self.placements[at];
        let under = self.placements[..at].iter().rfind(|p| p.is_fixed() && p.meets(&above.shown, &above.across))?;
        let (top, bottom) = (self.images.get(&id)?, self.images.get(&under.image)?);
        let same = under.covers_same(above) && top.width == bottom.width;
        let small = top.frame().pixels.len() <= MOST_MERGED;
        let still = top.film.is_none() && bottom.film.is_none();
        (same && small && still).then(|| Layers { above: id, below: under.image, top: top.frame().pixels.clone(), bottom: bottom.frame().pixels.clone() })
    }

    /// Takes two layers as one, if they still are where they were.
    pub fn merged(&mut self, layers: Layers, pixels: Vec<u8>) {
        if self.below(layers.above).is_some_and(|l| l.below == layers.below)
            && let Some(image) = self.images.get_mut(&layers.above)
        {
            image.frames = vec![Frame::new(pixels)];
            self.gone.extend([layers.top, layers.bottom]);
            self.keep_placements(|p| p.image != layers.below);
            self.revision += 1;
            self.sweep();
        }
    }

    /// Something else is in these cells now, in place of the pictures that belong to them.
    pub(crate) fn cut(&mut self, lines: Range<u64>, columns: Range<usize>) {
        if self.fixed {
            self.cut_fixed(signed(lines), columns);
        }
    }

    #[cold]
    fn cut_fixed(&mut self, lines: Range<i64>, columns: Range<usize>) {
        self.fixed = self.placements.iter().any(|p| p.is_fixed());
        if self.placements.iter().any(|p| p.is_fixed() && p.meets(&lines, &columns)) {
            self.split(&lines, &columns);
            self.keep_placements(|p| !p.is_fixed() || !p.meets(&lines, &columns));
            self.revision += 1;
            self.sweep();
        }
    }

    /// Has no picture that belongs to its cells reach out of these rows and columns.
    /// Parts for which there is no room go.
    fn split(&mut self, lines: &Range<i64>, columns: &Range<usize>) {
        let mut around = Vec::new();
        for p in self.placements.iter_mut().filter(|p| p.is_fixed() && p.meets(lines, columns)) {
            p.split(lines, columns, &mut around);
        }
        around.truncate(MOST_PLACEMENTS.saturating_sub(self.placements.len()));
        self.placements.append(&mut around);
    }

    /// Takes placements away. With `free`, pictures that are then shown nowhere
    /// go as well.
    pub(crate) fn delete(&mut self, which: Which, screen: Range<u64>, free: bool) {
        let screen = signed(screen);
        let mut touched = Vec::new();
        let places = self.places(&[]);
        self.keep_placements(|p| {
            let gone = match (which, places.of(p)) {
                (Which::Image { id, placement }, _) => p.image == id && (placement == 0 || p.id == placement),
                (Which::Ids { first, last }, _) => first <= p.image && p.image <= last,
                // One in cells goes with the text.
                (_, None) => false,
                (Which::OnScreen, Some(p)) => p.seen_in(&screen),
                (Which::Cell { line, column, z }, Some(p)) => p.shown.contains(&(line as i64)) && p.covers_column(column) && z.is_none_or(|z| z == p.z),
                (Which::Column(column), Some(p)) => p.seen_in(&screen) && p.covers_column(column),
                (Which::Line(line), Some(p)) => p.shown.contains(&(line as i64)),
                (Which::Layer(z), Some(p)) => p.z == z,
            };
            if gone {
                touched.push(p.image);
            }
            !gone
        });
        self.revision += !touched.is_empty() as u64;
        if !free {
            return self.sweep();
        }
        // Those that are named go even if they were shown nowhere.
        match which {
            Which::Image { id, placement: 0 } => touched.push(id),
            Which::Ids { first, last } if first <= last => touched.extend(self.images.range(first..=last).map(|(id, _)| *id)),
            _ => {}
        }
        self.drop_orphans();
        touched.sort_unstable();
        touched.dedup();
        for id in touched {
            if !self.placements.iter().any(|p| p.image == id) {
                self.remove(id);
            }
        }
    }

    /// Lets go of pictures that are shown nowhere and cannot be spoken of.
    pub(crate) fn sweep(&mut self) {
        self.drop_orphans();
        let known = if self.new == ALL { 0 } else { self.nameless.len() - self.new as usize };
        let mut gone = match self.nameless[known..] {
            [] => return,
            // The last that came, which is mostly the last that was placed.
            [one] => Vec::from_iter(Some(one).filter(|one| !self.placements.iter().rev().any(|p| p.image == *one))),
            ref some => {
                let shown: BTreeSet<u32> = self.placements.iter().map(|p| p.image).collect();
                some.iter().copied().filter(|id| !shown.contains(id)).collect()
            }
        };
        gone.sort_unstable();
        // The next of a film can take the place of the last.
        self.remove_all(&gone);
        self.new = 0;
    }

    /// Rows from here on got higher numbers, because some above them went into the
    /// scrollback while they stayed where they are.
    pub(crate) fn renumber(&mut self, from: u64, by: u64) {
        if self.fixed {
            self.split(&(from as i64..i64::MAX), &(0..usize::MAX));
        }
        let from = from as i64;
        for p in self.placements.iter_mut().filter(|p| if p.is_fixed() { p.shown.start >= from } else { p.top >= from }) {
            p.follow(by as i64);
            self.revision += 1;
        }
    }

    /// Moves what lies wholly within a region, down or up, and cuts off what then
    /// reaches out of it.
    pub(crate) fn scroll(&mut self, lines: Range<u64>, columns: Range<usize>, by: i64) {
        let lines = signed(lines);
        if self.fixed {
            self.split(&lines, &columns);
        }
        for p in self.placements.iter_mut().filter(|p| p.loose.is_none()) {
            if p.shown.start >= lines.start && p.shown.end <= lines.end && columns.contains(&p.across.start) {
                p.follow(by);
                p.shown = p.shown.start.max(lines.start)..p.shown.end.min(lines.end);
                self.revision += 1;
            }
        }
        if self.keep_placements(|p| !p.shown.is_empty()) {
            self.sweep();
        }
    }

    /// Forgets what was in rows that are no longer kept.
    pub(crate) fn forget_before(&mut self, first: u64) {
        if self.keep_placements(|p| p.loose.is_some() || p.shown.end > first as i64) {
            self.revision += 1;
            self.sweep();
        }
    }

    /// The rows that placements start in, for whoever moves the rows.
    pub fn tops(&self) -> Vec<i64> {
        self.placements.iter().map(|p| p.top).collect()
    }

    /// Rows and cells changed their size: takes the same rows as `tops`, where
    /// they are now, and the numbers of all rows there are.
    pub(crate) fn resettle(&mut self, cell: (u16, u16), tops: &[i64], rows: Range<u64>) {
        for (p, top) in self.placements.iter_mut().zip(tops) {
            p.follow(*top - p.top);
            if !p.is_fixed() {
                p.measure(cell);
            }
        }
        let rows = signed(rows);
        self.keep_placements(|p| p.loose.is_some() || p.seen_in(&rows));
        self.revision += 1;
        self.sweep();
    }

    /// Puts pixels into a frame, or into a new one if there is none of that number. A new
    /// one starts as `base` or, if that is zero, all of one colour. What reaches out of the
    /// picture is cut off, as programs that work in cells send whole ones at its edge. Returns
    /// the number of the frame.
    pub(crate) fn draw_frame(&mut self, id: u32, new: Drawing, (at, pixels): (Area, &[u8]), blend: Blend) -> Result<usize, Fault> {
        let Drawing { frame, base, ground, gap } = new;
        let image = self.images.get(&id).ok_or(Fault::Missing)?;
        let (width, height, count) = (image.width, image.height, image.frames.len());
        if image.is_made() || at.width > width || at.height > height || pixels.len() != at.width as usize * at.height as usize * 4 {
            return Err(Fault::Invalid);
        }
        let new = frame == 0 || frame > count;
        if new {
            if base > count {
                return Err(Fault::Missing);
            }
            if count >= MOST_FRAMES {
                return Err(Fault::Full);
            }
            self.make_room(width as usize * height as usize * 4, Some(id))?;
        }
        let image = self.images.get_mut(&id).ok_or(Fault::Missing)?;
        if new {
            let start = match base.checked_sub(1) {
                Some(base) => image.frames[base].pixels.to_vec(),
                None => ground.repeat(width as usize * height as usize),
            };
            self.held += start.len();
            image.frames.push(Frame { gap: USUAL, ..Frame::new(start) });
            self.moving |= image.motion.pace != Pace::Still;
        }
        let target = &mut image.frames[if new { count } else { frame - 1 }];
        if gap != 0 {
            target.gap = gap.max(0) as u32;
        }
        let (wide, high) = (at.width.min(width.saturating_sub(at.x)), at.height.min(height.saturating_sub(at.y)));
        if wide > 0 && high > 0 {
            target.serial = serial();
            let (to, from) = (Area { width: wide, height: high, ..at }, Area { x: 0, y: 0, width: wide, height: high });
            compose(Arc::make_mut(&mut target.pixels).as_mut_slice(), width, to, (pixels, at.width, from), blend);
        }
        self.revision += 1;
        Ok(if new { count + 1 } else { frame })
    }

    /// Copies a part of one frame onto another, both of one size.
    pub(crate) fn copy_frame(&mut self, id: u32, (from, source): (usize, Area), (to, target): (usize, Area), blend: Blend) -> Result<(), Fault> {
        let image = self.images.get_mut(&id).ok_or(Fault::Missing)?;
        let frames = 1..=image.frames.len();
        if !frames.contains(&from) || !frames.contains(&to) {
            return Err(Fault::Missing);
        }
        let inside = source.within(image.width, image.height) && target.within(image.width, image.height);
        if image.is_made() || !inside || (source.width, source.height) != (target.width, target.height) || from == to && source.overlaps(&target) {
            return Err(Fault::Invalid);
        }
        let pixels = image.frames[from - 1].pixels.clone();
        let frame = &mut image.frames[to - 1];
        frame.serial = serial();
        compose(Arc::make_mut(&mut frame.pixels).as_mut_slice(), image.width, target, (&pixels, image.width, source), blend);
        self.revision += 1;
        Ok(())
    }
}

/// Drops the oldest pictures of these screens until so many bytes are free, first those that
/// are needed for a short time only, then those that are shown nowhere. Of the latter some
/// more may go, of so many bytes together. One of the first screen may have to stay.
pub(crate) fn drop_oldest(screens: &mut [&mut Graphics], over: usize, spared: usize, keep: Option<u32>) {
    let mut all = Vec::new();
    for (at, screen) in screens.iter().enumerate() {
        let shown: BTreeSet<u32> = screen.placements.iter().map(|p| p.image).collect();
        let others = screen.images.iter().filter(|(id, _)| at > 0 || Some(**id) != keep);
        all.extend(others.map(|(id, i)| ((!i.brief, shown.contains(id), i.age), at, *id, i.held())));
    }
    all.sort_unstable();
    let mut free = 0;
    let mut goes = |((_, shown, _), .., held): &((bool, bool, u64), usize, u32, usize)| {
        let more = free < over || !shown && free + held <= over + spared;
        free += held;
        more
    };
    let count = all.iter().map_while(|p| goes(p).then_some(())).count();
    all.truncate(count);
    for (at, screen) in screens.iter_mut().enumerate() {
        let mut ids: Vec<u32> = all.iter().filter(|p| p.1 == at).map(|p| p.2).collect();
        ids.sort_unstable();
        screen.remove_all(&ids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: (u16, u16) = (10, 20);
    const DOT: Area = Area { x: 0, y: 0, width: 1, height: 1 };

    fn image(width: u32, height: u32) -> Image {
        Image::new(0, true, width, height, Frame::new(vec![7; bytes(width, height, MOST_HELD).unwrap()]))
    }

    fn place(graphics: &mut Graphics, id: u32, line: u64) {
        let source = graphics.image(id).unwrap().whole();
        graphics.place(Placement::new(id, 0, (line as i64, 0), source), CELL, 0).unwrap();
    }

    #[test]
    fn a_size_that_overflows_or_is_empty_is_refused() {
        assert_eq!(bytes(u32::MAX, u32::MAX, usize::MAX), Err(Fault::TooLarge));
        assert_eq!(bytes(MOST_SIDE, MOST_SIDE, MOST_HELD), Err(Fault::TooLarge));
        assert_eq!(bytes(0, 5, MOST_HELD), Err(Fault::Invalid));
        assert_eq!(bytes(3, 5, MOST_HELD), Ok(60));
        assert!(!Area { x: u32::MAX, width: 2, ..DOT }.within(10, 10));
    }

    #[test]
    fn a_flood_of_pictures_stays_within_the_quota_and_keeps_what_is_shown() {
        let mut graphics = Graphics::default();
        for id in 1..=100 {
            graphics.add(id, image(1000, 1000)).unwrap();
            if id == 1 {
                place(&mut graphics, 1, 0);
            }
            assert!(graphics.held <= MOST_HELD);
        }
        assert!(graphics.image(1).is_some() && graphics.image(2).is_none() && graphics.image(100).is_some());
        assert_eq!(graphics.held, graphics.images.values().map(Image::held).sum());
        assert_eq!(graphics.sizes.into_iter().collect::<Vec<_>>(), [(4_000_000, graphics.images.len())]);
    }

    /// Pictures that come, are laid, cut, moved and deleted in any order: each gets the highest id
    /// that is free, and none stays that is shown nowhere and has no name.
    #[test]
    fn what_is_remembered_of_ids_and_places_is_what_looking_at_all_would_say() {
        let mut seed = 0x9e37_79b9_u32;
        let mut below = |most: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % most
        };
        for _ in 0..200 {
            // Room for some of them only.
            let mut graphics = Graphics::new(12 * OVERHEAD + 12 * 800);
            for _ in 0..150 {
                let (line, column) = (below(10) as u64, below(6) as usize);
                match below(10) {
                    0..=4 => {
                        let free = (1..=u32::MAX).rev().find(|id| graphics.image(*id).is_none()).unwrap();
                        let id = graphics.spare_id();
                        assert_eq!(id, free);
                        let one = Image { named: below(4) == 0, ..image(20, 10) };
                        let placement = Placement::fixed(id, (line as i64, column), one.whole(), Fixed { size: (20, 10), cell: CELL }, line as i64..line as i64 + 1);
                        graphics.add(id, one).unwrap();
                        graphics.lay(placement, below(2) == 0).unwrap();
                    }
                    5 => graphics.cut(line..line + 2, column..column + 1),
                    6 => graphics.scroll(line..line + 4, 0..80, below(5) as i64 - 2),
                    7 => graphics.delete(Which::Ids { first: u32::MAX - below(8), last: u32::MAX }, 0..10, below(2) == 0),
                    8 => graphics.forget_before(below(3) as u64),
                    _ if below(8) == 0 => graphics.clear(),
                    _ => graphics.keep_at_most(12 * OVERHEAD + 12 * 800),
                }
                graphics.sweep();
                for (id, image) in &graphics.images {
                    assert!(image.named || graphics.placements.iter().any(|p| p.image == *id), "{id} is shown nowhere");
                }
            }
        }
    }

    #[test]
    fn a_film_uses_the_memory_of_its_last_picture_and_nothing_else_is_kept() {
        let mut graphics = Graphics::default();
        let kept = |g: &Graphics| g.spare.as_ref().map(|s| s.as_ptr());
        for id in 1..=3 {
            graphics.add(id, image(20, 10)).unwrap();
        }
        let first = graphics.image(1).unwrap().frame().pixels.as_ptr();
        graphics.remove(1);
        assert_eq!(kept(&graphics), Some(first));
        drop(graphics.let_go());
        assert!(graphics.room(799).is_empty());
        let room = graphics.room(800);
        assert_eq!(room.as_ptr(), first);
        assert_eq!(kept(&graphics), None);
        // One that somebody still looks at stays as it is.
        let shown = graphics.image(2).unwrap().frame().clone();
        graphics.add(2, image(20, 10)).unwrap();
        assert_eq!(kept(&graphics), Some(shown.pixels.as_ptr()));
        drop(graphics.let_go());
        assert!(graphics.room(800).is_empty());
        // With the last picture of its size its use ends.
        graphics.remove(2);
        assert!(kept(&graphics).is_some());
        graphics.add(3, image(7, 7)).unwrap();
        assert_eq!(kept(&graphics), None);
        // It never goes beyond what pictures may take.
        let mut graphics = Graphics::default();
        for id in 1..=20 {
            graphics.add(id % 3 + 1, image(4000, 4000)).unwrap();
            assert!(graphics.held + graphics.spare.as_ref().map_or(0, |s| s.len()) <= MOST_HELD);
        }
    }

    #[test]
    fn placements_and_frames_are_bounded() {
        let mut graphics = Graphics::default();
        graphics.add(1, image(1, 1)).unwrap();
        (0..MOST_PLACEMENTS).for_each(|_| place(&mut graphics, 1, 0));
        assert_eq!(graphics.place(Placement::new(1, 0, (0, 0), DOT), CELL, 0), Err(Fault::Full));
        let mut more = || graphics.draw_frame(1, Drawing::default(), (DOT, &[1, 2, 3, 255]), Blend::Over);
        (1..MOST_FRAMES).for_each(|n| assert_eq!(more(), Ok(n + 1)));
        assert_eq!(more(), Err(Fault::Full));
    }

    #[test]
    fn frames_count_towards_the_quota() {
        let mut graphics = Graphics::default();
        graphics.add(1, image(4000, 4000)).unwrap();
        let mut more = || graphics.draw_frame(1, Drawing { base: 1, ..Drawing::default() }, (DOT, &[1, 2, 3, 255]), Blend::Replace);
        assert_eq!((more(), more()), (Ok(2), Err(Fault::Full)));
        assert!(!graphics.delete_frame(1, 2));
        assert_eq!(graphics.held, 4000 * 4000 * 4 + OVERHEAD);
    }

    #[test]
    fn a_region_moves_and_cuts_what_is_inside_and_leaves_the_rest() {
        let mut graphics = Graphics::default();
        graphics.add(1, image(10, 60)).unwrap();
        place(&mut graphics, 1, 2);
        place(&mut graphics, 1, 8);
        graphics.scroll(1..6, 0..80, -2);
        let rows: Vec<_> = graphics.visible(0..20).iter().map(|(p, _)| (p.top(), p.shown())).collect();
        assert_eq!(rows, [(0, 1..3), (8, 8..11)]);
        graphics.scroll(1..6, 0..80, -2);
        assert_eq!(graphics.visible(0..20).len(), 1);
    }

    #[test]
    fn a_part_is_copied_between_frames_and_never_from_outside() {
        let mut graphics = Graphics::default();
        graphics.add(1, Image::new(0, true, 2, 1, Frame::new(vec![1, 1, 1, 255, 2, 2, 2, 255]))).unwrap();
        graphics.draw_frame(1, Drawing { ground: [9, 9, 9, 255], ..Drawing::default() }, (DOT, &[5, 5, 5, 255]), Blend::Replace).unwrap();
        graphics.copy_frame(1, (1, Area { x: 1, ..DOT }), (2, DOT), Blend::Replace).unwrap();
        graphics.direct(1, Direction { current: 2, ..Direction::default() }).unwrap();
        assert_eq!(**graphics.image(1).unwrap().frame().pixels, [2, 2, 2, 255, 9, 9, 9, 255]);
        assert_eq!(graphics.copy_frame(1, (1, Area { x: 2, ..DOT }), (2, DOT), Blend::Replace), Err(Fault::Invalid));
        assert_eq!(graphics.copy_frame(1, (1, DOT), (1, DOT), Blend::Replace), Err(Fault::Invalid));
    }
}
