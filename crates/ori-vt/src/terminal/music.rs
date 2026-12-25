//! The bell as programs may want it, and notes that they send.

use super::{Event, Machine};
use crate::music::{self, Note};
use crate::palette::Slot;
use crate::parser::Params;

/// The bell of the Linux console, for programs that change only a part of it: 750 Hz.
const USUAL: Note = Note { key: Some(66), sounds: 125.0, rests: 0.0, volume: LOUD };
const SOFT: u8 = 3;
const LOUD: u8 = 7;
/// No bell lasts longer, whatever a program asks.
const LONGEST: u16 = 2000;

impl Machine {
    pub(super) fn ring(&mut self) {
        self.events.push(Event::Bell(self.bell));
    }

    /// `CSI volume ; duration ; note … , ~`
    pub(super) fn play_notes(&mut self, p: &Params) {
        let given = p.groups().count();
        self.play(music::notes(p.get(0, 0), p.get(1, 0), (2..given).map(|at| p.get(at, 0))));
    }

    pub(super) fn play(&mut self, notes: Vec<Note>) {
        if !notes.is_empty() {
            self.events.push(Event::Music(notes));
        }
    }

    /// `CSI volume SP t`
    pub(super) fn set_bell_volume(&mut self, volume: u16) {
        let volume = match volume {
            1 => 0,
            2..=4 => SOFT,
            0 | 5..=8 => LOUD,
            _ => return,
        };
        self.set_bell(|bell| bell.volume = volume);
    }

    /// `CSI 10 ; hertz ]` and `CSI 11 ; milliseconds ]`. Without a number it is as it was.
    pub(super) fn set_bell_tone(&mut self, p: &Params) {
        let given = p.groups().nth(1).is_some();
        match p.get(0, 0) {
            10 => self.set_bell(|bell| bell.key = if given { music::nearest(p.get(1, 0)) } else { USUAL.key }),
            11 => self.set_bell(|bell| bell.sounds = if given { p.get(1, 0).min(LONGEST) as f32 } else { USUAL.sounds }),
            _ => {}
        }
    }

    fn set_bell(&mut self, change: impl FnOnce(&mut Note)) {
        let mut bell = self.bell.unwrap_or(USUAL);
        change(&mut bell);
        self.bell = Some(bell).filter(|b| *b != USUAL);
    }

    /// DECAC: what plain text is written in, by numbers of the palette.
    pub(super) fn assign_colours(&mut self, p: &Params) {
        if p.get(0, 0) != 1 {
            return;
        }
        for (at, slot) in [(1, Slot::Foreground), (2, Slot::Background)] {
            let colour = u8::try_from(p.get(at, u16::MAX)).ok().and_then(|index| self.palette.get(Slot::Indexed(index)));
            colour.into_iter().for_each(|c| self.palette.set(slot, c));
        }
        self.events.push(Event::PaletteChanged);
    }
}
