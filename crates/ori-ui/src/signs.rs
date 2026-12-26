//! The signs on buttons. Each is worked out for the pixels there are: a drawing that is merely
//! enlarged leans to one side or falls apart at a scale such as 1.25, and stays coarse at 2.

use ori_render::quad::Rect;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    Plus,
    Minus,
    /// Four lines around nothing.
    Frame,
    /// It fills its square.
    Dot,
    /// A filled one that points down, half as high as it is wide.
    Arrow,
    Cross,
    /// Arrows with a stem.
    Up,
    Down,
    // The rest is drawn for a side of 11.
    Split,
    /// Three sliders, each set to another place.
    Adjust,
    /// Two windows, one behind the other.
    Restore,
    Keyboard,
}

/// The side in pixels, and what to fill in that square.
type Made = Rc<(i32, Vec<Rect>)>;

/// More than there are signs, sides and scales in use at a time.
const MOST: usize = 256;

thread_local! {
    static MADE: RefCell<HashMap<(Icon, u64, u64), Made>> = RefCell::default();
}

/// Whole pixels, for a sign of a side at a scale.
struct Grid {
    logical: f64,
    scale: f64,
    side: i32,
    thick: i32,
}

impl Grid {
    fn new(logical: f64, scale: f64) -> Self {
        let thick = (scale.round() as i32).max(1);
        let side = ((logical * scale).round() as i32).max(thick);
        // With as much on the one side of a line in the middle as on the other.
        Self { logical, scale, side: side - (side - thick) % 2, thick }
    }

    /// Where an edge falls. Each half is measured from its own end, so that both are alike.
    fn edge(&self, at: f64) -> i32 {
        let pixels = |length: f64| (length * self.scale).round() as i32;
        if at * 2.0 <= self.logical { pixels(at) } else { self.side - pixels(self.logical - at) }
    }

    fn line(&self, at: f64) -> i32 {
        let middle = at * 2.0 + 1.0;
        if middle == self.logical {
            (self.side - self.thick) / 2
        } else if middle < self.logical {
            self.edge(at)
        } else {
            self.edge(at + 1.0) - self.thick
        }
    }

    /// What is one wide is a line.
    fn part(&self, at: f64, length: f64) -> (i32, i32) {
        if length <= 1.0 { (self.line(at), self.thick) } else { (self.edge(at), self.edge(at + length) - self.edge(at)) }
    }

    /// A square with a line through its middle.
    fn knob(&self, at: f64, length: f64) -> (i32, i32) {
        let more = ((length * self.scale).round() as i32 - self.thick) / 2;
        (self.line(at + (length - 1.0) / 2.0) - more, self.thick + 2 * more)
    }

    fn boxed(&self, [x, y, width, height]: [f64; 4]) -> Rect {
        let knob = width == height && width > 1.0;
        let place = |at, length| if knob { self.knob(at, length) } else { self.part(at, length) };
        let ((x, width), (y, height)) = (place(x, width), place(y, height));
        Rect { x, y, width, height }
    }
}

impl Icon {
    pub(crate) fn pixels(self, side: f64, scale: f64) -> Made {
        MADE.with_borrow_mut(|made| {
            if made.len() >= MOST {
                made.clear();
            }
            made.entry((self, side.to_bits(), scale.to_bits())).or_insert_with(|| Rc::new(self.make(side, scale))).clone()
        })
    }

    fn make(self, side: f64, scale: f64) -> (i32, Vec<Rect>) {
        let grid = Grid::new(side, scale);
        let (all, thick) = (grid.side, grid.thick);
        let boxes = |boxes: &[[f64; 4]]| boxes.iter().map(|b| grid.boxed(*b)).collect();
        let (middle, last) = ((side - 1.0) / 2.0, side - 1.0);
        let stem = Rect { x: (all - thick) / 2, y: 0, width: thick, height: all };
        let head = 1..=(all * 7 / 9 - thick) / 2;
        let row = |n: i32, y: i32| Rect { x: stem.x - n, y, width: thick + 2 * n, height: 1 };
        let parts = match self {
            Self::Plus => boxes(&[[middle, 0.0, 1.0, side], [0.0, middle, side, 1.0]]),
            Self::Minus => boxes(&[[0.0, middle, side, 1.0]]),
            Self::Frame => boxes(&[[0.0, 0.0, side, 1.0], [0.0, last, side, 1.0], [0.0, 0.0, 1.0, side], [last, 0.0, 1.0, side]]),
            Self::Dot => vec![Rect { x: 0, y: 0, width: all, height: all }],
            Self::Arrow => {
                let high = (all + 1) / 2;
                (0..high).map(|n| Rect { x: n, y: (all - high) / 2 + n, width: all - 2 * n, height: 1 }).collect()
            }
            Self::Cross => (0..=all - thick).flat_map(|n| [n, all - thick - n].map(|x| Rect { x, y: n, width: thick, height: thick })).collect(),
            Self::Up => std::iter::once(stem).chain(head.map(|n| row(n, n))).collect(),
            Self::Down => std::iter::once(stem).chain(head.map(|n| row(n, all - 1 - n))).collect(),
            Self::Split => boxes(&[[0.0, 0.0, 11.0, 1.0], [0.0, 10.0, 11.0, 1.0], [0.0, 0.0, 1.0, 11.0], [10.0, 0.0, 1.0, 11.0], [5.0, 0.0, 1.0, 11.0]]),
            Self::Adjust => boxes(&[
                [0.0, 1.0, 11.0, 1.0],
                [2.0, 0.0, 3.0, 3.0],
                [0.0, 5.0, 11.0, 1.0],
                [7.0, 4.0, 3.0, 3.0],
                [0.0, 9.0, 11.0, 1.0],
                [3.0, 8.0, 3.0, 3.0],
            ]),
            Self::Restore => boxes(&[
                [0.0, 3.0, 8.0, 1.0],
                [0.0, 10.0, 8.0, 1.0],
                [0.0, 3.0, 1.0, 8.0],
                [7.0, 3.0, 1.0, 8.0],
                [3.0, 0.0, 8.0, 1.0],
                [10.0, 0.0, 1.0, 8.0],
                [3.0, 0.0, 1.0, 3.0],
                [8.0, 7.0, 3.0, 1.0],
            ]),
            // The keys are two apart, or they run into each other at 1.5.
            Self::Keyboard => boxes(&[
                [0.0, 0.0, 11.0, 1.0],
                [0.0, 10.0, 11.0, 1.0],
                [0.0, 0.0, 1.0, 11.0],
                [10.0, 0.0, 1.0, 11.0],
                [2.0, 2.0, 1.0, 1.0],
                [5.0, 2.0, 1.0, 1.0],
                [8.0, 2.0, 1.0, 1.0],
                [2.0, 5.0, 1.0, 1.0],
                [5.0, 5.0, 1.0, 1.0],
                [8.0, 5.0, 1.0, 1.0],
                [3.0, 8.0, 5.0, 1.0],
            ]),
        };
        (all, parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const SCALES: [f64; 7] = [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

    fn dots(sign: Icon, side: f64, scale: f64) -> (i32, HashSet<(i32, i32)>) {
        let (all, ref parts) = *sign.pixels(side, scale);
        let dots: HashSet<_> = parts.iter().flat_map(|r| (r.x..r.x + r.width).flat_map(|x| (r.y..r.y + r.height).map(move |y| (x, y)))).collect();
        assert!(dots.iter().all(|&(x, y)| (0..all).contains(&x) && (0..all).contains(&y)), "{sign:?} leaves its square at {scale}");
        (all, dots)
    }

    fn pieces(dots: &HashSet<(i32, i32)>) -> usize {
        let (mut left, mut count) = (dots.clone(), 0);
        while let Some(&first) = left.iter().next() {
            left.remove(&first);
            count += 1;
            let mut next = vec![first];
            while let Some((x, y)) = next.pop() {
                next.extend((-1..=1).flat_map(|i| (-1..=1).map(move |j| (x + i, y + j))).filter(|at| left.remove(at)));
            }
        }
        count
    }

    #[test]
    fn signs_are_whole_and_even_at_every_scale() {
        // Each with the sides it is used at, its pieces, and whether both halves are alike.
        let signs: [(Icon, &[f64], usize, bool); 12] = [
            (Icon::Plus, &[9.0, 11.0], 1, true),
            (Icon::Minus, &[9.0, 11.0], 1, true),
            (Icon::Frame, &[7.0, 11.0], 1, true),
            (Icon::Dot, &[4.0, 6.0], 1, true),
            (Icon::Arrow, &[9.0], 1, true),
            (Icon::Cross, &[7.0, 10.0, 11.0], 1, true),
            (Icon::Up, &[9.0], 1, true),
            (Icon::Down, &[9.0], 1, true),
            (Icon::Split, &[11.0], 1, true),
            (Icon::Adjust, &[11.0], 3, false),
            (Icon::Restore, &[11.0], 1, false),
            (Icon::Keyboard, &[11.0], 8, true),
        ];
        for (sign, sides, count, even) in signs {
            for (side, scale) in sides.iter().flat_map(|side| SCALES.map(|scale| (*side, scale))) {
                let (all, dots) = dots(sign, side, scale);
                assert_eq!(pieces(&dots), count, "{sign:?} at {scale}");
                assert!(!even || dots.iter().all(|&(x, y)| dots.contains(&(all - 1 - x, y))), "{sign:?} leans at {scale}");
                assert!((all as f64 - side * scale).abs() <= 1.5, "{sign:?} has another size at {scale}");
            }
        }
    }

    #[test]
    fn slanted_edges_go_by_single_pixels() {
        for (sign, scale) in [Icon::Arrow, Icon::Cross, Icon::Up, Icon::Down].into_iter().flat_map(|s| SCALES.map(|scale| (s, scale))) {
            let (all, ref parts) = *sign.pixels(9.0, scale);
            // Without the stem, which stands upright.
            let slanted: Vec<_> = parts.iter().filter(|r| r.height < all).collect();
            let rows: Vec<_> = (0..all).filter_map(|y| slanted.iter().filter(|r| (r.y..r.y + r.height).contains(&y)).map(|r| r.x).min()).collect();
            let steps: Vec<_> = rows.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
            let still = if sign == Icon::Cross { 2 * scale.round() as usize } else { 0 };
            assert!(steps.iter().all(|s| *s <= 1), "{sign:?} is coarse at {scale}: {steps:?}");
            assert!(steps.iter().filter(|s| **s == 0).count() <= still, "{sign:?} stands still at {scale}: {steps:?}");
        }
    }

    #[test]
    fn a_line_runs_through_the_middle_of_its_knob() {
        for scale in SCALES {
            let (_, ref parts) = *Icon::Adjust.pixels(11.0, scale);
            for pair in parts.chunks(2) {
                let (line, knob) = (pair[0], pair[1]);
                assert_eq!(line.y - knob.y, knob.y + knob.height - line.y - line.height, "at {scale}");
                assert_eq!((knob.width, knob.height), (parts[1].width, parts[1].width), "at {scale}");
            }
        }
    }
}
