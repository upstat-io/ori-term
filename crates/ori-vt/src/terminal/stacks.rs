//! Attributes that a program puts aside for a while, as xterm has it (XTPUSHSGR, XTPOPSGR).

use super::again::Out;
use crate::cell::Pen;
use crate::parser::Params;
use crate::sgr;
use std::fmt::Write;

/// As many as xterm keeps.
const MOST: usize = 10;
const ALL: u32 = u32::MAX;

#[derive(Default)]
pub(super) struct Styles {
    /// Each with the numbers of what is to be given back of it, as bits.
    kept: Vec<(u32, Pen)>,
    /// How many were to be kept beyond those. Each is taken back before one that is, so that
    /// programs that began within one another still get their own.
    beyond: u8,
}

impl Styles {
    pub fn push(&mut self, which: &Params, pen: &Pen) {
        if self.kept.len() == MOST {
            self.beyond = self.beyond.saturating_add(1);
            return;
        }
        // 10 and 11 were the numbers of the colours before 30 and 31.
        let number = |n: u16| 1u32.checked_shl(if matches!(n, 10 | 11) { n + 20 } else { n }.into()).unwrap_or(0);
        let which = if which.is_empty() { ALL } else { which.groups().filter_map(|g| g[0]).fold(0, |all, n| all | number(n)) };
        self.kept.push((which, Pen { link: None, ..pen.clone() }));
    }

    pub fn pop(&mut self, pen: &mut Pen) {
        if self.beyond > 0 {
            self.beyond -= 1;
            return;
        }
        let Some((which, was)) = self.kept.pop() else { return };
        let given = |n: u16| which == ALL || n < 32 && which >> n & 1 == 1;
        for &(number, _, flag) in sgr::FLAGS {
            if given(number) {
                pen.flags.set(flag, was.flags.has(flag));
            }
        }
        if given(4) || given(21) {
            pen.flags.set_underline(was.flags.underline());
        }
        if given(30) {
            pen.fg = was.fg;
        }
        if given(31) {
            pen.bg = was.bg;
        }
        if which == ALL {
            (pen.underline_color, pen.rare) = (was.underline_color, was.rare);
        }
    }

    /// The bytes that bring another terminal here. They change its attributes.
    pub fn again(&self, out: &mut dyn Write) {
        for (which, pen) in &self.kept {
            let numbers = (0..32).filter(|n| *which != ALL && which >> n & 1 == 1).map(|n| format!(";{n}")).collect::<String>();
            let none = if *which == ALL { "" } else { "0" };
            let _ = write!(out, "\x1b[{}m\x1b[{none}{numbers}#{{", sgr::describe(pen));
        }
        (0..self.beyond).for_each(|_| out.push_str("\x1b[#{"));
    }
}
