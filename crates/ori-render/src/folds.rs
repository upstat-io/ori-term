//! Lines that are put away. A fold shows one row in place of all its lines, so what
//! follows in the view need not follow in the terminal. Everything that goes from rows
//! to lines or back asks here; without folds the answers are plain sums.

use std::ops::Range;

/// The first line stands for all of them, with a text of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    pub lines: Range<u64>,
}

impl Fold {
    fn hidden(&self) -> u64 {
        self.lines.end - self.lines.start - 1
    }

    pub fn text(&self) -> String {
        let count = self.hidden() + 1;
        format!("▸ {count} {}", if count == 1 { "line" } else { "lines" })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Folds(Vec<Fold>);

impl Folds {
    pub const NONE: &'static Self = &Self(Vec::new());

    /// From the lines of each, in order. Those of no lines, or that begin within
    /// another, are left out.
    pub fn new(all: impl IntoIterator<Item = Range<u64>>) -> Self {
        let mut folds = Self::default();
        for lines in all {
            if !lines.is_empty() && folds.0.last().is_none_or(|l| l.lines.end <= lines.start) {
                folds.0.push(Fold { lines });
            }
        }
        folds
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Fold> {
        self.0.iter()
    }

    /// Keeps those for which this holds.
    pub fn retain(&mut self, keep: impl FnMut(&Fold) -> bool) {
        self.0.retain(keep);
    }

    /// The fold that a line belongs to.
    pub fn of(&self, line: u64) -> Option<&Fold> {
        let fold = self.0.get(self.0.partition_point(|f| f.lines.end <= line))?;
        fold.lines.contains(&line).then_some(fold)
    }

    /// The fold that is shown at a line.
    pub fn at(&self, line: u64) -> Option<&Fold> {
        self.of(line).filter(|f| f.lines.start == line)
    }

    /// The line on show for this one: itself, or that of its fold.
    pub fn shown(&self, line: u64) -> u64 {
        self.of(line).map_or(line, |f| f.lines.start)
    }

    /// The line that shows this many rows below another.
    pub fn down(&self, line: u64, rows: u64) -> u64 {
        let line = self.shown(line);
        let mut to = line.saturating_add(rows);
        for fold in &self.0[self.0.partition_point(|f| f.lines.start < line)..] {
            if fold.lines.start >= to {
                break;
            }
            to = to.saturating_add(fold.hidden());
        }
        to
    }

    /// The line that shows this many rows above another, or the very first.
    pub fn up(&self, line: u64, rows: u64) -> u64 {
        let mut to = self.shown(line).saturating_sub(rows);
        for fold in self.0[..self.0.partition_point(|f| f.lines.end <= line)].iter().rev() {
            if fold.lines.end <= to {
                break;
            }
            to = to.saturating_sub(fold.hidden());
        }
        to
    }

    /// How many rows a line shows below another, less than none if it is above.
    pub fn rows(&self, from: u64, to: u64) -> i64 {
        let (from, to) = (self.shown(from), self.shown(to));
        if from > to {
            return -self.rows(to, from);
        }
        let begins = |line| self.0.partition_point(|f| f.lines.start < line);
        let between = &self.0[begins(from)..begins(to)];
        (to - from - between.iter().map(Fold::hidden).sum::<u64>()) as i64
    }

    /// The lines of this many rows from one on, in runs without a gap. The row of a fold
    /// is in them as its first line.
    pub fn runs(&self, first: u64, rows: u64) -> Vec<Range<u64>> {
        let (mut runs, mut from, mut left) = (Vec::new(), self.shown(first), rows);
        let mut folds = self.0[self.0.partition_point(|f| f.lines.start < from)..].iter();
        while left > 0 {
            match folds.next().filter(|f| f.lines.start < from.saturating_add(left)) {
                Some(fold) => {
                    let to = fold.lines.start + 1;
                    runs.push(from..to);
                    left -= to - from;
                    from = fold.lines.end;
                }
                None => {
                    runs.push(from..from.saturating_add(left));
                    break;
                }
            }
        }
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_and_lines_agree_with_a_plain_list_of_what_shows() {
        let folds = Folds::new([3..6, 6..7, 9..15, 11..12, 15..15, 20..22]);
        assert_eq!(folds.iter().map(|f| f.lines.clone()).collect::<Vec<_>>(), [3..6, 6..7, 9..15, 20..22]);
        let shown: Vec<u64> = (0..60).filter(|l| folds.shown(*l) == *l).collect();
        assert_eq!(shown[..14], [0, 1, 2, 3, 6, 7, 8, 9, 15, 16, 17, 18, 19, 20]);
        for (a, &from) in shown.iter().enumerate().take(20) {
            for (b, &to) in shown.iter().enumerate().take(20) {
                assert_eq!(folds.rows(from, to), b as i64 - a as i64, "{from} to {to}");
                if b >= a {
                    assert_eq!((folds.down(from, (b - a) as u64), folds.up(to, (b - a) as u64)), (to, from), "{from} to {to}");
                }
                let runs: Vec<u64> = folds.runs(from, b as u64).into_iter().flatten().collect();
                assert_eq!(runs, shown[a..a + b], "{from}, {b} rows");
            }
        }
        // From within a fold it is as from the row that stands for it.
        assert_eq!((folds.down(12, 1), folds.up(12, 1), folds.rows(4, 13)), (15, 8, 4));
        assert_eq!((folds.up(5, 100), folds.down(1, u64::MAX)), (0, u64::MAX));
        assert_eq!((folds.at(9).unwrap().text().as_str(), folds.at(6).unwrap().text().as_str(), folds.at(10)), ("▸ 6 lines", "▸ 1 line", None));
    }

    #[test]
    fn without_folds_they_are_sums() {
        let none = Folds::NONE;
        assert_eq!((none.down(5, 3), none.up(5, 3), none.up(5, 9), none.rows(5, 2)), (8, 2, 0, -3));
        assert!(none.runs(5, 3).into_iter().eq(Some(5..8)));
    }
}
