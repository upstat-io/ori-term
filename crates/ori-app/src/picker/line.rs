//! The keys of a line that is typed into, wherever it stands.

use crate::keys::Chord;
use ori_ui::{Field, Move};
use ori_vt::input::{Key, Mods, Named};

const WORD: Mods = if cfg!(target_os = "macos") { Mods::ALT } else { Mods::CTRL };

/// A key for a line that is typed into. False if it means nothing there.
pub fn typed(field: &mut Field, chord: Chord) -> bool {
    let (key, mods) = (chord.key(), chord.mods());
    let extend = mods.has(Mods::SHIFT);
    let to = |plain, by_word| if mods.has(WORD) { by_word } else { plain };
    match key {
        Some(Key::Named(Named::Left)) => field.go(to(Move::Left, Move::WordLeft), extend),
        Some(Key::Named(Named::Right)) => field.go(to(Move::Right, Move::WordRight), extend),
        Some(Key::Named(Named::Home)) => field.go(Move::Start, extend),
        Some(Key::Named(Named::End)) => field.go(Move::End, extend),
        Some(Key::Char('a')) if mods == Mods::CTRL || mods == Mods::SUPER => field.select_all(),
        Some(Key::Named(Named::Backspace)) => field.delete(to(Move::Left, Move::WordLeft)),
        Some(Key::Named(Named::Delete)) => field.delete(to(Move::Right, Move::WordRight)),
        Some(Key::Char('u')) if mods == Mods::CTRL => field.delete(Move::Start),
        Some(Key::Char('w')) if mods == Mods::CTRL => field.delete(Move::WordLeft),
        _ => return false,
    }
    true
}
