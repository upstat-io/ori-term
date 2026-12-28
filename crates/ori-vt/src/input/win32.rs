//! Keys as records of the Windows console, for programs there that read them as such: they
//! tell more than any sequence, a key that comes up and one that types nothing among it.

use super::event::{Key, KeyEvent, Kind, Mods, Named};
use std::io::Write;

const LEFT_ALT: u16 = 0x02;
const LEFT_CTRL: u16 = 0x08;
const SHIFT: u16 = 0x10;
/// A key that the first keyboards did not have, such as an arrow that is not on the keypad.
const ENHANCED: u16 = 0x100;
/// The number and the place of Pause while Ctrl is held.
const BREAK: (u16, u16) = (0x03, 0x46 | ENHANCED);

/// What a US keyboard has at each place, in the order of the scan codes from the one given,
/// with the numbers of the keys that are not their own characters.
const ROWS: [(u16, &str, &[u16]); 5] = [
    (0x02, "1234567890-=", &[0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x30, 0xbd, 0xbb]),
    (0x10, "qwertyuiop[]", &[0x51, 0x57, 0x45, 0x52, 0x54, 0x59, 0x55, 0x49, 0x4f, 0x50, 0xdb, 0xdd]),
    (0x1e, "asdfghjkl;'`", &[0x41, 0x53, 0x44, 0x46, 0x47, 0x48, 0x4a, 0x4b, 0x4c, 0xba, 0xde, 0xc0]),
    (0x2b, "\\zxcvbnm,./", &[0xdc, 0x5a, 0x58, 0x43, 0x56, 0x42, 0x4e, 0x4d, 0xbc, 0xbe, 0xbf]),
    (0x39, " ", &[0x20]),
];

/// The keypad: its characters, and the numbers and places of their keys.
const PAD: [(char, u16, u16); 15] = [
    ('0', 0x60, 0x52),
    ('1', 0x61, 0x4f),
    ('2', 0x62, 0x50),
    ('3', 0x63, 0x51),
    ('4', 0x64, 0x4b),
    ('5', 0x65, 0x4c),
    ('6', 0x66, 0x4d),
    ('7', 0x67, 0x47),
    ('8', 0x68, 0x48),
    ('9', 0x69, 0x49),
    ('.', 0x6e, 0x53),
    ('*', 0x6a, 0x37),
    ('-', 0x6d, 0x4a),
    ('+', 0x6b, 0x4e),
    ('/', 0x6f, 0x35 | ENHANCED),
];

/// The number and the place of a key that is not a character, the latter with [`ENHANCED`].
fn named(key: Named) -> Option<(u16, u16)> {
    let extra = if key == key.usual() { ENHANCED } else { 0 };
    let f = |n: u16| match n {
        1..=10 => 0x3b + n - 1,
        11 | 12 => 0x57 + n - 11,
        24 => 0x76,
        _ => 0x64 + n - 13,
    };
    Some(match key.usual() {
        Named::Escape => (0x1b, 0x01),
        Named::Enter if key == Named::KeypadEnter => (0x0d, 0x1c | ENHANCED),
        Named::Enter => (0x0d, 0x1c),
        Named::Tab => (0x09, 0x0f),
        Named::Backspace => (0x08, 0x0e),
        Named::PageUp => (0x21, 0x49 | extra),
        Named::PageDown => (0x22, 0x51 | extra),
        Named::End => (0x23, 0x4f | extra),
        Named::Home => (0x24, 0x47 | extra),
        Named::Left => (0x25, 0x4b | extra),
        Named::Up => (0x26, 0x48 | extra),
        Named::Right => (0x27, 0x4d | extra),
        Named::Down => (0x28, 0x50 | extra),
        Named::Insert => (0x2d, 0x52 | extra),
        Named::Delete => (0x2e, 0x53 | extra),
        Named::KeypadBegin => (0x0c, 0x4c),
        Named::LeftShift => (0x10, 0x2a),
        Named::RightShift => (0x10, 0x36),
        Named::LeftControl => (0x11, 0x1d),
        Named::RightControl => (0x11, 0x1d | ENHANCED),
        Named::LeftAlt => (0x12, 0x38),
        Named::RightAlt | Named::Level3Shift => (0x12, 0x38 | ENHANCED),
        Named::LeftSuper => (0x5b, 0x5b | ENHANCED),
        Named::RightSuper => (0x5c, 0x5c | ENHANCED),
        Named::Menu => (0x5d, 0x5d | ENHANCED),
        Named::CapsLock => (0x14, 0x3a),
        Named::NumLock => (0x90, 0x45 | ENHANCED),
        Named::ScrollLock => (0x91, 0x46),
        Named::Pause => (0x13, 0x45),
        Named::PrintScreen => (0x2c, 0x37 | ENHANCED),
        key => {
            let n = key.name().strip_prefix('f')?.parse().ok().filter(|n| (1..=24).contains(n))?;
            (0x70 + n - 1, f(n))
        }
    })
}

fn placed(c: char) -> Option<(u16, u16)> {
    ROWS.iter().find_map(|(from, keys, numbers)| keys.chars().position(|k| k == c).map(|at| (numbers[at], from + at as u16)))
}

/// A key as `CSI Vk ; Sc ; Uc ; Kd ; Cs ; Rc _`.
pub fn key(event: &KeyEvent, out: &mut Vec<u8>) {
    let (ctrl, alt, shift) = (event.mods.has(Mods::CTRL), event.mods.has(Mods::ALT), event.mods.has(Mods::SHIFT));
    let (found, typed) = match event.key {
        Key::Named(key) => {
            let typed = match key.usual() {
                Named::Escape => "\x1b",
                Named::Enter if ctrl => "\n",
                Named::Enter => "\r",
                Named::Tab => "\t",
                Named::Backspace if ctrl => "\x7f",
                Named::Backspace => "\x08",
                _ => "",
            };
            // Windows has a number of its own for this, and only that one is the break to a console.
            // Sent as Pause it would halt the output, and the next key would be lost on going on.
            let found = if key == Named::Pause && ctrl { Some(BREAK) } else { named(key) };
            (found, typed.to_string())
        }
        Key::Char(c) | Key::Keypad(c) => {
            let on_pad = || PAD.iter().find(|k| k.0 == c).map(|k| (k.1, k.2));
            let found = if matches!(event.key, Key::Keypad(_)) { on_pad() } else { placed(event.base.unwrap_or(c)) };
            // A letter's number is its own wherever the layout has it.
            let found = found.map(|(number, place)| (if c.is_ascii_lowercase() { c.to_ascii_uppercase() as u16 } else { number }, place));
            let typed = if shift { event.shifted.unwrap_or(c) } else { c };
            let typed = match typed {
                'a'..='z' | 'A'..='Z' | '[' | '\\' | ']' | '^' | '_' if ctrl && !alt => ((typed as u8 & 0x1f) as char).to_string(),
                _ if ctrl && !alt => if c == ' ' { " ".into() } else { String::new() },
                // A chord. The console has no character for it, and one would be typed.
                _ if ctrl && event.text.is_empty() => String::new(),
                _ if event.text.is_empty() => typed.to_string(),
                _ => event.text.to_string(),
            };
            (found, typed)
        }
    };
    let (number, place) = found.unwrap_or_default();
    if number == 0 && typed.is_empty() {
        return;
    }
    let state = [(shift, SHIFT), (ctrl, LEFT_CTRL), (alt, LEFT_ALT)].iter().filter(|(on, _)| *on).fold(place & ENHANCED, |all, (_, bit)| all | bit);
    let down = (event.kind != Kind::Release) as u8;
    let units: Vec<u16> = typed.encode_utf16().collect();
    for unit in if units.is_empty() { &[0][..] } else { &units } {
        let _ = write!(out, "\x1b[{number};{};{unit};{down};{state};1_", place & !ENHANCED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_records_of_the_windows_console() {
        let char = |c, mods| KeyEvent::new(Key::Char(c), mods);
        let named = |n, mods| KeyEvent::new(Key::Named(n), mods);
        let none = Mods::default();
        for (event, expected) in [
            (char('a', none), "65;30;97;1;0;1"),
            (KeyEvent { kind: Kind::Release, ..char('a', none) }, "65;30;97;0;0;1"),
            (KeyEvent { shifted: Some('A'), text: "A", ..char('a', Mods::SHIFT) }, "65;30;65;1;16;1"),
            (char('c', Mods::CTRL), "67;46;3;1;8;1"),
            (char('x', Mods::ALT), "88;45;120;1;2;1"),
            (char(' ', Mods::CTRL), "32;57;32;1;8;1"),
            (char('q', Mods::CTRL.with(Mods::ALT)), "81;16;0;1;10;1"),
            (KeyEvent { text: "@", ..char('q', none) }, "81;16;64;1;0;1"),
            // Where a French keyboard has its A, and what it types for 2.
            (KeyEvent { base: Some('q'), ..char('a', none) }, "65;16;97;1;0;1"),
            (KeyEvent { base: Some('2'), ..char('é', none) }, "50;3;233;1;0;1"),
            (named(Named::Enter, Mods::SHIFT), "13;28;13;1;16;1"),
            (named(Named::Enter, Mods::CTRL), "13;28;10;1;8;1"),
            (named(Named::KeypadEnter, none), "13;28;13;1;256;1"),
            (named(Named::Up, none), "38;72;0;1;256;1"),
            (named(Named::KeypadUp, none), "38;72;0;1;0;1"),
            (KeyEvent::new(Key::Keypad('8'), none), "104;72;56;1;0;1"),
            (KeyEvent::new(Key::Keypad('/'), none), "111;53;47;1;256;1"),
            (named(Named::F1, none), "112;59;0;1;0;1"),
            (named(Named::F12, none), "123;88;0;1;0;1"),
            (named(Named::F24, none), "135;118;0;1;0;1"),
            (named(Named::RightControl, Mods::CTRL), "17;29;0;1;264;1"),
        ] {
            let mut out = Vec::new();
            key(&event, &mut out);
            assert_eq!(String::from_utf8(out).unwrap(), format!("\x1b[{expected}_"), "{event:?}");
        }
        let mut out = Vec::new();
        key(&KeyEvent { text: "😀", ..char('😀', none) }, &mut out);
        assert_eq!(out, b"\x1b[0;0;55357;1;0;1_\x1b[0;0;56832;1;0;1_");
        out.clear();
        key(&named(Named::MediaPlay, none), &mut out);
        assert!(out.is_empty());
    }

    #[track_caller]
    fn pause_is(mods: Mods, kind: Kind, expected: &str) {
        let mut out = Vec::new();
        key(&KeyEvent { kind, ..KeyEvent::new(Key::Named(Named::Pause), mods) }, &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), format!("\x1b[{expected}_"));
    }

    #[test]
    fn pause_alone_is_the_key_that_halts_the_output() {
        pause_is(Mods::default(), Kind::Press, "19;69;0;1;0;1");
        pause_is(Mods::default(), Kind::Release, "19;69;0;0;0;1");
        pause_is(Mods::SHIFT, Kind::Press, "19;69;0;1;16;1");
        pause_is(Mods::ALT, Kind::Press, "19;69;0;1;2;1");
    }

    #[test]
    fn ctrl_makes_pause_the_break_key() {
        pause_is(Mods::CTRL, Kind::Press, "3;70;0;1;264;1");
    }

    #[test]
    fn the_break_key_comes_up_as_itself() {
        pause_is(Mods::CTRL, Kind::Release, "3;70;0;0;264;1");
    }

    #[test]
    fn shift_leaves_the_break_key_as_it_is() {
        pause_is(Mods::CTRL.with(Mods::SHIFT), Kind::Press, "3;70;0;1;280;1");
    }

    #[test]
    fn ctrl_and_alt_do_not_halt_the_output_either() {
        pause_is(Mods::CTRL.with(Mods::ALT), Kind::Press, "3;70;0;1;266;1");
    }
}
