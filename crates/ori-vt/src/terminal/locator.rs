//! DEC's locator: a program is told of the pointer when it asks, when a button goes down or
//! up, or when the pointer leaves a rectangle that it gave.

use super::{Machine, Terminal};
use crate::input::event::{Button, Mouse, Spot};
use crate::parser::Params;
use std::fmt::Write;

#[derive(Debug, Default)]
pub(super) struct Locator {
    on: bool,
    /// It goes off with its first report.
    once: bool,
    pixels: bool,
    downs: bool,
    ups: bool,
    /// Top, left, bottom and right, which belong to it. Gone once the pointer was outside.
    filter: Option<[usize; 4]>,
    /// Where the pointer is, if it is over the text. Known even while this is off, as a program
    /// may turn it on and ask at once.
    pointer: Option<Spot>,
    buttons: u8,
}

/// What a report says happened.
const ASKED: u8 = 1;
const OUTSIDE: u8 = 10;
const UNAVAILABLE: &str = "\x1b[0&w";

impl Locator {
    /// Row and column, from 1, in what the program counts by.
    fn place(&self, spot: Spot) -> (usize, usize) {
        if self.pixels { (spot.y + 1, spot.x + 1) } else { (spot.row + 1, spot.column + 1) }
    }

    fn report(&mut self, event: u8, spot: Spot) -> String {
        let (row, column) = self.place(spot);
        if self.once {
            self.stop();
        }
        format!("\x1b[{event};{};{row};{column};1&w", self.buttons)
    }

    /// The report that the pointer is outside of the rectangle, if it is.
    fn strayed(&mut self) -> Option<String> {
        let ([top, left, bottom, right], spot) = (self.filter?, self.pointer?);
        let (row, column) = self.place(spot);
        if (top..=bottom).contains(&row) && (left..=right).contains(&column) {
            return None;
        }
        self.filter = None;
        Some(self.report(OUTSIDE, spot))
    }

    /// Turns it off. Where the pointer is stays known.
    pub(super) fn stop(&mut self) {
        *self = Self { pointer: self.pointer, buttons: self.buttons, ..Self::default() };
    }

    /// What a program set, for one that goes on with it.
    pub(super) fn again(&self, out: &mut String) {
        if !self.on {
            return;
        }
        let _ = write!(out, "\x1b[{};{}'z", 1 + self.once as u8, self.pixels as u8);
        if self.downs {
            out.push_str("\x1b[1'{");
        }
        if self.ups {
            out.push_str("\x1b[3'{");
        }
        if let Some([top, left, bottom, right]) = self.filter {
            let _ = write!(out, "\x1b[{top};{left};{bottom};{right}'w");
        }
    }

    /// Everything but the rectangle, in [`Self::BITS`] bits.
    pub(super) fn bits(&self) -> u8 {
        [self.on, self.once, self.pixels, self.downs, self.ups].iter().fold(0, |bits, &on| bits << 1 | on as u8)
    }

    pub(super) const BITS: usize = 5;
}

impl Terminal {
    /// Tells the locator what the mouse did. Gives what the program is to receive for it, which
    /// is nothing if it is not `told`, as the person keeps the pointer from it.
    pub fn locate(&mut self, event: Mouse, spot: Spot, told: bool) -> Vec<u8> {
        let locator = &mut self.state.locator;
        locator.pointer = Some(spot);
        let (button, down) = match event {
            Mouse::Press(button) => (Some(button), true),
            Mouse::Release(button) => (Some(button), false),
            Mouse::Move(_) | Mouse::Leave => (None, false),
        };
        // Its bit in the sum, and the event of its going down. That of going up is one more.
        let known = button.and_then(|b| match b {
            Button::Left => Some((4, 2)),
            Button::Middle => Some((2, 4)),
            Button::Right => Some((1, 6)),
            Button::Back => Some((8, 8)),
            _ => None,
        });
        if let Some((bit, _)) = known {
            locator.buttons = locator.buttons & !bit | if down { bit } else { 0 };
        }
        let mut out = String::new();
        if locator.on && told {
            if let Some((_, event)) = known.filter(|_| if down { locator.downs } else { locator.ups }) {
                out += &locator.report(event + !down as u8, spot);
            }
            // Gone from the text is outside of any part of it.
            if event == Mouse::Leave && locator.filter.take().is_some() {
                out += &locator.report(OUTSIDE, spot);
            } else if let Some(strayed) = locator.strayed() {
                out += &strayed;
            }
        }
        if event == Mouse::Leave {
            locator.pointer = None;
        }
        out.into_bytes()
    }

    /// Whether the locator reports buttons, so that a click is the program's.
    pub fn locates_clicks(&self) -> bool {
        self.state.locator.downs || self.state.locator.ups
    }
}

impl Machine {
    pub(super) fn locator_sequence(&mut self, p: &Params, action: u8) {
        match action {
            // DECELR
            b'z' => {
                self.locator.stop();
                if let on @ 1..=2 = p.get(0, 0) {
                    self.stop_mouse();
                    (self.locator.on, self.locator.once, self.locator.pixels) = (true, on == 2, p.get(1, 0) == 1);
                }
            }
            // DECSLE
            b'{' if self.locator.on => {
                let locator = &mut self.locator;
                let first = p.is_empty().then_some(0);
                for event in first.into_iter().chain(p.groups().map(|g| g[0].unwrap_or(0))) {
                    match event {
                        0 => (locator.downs, locator.ups) = (false, false),
                        1 | 2 => locator.downs = event == 1,
                        3 | 4 => locator.ups = event == 3,
                        _ => {}
                    }
                }
            }
            // DECEFR. An edge that is left out is where the pointer is.
            b'w' if self.locator.on => {
                let (row, column) = self.locator.place(self.locator.pointer.unwrap_or_default());
                let edge = |at, here| match p.get(at, 0) {
                    0 => here,
                    given => given as usize,
                };
                self.locator.filter = Some([edge(0, row), edge(1, column), edge(2, row), edge(3, column)]);
                if let Some(strayed) = self.locator.strayed() {
                    self.reply(strayed);
                }
            }
            // DECRQLP
            b'|' if p.get(0, 0) <= 1 => {
                let answer = match self.locator.pointer.filter(|_| self.locator.on) {
                    Some(spot) => self.locator.report(ASKED, spot),
                    None => UNAVAILABLE.to_string(),
                };
                self.reply(answer);
            }
            _ => {}
        }
    }
}
