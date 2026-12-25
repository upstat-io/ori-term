//! What a program says of things that are dragged over it: kitty's OSC 72.

use super::words::Pairs;
use super::{Event, Machine};
use std::fmt::Write;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drag {
    /// It takes what falls on it, and wants this number in all that it is told of it.
    Taken { id: u32 },
    /// It takes nothing any more.
    Refused,
    /// The computer it runs on.
    Runs(String),
    /// Whether it would take what hangs over it.
    Would(bool),
    /// It asks for a part of what fell.
    Wants(Want),
    /// It is done with what fell.
    Done,
}

/// Which part of what fell: a kind of data by its place among those there are, one of the
/// files in it, or something in a folder that it was given before. All count from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Want {
    pub item: u32,
    pub file: u32,
    /// The number the folder was given with, or 0. Without an item, it is no longer needed.
    pub folder: u32,
}

/// A longer one is no name of a computer.
pub(super) const MAX_MACHINE: usize = 256;

/// A program that takes what is dragged over it, for whoever takes the terminal over.
#[derive(Default)]
pub(super) struct Taker {
    id: u32,
    machine: String,
}

impl Drag {
    /// Whether it still holds for whoever hears of it late.
    pub(super) fn is_lasting(&self) -> bool {
        matches!(self, Self::Taken { .. } | Self::Runs(_))
    }
}

impl Machine {
    pub(super) fn drops_again(&self, out: &mut String) {
        if let Some(taker) = &self.takes_drops {
            let _ = write!(out, "\x1b]72;t=a:i={}\x1b\\", taker.id);
            if !taker.machine.is_empty() {
                let _ = write!(out, "\x1b]72;t=a:x=1;{}\x1b\\", taker.machine);
            }
        }
    }

    /// Another number, of 34 bits at most, whenever that is another.
    pub(super) fn drops_key(&self) -> u128 {
        self.takes_drops.as_ref().map_or(0, |t| (t.id as u128) << 2 | (!t.machine.is_empty() as u128) << 1 | 1)
    }

    pub(super) fn dragging(&mut self, rest: &str) {
        let (keys, text) = rest.split_once(';').unwrap_or((rest, ""));
        if self.drag_out(keys, text) {
            return;
        }
        let key = |name: &str| Pairs::new(keys, ':').first(name);
        let number = |name: &str| key(name).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        let said = match key("t") {
            Some("q") => {
                let id = key("i").and_then(|i| i.parse::<u32>().ok()).map_or(String::new(), |i| format!(":i={i}"));
                return self.reply(format!("\x1b]72;t=q{id}\x1b\\"));
            }
            Some("a") if number("x") == 1 => {
                let machine: String = text.chars().filter(|c| !c.is_control()).take(MAX_MACHINE).collect();
                if let Some(taker) = &mut self.takes_drops {
                    taker.machine.clone_from(&machine);
                }
                Drag::Runs(machine)
            }
            Some("a") => {
                let id = number("i");
                self.takes_drops.get_or_insert_default().id = id;
                Drag::Taken { id }
            }
            Some("A") => return self.refuse_drops(),
            Some("m") => Drag::Would(number("o") != 0),
            Some("r") => match (Want { item: number("x"), file: number("y"), folder: number("Y") }, key("x").or(key("y")).or(key("Y"))) {
                (_, None) => Drag::Done,
                (want, _) if want == Want::default() => Drag::Done,
                (want, _) => Drag::Wants(want),
            },
            // The rest of a text that was too long for one, of which none matters here.
            _ => return,
        };
        self.events.push(Event::Drag(said));
    }

    pub(super) fn refuse_drops(&mut self) {
        if self.takes_drops.take().is_some() {
            self.events.push(Event::Drag(Drag::Refused));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Terminal;
    use crate::grid::Size;

    fn said(bytes: &str) -> (Vec<Drag>, String) {
        let mut terminal = Terminal::new(Size { rows: 4, columns: 20 }, 0);
        terminal.advance(bytes.as_bytes());
        let drags = terminal.take_events().into_iter().filter_map(|e| if let Event::Drag(drag) = e { Some(drag) } else { None }).collect();
        (drags, String::from_utf8(terminal.take_replies()).unwrap())
    }

    #[test]
    fn a_program_says_what_it_takes_and_asks_for_it() {
        let (drags, replies) = said("\x1b]72;t=a:i=7;text/plain\x1b\\\x1b]72;t=a:x=1;1:ab\x1b\\\x1b]72;t=m:o=1;text/plain\x1b\\\x1b]72;t=m:o=0\x1b\\\x1b]72;t=r:x=2\x1b\\\x1b]72;t=r:x=2:y=3:new=9\x1b\\\x1b]72;t=r:Y=5:x=1\x1b\\\x1b]72;t=r:Y=5\x1b\\\x1b]72;t=r:o=1\x1b\\\x1b]72;t=r\x1b\\\x1b]72;t=A\x1b\\");
        let want = |item, file, folder| Drag::Wants(Want { item, file, folder });
        assert_eq!(drags, [Drag::Taken { id: 7 }, Drag::Runs("1:ab".into()), Drag::Would(true), Drag::Would(false), want(2, 0, 0), want(2, 3, 0), want(1, 0, 5), want(0, 0, 5), Drag::Done, Drag::Done, Drag::Refused]);
        assert_eq!(replies, "");
    }

    #[test]
    fn what_means_nothing_is_passed_over() {
        assert_eq!(said("\x1b]72;t=z;\x1b\\\x1b]72;\x1b\\\x1b]72\x1b\\\x1b]72;m=0;abc\x1b\\\x1b]72;t=A\x1b\\"), (vec![], String::new()));
        assert_eq!(said("\x1b]72;t=q\x1b\\\x1b]72;t=q:i=4\x1b\\").1, "\x1b]72;t=q\x1b\\\x1b]72;t=q:i=4\x1b\\");
    }

    #[test]
    fn whoever_takes_the_terminal_over_knows_what_takes_drops() {
        let size = Size { rows: 4, columns: 20 };
        let drags = |bytes: &str| {
            let mut t = Terminal::new(size, 0);
            t.advance(bytes.as_bytes());
            let states = [t.again(0), t.manner()].map(|state| {
                // The second one hands over in turn.
                let mut next = Terminal::new(size, 0);
                next.go_on(&state);
                let mut last = Terminal::new(size, 0);
                last.go_on(&next.again(0));
                let told = next.take_events();
                assert_eq!(told, last.take_events());
                told
            });
            assert_eq!(states[0], states[1]);
            states[0].clone()
        };
        let taken = "\x1b]133;C\x1b\\\x07\x1b]72;t=a:i=7;text/plain\x1b\\";
        let named = format!("{taken}\x1b]72;t=a:x=1;1:ab\x1b\\\x1b]72;t=m:o=1\x1b\\\x1b]72;t=r:x=2\x1b\\");
        assert_eq!(drags(taken), [Event::Drag(Drag::Taken { id: 7 })]);
        assert_eq!(drags(&named), [Event::Drag(Drag::Taken { id: 7 }), Event::Drag(Drag::Runs("1:ab".into()))]);
        // Who keeps the manner of a terminal for a window that dies hears of each change.
        let key = |bytes: &str| {
            let mut t = Terminal::new(size, 0);
            t.advance(bytes.as_bytes());
            t.manner_key()
        };
        assert!(key("") != key(taken) && key(taken) != key(&named) && key(taken) != key("\x1b]72;t=a:i=8\x1b\\"));
        for none in ["", "\x07", "\x1b]72;t=a:x=1;1:ab\x1b\\", &format!("{named}\x1b]72;t=A\x1b\\"), &format!("{named}\x1bc")] {
            assert_eq!(drags(none), [], "{none:?}");
        }
    }

    #[test]
    fn a_program_that_dies_takes_nothing_any_more() {
        for end in ["\x1b]133;D;1\x1b\\", "\x1bc"] {
            assert_eq!(said(&format!("\x1b]133;C\x1b\\\x1b]72;t=a\x1b\\{end}")).0, [Drag::Taken { id: 0 }, Drag::Refused]);
        }
    }
}
