//! Placements without a row of their own: those that show wherever the text has cells that
//! stand for them, so that programs which know nothing of pictures can move them about, and
//! those tied to another.

use super::diacritics::number;
use super::placement::Loose;
use super::{Fault, Graphics, Image, Placement, signed};
use crate::cell::{Color, ColorKind, Row};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// The character that stands for a part of a picture. Nothing is drawn for it.
pub const PLACEHOLDER: char = '\u{10eeee}';

/// How many others a placement may hang on, each on the next.
const DEEPEST: usize = 8;

/// Cells beside each other that stand for parts beside each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub image: u32,
    /// Zero for any.
    pub placement: u32,
    pub line: u64,
    pub columns: Range<usize>,
    /// The row and the first column of the picture that they show.
    pub row: u32,
    pub column: u32,
}

/// A number written as a colour.
fn id(color: Color) -> u32 {
    match color.kind() {
        ColorKind::Default => 0,
        ColorKind::Indexed(i) => i as u32,
        ColorKind::Rgb(r, g, b) => u32::from_be_bytes([0, r, g, b]),
        // A pair is no number that a program could mean.
        ColorKind::Either { .. } => 0,
    }
}

/// Finds the cells of a row that stand for pictures.
pub fn runs(row: &Row, line: u64, out: &mut Vec<Run>) {
    // The one just before, with its colours and the highest byte of its picture's id.
    let mut last: Option<(Color, Color, u32)> = None;
    for (at, cell) in row.cells().iter().enumerate() {
        if cell.ch != PLACEHOLDER {
            last = None;
            continue;
        }
        let extra = row.extra(at);
        let under = extra.map_or(Color::DEFAULT, |e| e.underline_color);
        let mut marks = extra.and_then(|e| e.cluster.as_deref()).unwrap_or_default().chars().skip(1).filter_map(number);
        let (r, c, h) = (marks.next(), marks.next(), marks.next());
        let next = out.last().map(|run| (run.row, run.column + run.columns.len() as u32));
        let before = last.filter(|l| (l.0, l.1) == (cell.fg, under)).zip(next);
        // What is left out goes on from the cell before.
        let (r, c, h) = match (before, r, c, h) {
            (Some((l, (row, next))), None, ..) => (row, next, l.2),
            (Some((l, (row, next))), Some(r), None, _) if r == row => (r, next, l.2),
            (Some((l, next)), Some(r), Some(c), None) if (r, c) == next => (r, c, l.2),
            _ => (r.unwrap_or(0), c.unwrap_or(0), h.unwrap_or(0)),
        };
        // An id has no more than four bytes.
        let (image, placement) = (id(cell.fg) | (h & 0xff) << 24, id(under));
        let joins = last.is_some() && next == Some((r, c));
        match out.last_mut().filter(|run| joins && (run.image, run.placement) == (image, placement)) {
            Some(run) => run.columns.end = at + 1,
            None => out.push(Run { image, placement, line, columns: at..at + 1, row: r, column: c }),
        }
        last = Some((cell.fg, under, h));
    }
}

/// What a new placement is to be tied to: a picture, one of its placements or zero for its
/// first, and the rows and columns between them.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tie {
    pub image: u32,
    pub placement: u32,
    pub by: (i32, i32),
}

/// Where tied placements are, for as long as nothing moves.
pub(super) struct Places(BTreeMap<u64, Option<Placement>>);

impl Places {
    /// Where one is, if it is anywhere.
    pub fn of<'a>(&'a self, placement: &'a Placement) -> Option<Cow<'a, Placement>> {
        if placement.loose.is_none() { Some(Cow::Borrowed(placement)) } else { self.0.get(&placement.key)?.as_ref().map(Cow::Borrowed) }
    }
}

impl Graphics {
    /// Whether any may show in cells that stand for it, for which the text has to be read.
    pub(crate) fn has_virtual(&self) -> bool {
        self.loose && self.placements.iter().any(|p| p.loose == Some(Loose::Virtual))
    }

    /// What cells may stand for, by picture and name. Without a name it is the first.
    fn virtuals(&self) -> BTreeMap<(u32, u32), &Placement> {
        let mut all = BTreeMap::new();
        for p in self.placements.iter().filter(|p| p.loose == Some(Loose::Virtual)) {
            all.entry((p.image, 0)).or_insert(p);
            all.entry((p.image, p.id)).or_insert(p);
        }
        all
    }

    fn by_key(&self) -> BTreeMap<u64, &Placement> {
        self.placements.iter().map(|p| (p.key, p)).collect()
    }

    pub(super) fn places(&self, runs: &[Run]) -> Places {
        if !self.loose {
            return Places(BTreeMap::new());
        }
        let (keys, virtuals) = (self.by_key(), self.virtuals());
        // One in cells begins where the first of them are.
        let mut cells: BTreeMap<u64, (i64, i64)> = BTreeMap::new();
        for run in runs {
            if let Some(p) = virtuals.get(&(run.image, run.placement)) {
                let (line, column) = (run.line as i64, run.columns.start as i64);
                let first = cells.entry(p.key).or_insert((line, column));
                *first = (first.0.min(line), first.1.min(column));
            }
        }
        let find = |placement: &Placement| {
            let (mut down, mut right, mut on) = (0, 0, placement);
            for _ in 0..=DEEPEST {
                let (top, left) = match on.loose {
                    None => (on.top, on.left()),
                    Some(Loose::Virtual) => *cells.get(&on.key)?,
                    Some(Loose::Tied { parent, by }) => {
                        (down, right) = (down + by.0 as i64, right + by.1 as i64);
                        on = keys.get(&parent)?;
                        continue;
                    }
                };
                return Some(placement.at((top + down, left + right), i64::MIN..i64::MAX, 0..i64::MAX));
            }
            None
        };
        let tied = self.placements.iter().filter(|p| matches!(p.loose, Some(Loose::Tied { .. })));
        Places(tied.map(|p| (p.key, find(p))).collect())
    }

    /// All that is seen in some rows, the lowest layer first. `runs` are the cells there that
    /// stand for pictures.
    pub fn seen(&self, lines: Range<u64>, runs: &[Run]) -> Vec<(Placement, &Image)> {
        let mut seen: Vec<_> = self.visible(lines.clone()).into_iter().map(|(p, i)| (p.clone(), i)).collect();
        if !self.loose {
            return seen;
        }
        let (places, virtuals) = (self.places(runs), self.virtuals());
        let lines = signed(lines);
        let tied = self.placements.iter().filter(|p| p.loose.is_some()).filter_map(|p| places.of(p)).map(Cow::into_owned);
        let cells = runs.iter().filter_map(|run| {
            let p = virtuals.get(&(run.image, run.placement))?;
            let (line, start) = (run.line as i64, run.columns.start as i64);
            let place = p.at((line - run.row as i64, start - run.column as i64), line..line + 1, start..run.columns.end as i64);
            // The cursor and what is written around them stay over it.
            Some(Placement { z: -1, ..place })
        });
        let shown = tied.chain(cells).filter(|p| p.seen_in(&lines) && !p.across.is_empty());
        seen.extend(shown.filter_map(|p| Some((self.images.get(&p.image)?, p))).map(|(i, p)| (p, i)));
        seen.sort_by_key(|(p, i)| (p.z, p.is_fixed(), if p.is_fixed() { i.age } else { p.image as u64 }));
        seen
    }

    /// Ties a placement that is about to be shown to another.
    pub fn tie(&self, placement: Placement, tie: Tie) -> Result<Placement, Fault> {
        let mut possible = self.placements.iter().filter(|p| p.image == tie.image && !p.is_fixed());
        let parent = possible.find(|p| tie.placement == 0 || p.id == tie.placement).ok_or(Fault::NoParent)?;
        let same = |p: &&Placement| placement.id != 0 && (p.image, p.id) == (placement.image, placement.id);
        let old = self.placements.iter().find(same).map(|p| p.key);
        if old == Some(parent.key) {
            return Err(Fault::Invalid);
        }
        let keys = self.by_key();
        // How many steps lead up from one to its last, or to the one asked for.
        let steps = |from: &Placement, to: Option<u64>| {
            let (mut on, mut steps) = (from, 0);
            while let Some(Loose::Tied { parent, .. }) = on.loose
                && to != Some(on.key)
                && let Some(next) = keys.get(&parent)
            {
                (on, steps) = (next, steps + 1);
            }
            (steps, to == Some(on.key))
        };
        let (above, cycle) = steps(parent, old);
        if cycle {
            return Err(Fault::Cycle);
        }
        // What hangs on the one it takes the place of comes along.
        let below = if old.is_some() { self.placements.iter().map(|p| steps(p, old)).filter(|s| s.1).map(|s| s.0).max().unwrap_or(0) } else { 0 };
        if above + 1 + below > DEEPEST {
            return Err(Fault::TooDeep);
        }
        Ok(Placement { loose: Some(Loose::Tied { parent: parent.key, by: tie.by }), ..placement })
    }

    /// Takes those away whose parent is gone.
    pub(super) fn drop_orphans(&mut self) {
        while self.loose {
            let keys: BTreeSet<u64> = self.placements.iter().map(|p| p.key).collect();
            let count = self.placements.len();
            self.placements.retain(|p| !matches!(p.loose, Some(Loose::Tied { parent, .. }) if !keys.contains(&parent)));
            if count == self.placements.len() {
                self.loose = self.placements.iter().any(|p| p.loose.is_some());
                return;
            }
            self.revision += 1;
        }
    }
}
