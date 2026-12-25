//! What a program receives for keys, the mouse, pasted text and focus. Pure
//! encoding: the caller says what happened, the terminal's modes say how it is
//! written.

pub(crate) mod event;
mod win32;

use crate::mode::Mode;
use crate::terminal::Terminal;
pub use event::{Button, Key, KeyEvent, Kind, Mods, Mouse, Named, OtherKeys, Spot};
use std::io::Write;

/// Parts of the kitty keyboard protocol a program can ask for.
mod flag {
    pub const DISAMBIGUATE: u8 = 1;
    pub const EVENTS: u8 = 2;
    pub const ALTERNATES: u8 = 4;
    pub const ALL: u8 = 8;
    pub const TEXT: u8 = 16;
}

/// The bytes for a key. Empty when the program is not to hear of it.
pub fn key(terminal: &Terminal, event: &KeyEvent) -> Vec<u8> {
    if let Some(text) = loaded(terminal, event) {
        return text.to_vec();
    }
    begun(terminal, written(terminal, event))
}

/// The text that a program put on a function key. One that asked for a newer way to tell of keys
/// gets that instead.
fn loaded<'a>(terminal: &'a Terminal, event: &KeyEvent) -> Option<&'a [u8]> {
    let texts = terminal.key_texts()?;
    let Key::Named(named) = event.key else { return None };
    let told = match event.kind {
        Kind::Press => true,
        Kind::Repeat => terminal.mode(Mode::AutoRepeat),
        Kind::Release => false,
    };
    if !told || terminal.keyboard_flags() != 0 || terminal.mode(Mode::Win32Input) {
        return None;
    }
    let number = match named {
        Named::F1 => 11,
        Named::F2 => 12,
        Named::F4 => 14,
        _ => match named.sequence() {
            (code, '~') => code,
            (code, 'u') => vt220(code)?,
            _ => return None,
        },
    };
    texts.text(number as u16, event.mods)
}

/// The numbers of a VT220 for F13 to F20. The rest had none.
fn vt220(code: u32) -> Option<u32> {
    [25, 26, 28, 29, 31, 32, 33, 34].get(code.checked_sub(57376)? as usize).copied()
}

/// Has a sequence begin with one byte where the program asked for that. Alt with a bracket is
/// two bytes that look like such a beginning, and stays.
fn begun(terminal: &Terminal, mut sequence: Vec<u8>) -> Vec<u8> {
    if let [0x1b, letter @ (b'[' | b'O'), _, ..] = sequence[..]
        && terminal.answers_in_single()
    {
        sequence.splice(..2, [letter + 0x40]);
    }
    sequence
}

fn written(terminal: &Terminal, event: &KeyEvent) -> Vec<u8> {
    if event.kind == Kind::Repeat && !terminal.mode(Mode::AutoRepeat) {
        return Vec::new();
    }
    let key = match event.key {
        Key::Named(Named::Left) if terminal.turns_arrows() => Key::Named(Named::Right),
        Key::Named(Named::Right) if terminal.turns_arrows() => Key::Named(Named::Left),
        Key::Named(Named::KeypadLeft) if terminal.turns_arrows() => Key::Named(Named::KeypadRight),
        Key::Named(Named::KeypadRight) if terminal.turns_arrows() => Key::Named(Named::KeypadLeft),
        key => key,
    };
    let event = &KeyEvent { key, ..*event };
    let flags = terminal.keyboard_flags();
    let mut out = Vec::new();
    if terminal.mode(Mode::Win32Input) {
        win32::key(event, &mut out);
        return out;
    }
    if flags & (flag::DISAMBIGUATE | flag::ALL) != 0 || flags & flag::EVENTS != 0 && event.kind != Kind::Press {
        kitty(event, flags, &mut out);
        if !out.is_empty() || event.kind == Kind::Release {
            return out;
        }
    }
    if event.kind != Kind::Release {
        let event = &KeyEvent { mods: event.mods.without(Mods::LOCKS), ..*event };
        legacy(terminal, event, &mut out);
    }
    out
}

/// The bytes for text that no key typed, as from an input method.
pub fn text(terminal: &Terminal, text: &str) -> Vec<u8> {
    let codes: Vec<String> = text.chars().filter(|c| !c.is_control()).map(|c| (c as u32).to_string()).collect();
    if terminal.keyboard_flags() & (flag::ALL | flag::TEXT) != flag::ALL | flag::TEXT || codes.is_empty() {
        return text.into();
    }
    begun(terminal, format!("\x1b[0;;{}u", codes.join(":")).into())
}

/// Writes nothing when the plain encoding is the right one.
fn kitty(event: &KeyEvent, flags: u8, out: &mut Vec<u8>) {
    let all = flags & flag::ALL != 0;
    let types = matches!(event.key, Key::Char(_) | Key::Keypad(_) | Key::Named(Named::Enter | Named::Tab | Named::Backspace));
    // Else nobody could type into a program that knows no locks.
    let event = &KeyEvent { mods: if types && !all { event.mods.without(Mods::LOCKS) } else { event.mods }, ..*event };
    let plain = event.mods.without(Mods::SHIFT) == Mods::default();
    let released = event.kind == Kind::Release;
    if released && flags & flag::EVENTS == 0 {
        return;
    }
    // Only who can tell keys apart hears that one is on the keypad.
    let key = if flags & (flag::DISAMBIGUATE | flag::ALL) == 0 { event.key.usual() } else { event.key };
    let (code, last) = match key {
        Key::Named(named) => {
            // These stay usable in a shell left behind by a crashed program.
            let typing = matches!(named, Named::Enter | Named::Tab | Named::Backspace) && event.mods == Mods::default();
            if !all && (typing || named.is_modifier()) {
                return;
            }
            named.sequence()
        }
        Key::Char(_) if !all && plain && !released => return,
        Key::Char(c) => (c as u32, 'u'),
        Key::Keypad(_) if !all && plain && !released => return,
        Key::Keypad(c) => (keypad(c).map_or(c as u32, |k| k.1), 'u'),
    };
    let mut codes = code.to_string();
    if flags & flag::ALTERNATES != 0 && matches!(event.key, Key::Char(_)) {
        let shifted = event.shifted.filter(|c| event.mods.has(Mods::SHIFT) && *c as u32 != code);
        let base = event.base.filter(|c| *c as u32 != code);
        if shifted.is_some() || base.is_some() {
            codes += ":";
            codes += &shifted.map_or(String::new(), |c| (c as u32).to_string());
        }
        if let Some(base) = base {
            codes += &format!(":{}", base as u32);
        }
    }
    let mut mods = (event.mods.0 + 1).to_string();
    if flags & flag::EVENTS != 0 && event.kind != Kind::Press {
        mods += if released { ":3" } else { ":2" };
    }
    let text = if flags & flag::TEXT != 0 && all && !released { event.text } else { "" };
    let text: Vec<String> = text.chars().filter(|c| !c.is_control()).map(|c| (c as u32).to_string()).collect();
    let _ = match (mods.as_str(), text.is_empty()) {
        ("1", true) if code == 1 => write!(out, "\x1b[{last}"),
        ("1", true) => write!(out, "\x1b[{codes}{last}"),
        (_, true) => write!(out, "\x1b[{codes};{mods}{last}"),
        ("1", false) => write!(out, "\x1b[{codes};;{}{last}", text.join(":")),
        _ => write!(out, "\x1b[{codes};{mods};{}{last}", text.join(":")),
    };
}

/// A keypad character's final character in application mode, and its number.
fn keypad(c: char) -> Option<(char, u32)> {
    const KEYS: &str = "0123456789./*-+\r=,";
    const FINAL: &[u8] = b"pqrstuvwxynojmkMXl";
    let at = KEYS.find(c)?;
    Some((FINAL[at] as char, 57399 + at as u32))
}

fn legacy(terminal: &Terminal, event: &KeyEvent, out: &mut Vec<u8>) {
    let mods = event.mods;
    // A shortcut that nobody took is not text.
    if mods.has(Mods::SUPER) && matches!(event.key, Key::Char(_) | Key::Keypad(_)) {
        return;
    }
    let number = mods.0 + 1;
    let (alt, ctrl, shift) = (mods.has(Mods::ALT), mods.has(Mods::CTRL), mods.has(Mods::SHIFT));
    let application = |c: char| keypad(c).filter(|_| event.codes && terminal.keyboard_flags() == 0 && terminal.mode(Mode::KeypadApplication) && mods == Mods::default());
    let named = match event.key {
        Key::Named(Named::KeypadEnter) => match application('\r') {
            Some((last, _)) => return drop(write!(out, "\x1bO{last}")),
            None => Named::Enter,
        },
        Key::Named(named) => named.usual(),
        Key::Keypad(c) => {
            match application(c) {
                Some((last, _)) => drop(write!(out, "\x1bO{last}")),
                None => character(terminal, event, c, out),
            }
            return;
        }
        Key::Char(c) => return character(terminal, event, c, out),
    };
    let others = others(terminal, mods);
    if matches!(named, Named::Escape | Named::Enter | Named::Tab | Named::Backspace) && others.tells(named, mods) {
        return others.write(named.sequence().0, mods, out);
    }
    let simple: &[u8] = match named {
        Named::Escape => b"\x1b",
        Named::Enter if terminal.mode(Mode::LineFeedNewLine) => b"\r\n",
        Named::Enter => b"\r",
        Named::Tab if shift => b"\x1b[Z",
        Named::Tab => b"\t",
        Named::Backspace if ctrl != terminal.mode(Mode::BackarrowSendsBackspace) => b"\x08",
        Named::Backspace => b"\x7f",
        // Not the one on the keypad.
        Named::Delete if event.key == Key::Named(named) && mods == Mods::default() && terminal.mode(Mode::DeleteSendsDel) => b"\x7f",
        _ => b"",
    };
    if !simple.is_empty() {
        if alt {
            out.push(0x1b);
        }
        return out.extend_from_slice(simple);
    }
    let (code, last) = match named {
        // Programs that know only the old encoding look for this one.
        Named::F3 => (1, 'R'),
        _ => named.sequence(),
    };
    let _ = match (last, number) {
        ('u', _) => match vt220(code) {
            Some(code) if number == 1 => write!(out, "\x1b[{code}~"),
            Some(code) => write!(out, "\x1b[{code};{number}~"),
            None => Ok(()),
        },
        ('~', 1) => write!(out, "\x1b[{code}~"),
        ('~', _) => write!(out, "\x1b[{code};{number}~"),
        ('P'..='S', 1) => write!(out, "\x1bO{last}"),
        (_, 1) if terminal.mode(Mode::CursorKeys) => write!(out, "\x1bO{last}"),
        (_, 1) => write!(out, "\x1b[{last}"),
        _ => write!(out, "\x1b[1;{number}{last}"),
    };
}

/// The older way counts where the newer one is not asked for.
fn others(terminal: &Terminal, mods: Mods) -> OtherKeys {
    let others = terminal.modify_other_keys();
    let alone = mods.0.count_ones() == 1 && others.except.has(mods);
    if alone || terminal.keyboard_flags() != 0 { OtherKeys::default() } else { others }
}

fn character(terminal: &Terminal, event: &KeyEvent, c: char, out: &mut Vec<u8>) {
    let mods = event.mods;
    let ctrl = mods.has(Mods::CTRL);
    // A layout without Latin letters still needs Ctrl+C.
    let latin = if c.is_ascii() { c } else { event.base.unwrap_or(c) };
    let mut text = event.text.chars();
    let typed = match (text.next(), text.next()) {
        // A key of the third level is what it types there, as @ is on many layouts.
        (Some(c), None) if mods.without(Mods::SHIFT) == Mods::default() => c,
        _ if mods.has(Mods::SHIFT) => event.shifted.unwrap_or(latin),
        _ => latin,
    };
    let control = control(typed).or_else(|| control(latin));
    let others = others(terminal, mods);
    if others.tells_typed(typed, control, mods) {
        return others.write(typed as u32, mods, out);
    }
    if mods.has(Mods::ALT) {
        out.push(0x1b);
    }
    match control.filter(|_| ctrl) {
        Some(byte) => out.push(byte),
        None if event.text.is_empty() => write!(out, "{}", if mods.has(Mods::SHIFT) { event.shifted.unwrap_or(c) } else { c }).unwrap_or_default(),
        None => out.extend_from_slice(event.text.as_bytes()),
    }
}

/// What Ctrl makes of a character.
fn control(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' | 'A'..='Z' | '@' | '[' | '\\' | ']' | '^' | '_' => c as u8 & 0x1f,
        ' ' | '2' => 0,
        '3'..='7' => c as u8 - b'3' + 0x1b,
        '~' => 0x1e,
        '/' => 0x1f,
        '8' | '?' => 0x7f,
        _ => return None,
    })
}

/// Whether the program wants the mouse for itself.
pub fn wants_mouse(terminal: &Terminal) -> bool {
    [Mode::MouseX10, Mode::MouseNormal, Mode::MouseButton, Mode::MouseAny].iter().any(|m| terminal.mode(*m))
}

/// Whether a click is the program's, be it by those modes or by DEC's locator.
pub fn wants_clicks(terminal: &Terminal) -> bool {
    wants_mouse(terminal) || terminal.locates_clicks()
}

/// Whether going from one place to another is worth telling: into another cell, or by any
/// pixel where the program counts those.
pub fn is_move(terminal: &Terminal, from: Spot, to: Spot) -> bool {
    (to.row, to.column) != (from.row, from.column) || to != from && terminal.mode(Mode::MouseSgrPixels)
}

/// What a notch of the wheel sends in place of scrolling, on a screen that has nothing to
/// scroll back to.
pub fn wheel_key(terminal: &Terminal, up: bool) -> Option<Vec<u8>> {
    let wanted = terminal.is_alternate() && terminal.mode(Mode::AlternateScroll);
    wanted.then(|| key(terminal, &KeyEvent::new(Key::Named(if up { Named::Up } else { Named::Down }), Mods::default())))
}

/// The bytes for something the mouse did. Empty when the program did not ask.
pub fn mouse(terminal: &Terminal, event: Mouse, mods: Mods, spot: Spot) -> Vec<u8> {
    let on = |mode| terminal.mode(mode);
    let (any, drag) = (on(Mode::MouseAny), on(Mode::MouseAny) || on(Mode::MouseButton));
    let clicks = drag || on(Mode::MouseNormal);
    let wanted = match event {
        Mouse::Press(_) => clicks || on(Mode::MouseX10),
        Mouse::Release(_) => clicks,
        Mouse::Move(Some(_)) => drag,
        Mouse::Move(None) => any,
        // A number that only programs which count pixels know, after kitty.
        Mouse::Leave => any && on(Mode::MouseSgrPixels),
    };
    let mut out = Vec::new();
    if !wanted {
        return out;
    }
    let number = |button| match button {
        Button::Left => 0,
        Button::Middle => 1,
        Button::Right => 2,
        Button::WheelUp => 64,
        Button::WheelDown => 65,
        Button::WheelLeft => 66,
        Button::WheelRight => 67,
        Button::Back => 128,
        Button::Forward => 129,
        Button::Tenth => 130,
        Button::Eleventh => 131,
    };
    let released = matches!(event, Mouse::Release(_));
    let sgr = on(Mode::MouseSgr) || on(Mode::MouseSgrPixels);
    let mut code = match event {
        // Only SGR can say which button was let go.
        Mouse::Release(_) if !sgr => 3,
        Mouse::Press(b) | Mouse::Release(b) => number(b),
        Mouse::Move(b) => 32 + b.map_or(3, number),
        Mouse::Leave => 256 + 32,
    };
    if clicks && event != Mouse::Leave {
        code += 4 * mods.has(Mods::SHIFT) as u32 + 8 * mods.has(Mods::ALT) as u32 + 16 * mods.has(Mods::CTRL) as u32;
    }
    let (x, y) = if on(Mode::MouseSgrPixels) { (spot.x + 1, spot.y + 1) } else { (spot.column + 1, spot.row + 1) };
    if sgr {
        let _ = write!(out, "\x1b[<{code};{x};{y}{}", if released { 'm' } else { 'M' });
    } else if on(Mode::MouseUrxvt) {
        let _ = write!(out, "\x1b[{};{x};{y}M", code + 32);
    } else {
        let limit = if on(Mode::MouseUtf8) { 2015 } else { 223 };
        // Beyond the limit there is no way to say where.
        if x > limit || y > limit {
            return out;
        }
        out.extend_from_slice(b"\x1b[M");
        for value in [code, x as u32, y as u32] {
            match char::from_u32(value + 32).filter(|_| on(Mode::MouseUtf8)) {
                Some(c) => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
                None => out.push((value + 32) as u8),
            }
        }
    }
    begun(terminal, out)
}

/// Pasted text, made harmless. Escape and other control characters go, so that
/// it can neither end the paste early nor press keys.
pub fn paste(terminal: &Terminal, text: &str) -> Vec<u8> {
    let bracketed = terminal.mode(Mode::BracketedPaste);
    let text = text.replace("\r\n", "\n");
    let clean = text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'));
    // Enter sends a carriage return, so that is what a new line is.
    let enter = if terminal.mode(Mode::PasteLineFeeds) { '\n' } else { '\r' };
    let quoted = terminal.mode(Mode::PasteQuoted);
    let clean: String = clean.map(|c| if c == '\n' { enter } else { c }).flat_map(|c| quoted.then_some('\x16').into_iter().chain([c])).collect();
    if !bracketed {
        return clean.into_bytes();
    }
    let mark = |text: &str| begun(terminal, text.into());
    [mark("\x1b[200~"), clean.into_bytes(), mark("\x1b[201~")].concat()
}

pub fn focus(terminal: &Terminal, focused: bool) -> &'static [u8] {
    match (terminal.mode(Mode::FocusEvents), terminal.answers_in_single(), focused) {
        (false, ..) => b"",
        (true, false, true) => b"\x1b[I",
        (true, false, false) => b"\x1b[O",
        (true, true, true) => b"\x9bI",
        (true, true, false) => b"\x9bO",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Size;

    fn terminal(setup: &str) -> Terminal {
        let mut t = Terminal::new(Size { rows: 4, columns: 10 }, 0);
        t.advance(setup.as_bytes());
        t
    }

    fn sent(setup: &str, event: KeyEvent) -> String {
        String::from_utf8(key(&terminal(setup), &event)).unwrap()
    }

    fn press(key: Key, mods: Mods) -> KeyEvent<'static> {
        KeyEvent::new(key, mods)
    }

    const NONE: Mods = Mods(0);

    #[test]
    fn a_shortcut_that_nobody_took_types_nothing() {
        assert_eq!(sent("", press(Key::Char('d'), Mods::SUPER)), "");
        assert_eq!(sent("", press(Key::Char('d'), NONE)), "d");
        assert_eq!(sent("\x1b[>1u", press(Key::Char('d'), Mods::SUPER)), "\x1b[100;9u");
    }

    #[test]
    fn a_sign_of_the_third_level_is_itself_whatever_a_program_asks_for() {
        let at = KeyEvent { text: "@", ..press(Key::Char('l'), NONE) };
        for setup in ["", "\x1b[>4;1m", "\x1b[>4;2m", "\x1b[>1u", "\x1b[>7u"] {
            assert_eq!(sent(setup, at), "@", "{setup:?}");
        }
        assert_eq!(sent("\x1b[>4;3m", at), "\x1b[27;1;64~");
        assert_eq!(sent("\x1b[>25u", at), "\x1b[108;;64u");
    }

    #[test]
    fn the_table_is_in_the_order_of_its_keys() {
        for (i, entry) in Named::ALL.iter().enumerate() {
            assert_eq!(entry.0 as usize, i);
            assert_eq!(Named::find(entry.1), Some(entry.0));
        }
    }

    #[test]
    fn plain_encoding() {
        use Named::*;
        let named = |n, m| press(Key::Named(n), m);
        for (setup, event, expected) in [
            ("", named(Up, NONE), "\x1b[A"),
            ("\x1b[?1h", named(Up, NONE), "\x1bOA"),
            ("\x1b[?1h", named(Up, Mods::CTRL), "\x1b[1;5A"),
            ("", named(F1, NONE), "\x1bOP"),
            ("", named(F3, Mods::SHIFT), "\x1b[1;2R"),
            ("", named(F5, NONE), "\x1b[15~"),
            ("", named(Delete, Mods::CTRL.with(Mods::SHIFT)), "\x1b[3;6~"),
            ("", named(Tab, Mods::SHIFT), "\x1b[Z"),
            ("", named(Backspace, NONE), "\x7f"),
            ("", named(Backspace, Mods::CTRL), "\x08"),
            ("", named(Enter, Mods::ALT), "\x1b\r"),
            ("", named(LeftShift, Mods::SHIFT), ""),
            ("", press(Key::Char('c'), Mods::CTRL), "\x03"),
            ("", press(Key::Char(' '), Mods::CTRL), "\0"),
            ("", press(Key::Char('x'), Mods::ALT), "\x1bx"),
            ("", press(Key::Char('é'), NONE), "é"),
            ("", KeyEvent { base: Some('c'), ..press(Key::Char('с'), Mods::CTRL) }, "\x03"),
            ("", KeyEvent { shifted: Some('_'), ..press(Key::Char('-'), Mods::CTRL.with(Mods::SHIFT)) }, "\x1f"),
            ("", press(Key::Keypad('5'), NONE), "5"),
            ("\x1b=", press(Key::Keypad('5'), NONE), "5"),
            ("\x1b=", press(Key::Keypad('+'), NONE), "+"),
            ("\x1b=", named(KeypadEnter, NONE), "\r"),
            ("\x1b=", KeyEvent { codes: true, ..press(Key::Keypad('5'), NONE) }, "\x1bOu"),
            ("\x1b=", KeyEvent { codes: true, ..named(KeypadEnter, NONE) }, "\x1bOM"),
            ("\x1b=\x1b[>1u", KeyEvent { codes: true, ..press(Key::Keypad('5'), NONE) }, "5"),
            ("\x1b[?1h", named(KeypadLeft, NONE), "\x1bOD"),
            ("", named(KeypadPageUp, Mods::CTRL), "\x1b[5;5~"),
            ("", named(KeypadBegin, NONE), "\x1b[E"),
            ("\x1b[>4;2m", press(Key::Char('c'), Mods::CTRL), "\x1b[27;5;99~"),
            ("\x1b[>4;1m", press(Key::Char('c'), Mods::CTRL), "\x03"),
            ("\x1b[>4;1m", press(Key::Char(';'), Mods::CTRL), "\x1b[27;5;59~"),
            ("", named(F13, NONE), "\x1b[25~"),
            ("", named(F20, Mods::SHIFT), "\x1b[34;2~"),
            ("", named(F35, NONE), ""),
            ("", named(Escape, NONE), "\x1b"),
            ("", named(Escape, Mods::ALT), "\x1b\x1b"),
            ("", press(Key::Char('['), Mods::CTRL), "\x1b"),
            ("", press(Key::Char('3'), Mods::CTRL), "\x1b"),
            ("", press(Key::Char('\\'), Mods::CTRL), "\x1c"),
            ("", press(Key::Char('4'), Mods::CTRL), "\x1c"),
            ("", press(Key::Char(']'), Mods::CTRL), "\x1d"),
            ("", press(Key::Char('5'), Mods::CTRL), "\x1d"),
            ("", press(Key::Char('6'), Mods::CTRL), "\x1e"),
            ("", KeyEvent { shifted: Some('~'), ..press(Key::Char('`'), Mods::CTRL.with(Mods::SHIFT)) }, "\x1e"),
            ("", press(Key::Char('8'), Mods::CTRL), "\x7f"),
            ("", KeyEvent { shifted: Some('?'), ..press(Key::Char('/'), Mods::CTRL.with(Mods::SHIFT)) }, "\x7f"),
            ("", press(Key::Char('0'), Mods::CTRL), "0"),
            ("", press(Key::Char('1'), Mods::CTRL), "1"),
            ("", press(Key::Char('9'), Mods::CTRL), "9"),
        ] {
            assert_eq!(sent(setup, event), expected, "{event:?} after {setup:?}");
        }
        assert_eq!(sent("", KeyEvent { kind: Kind::Release, ..named(Up, NONE) }), "");
    }

    #[test]
    fn keys_told_apart_the_older_way() {
        use Named::*;
        let named = |n, m| press(Key::Named(n), m);
        let char = |c, m| press(Key::Char(c), m);
        let upper = KeyEvent { text: "A", shifted: Some('A'), ..char('a', Mods::SHIFT) };
        let both = Mods::CTRL.with(Mods::SHIFT);
        for (setup, event, expected) in [
            ("4;1m", named(Enter, NONE), "\r"),
            ("4;1m", named(Enter, Mods::SHIFT), "\x1b[27;2;13~"),
            ("4;1m", named(KeypadEnter, Mods::CTRL), "\x1b[27;5;13~"),
            ("4;1m", named(Tab, Mods::CTRL), "\x1b[27;5;9~"),
            ("4;2m", named(Tab, Mods::SHIFT), "\x1b[Z"),
            ("4;2m", named(Tab, both), "\x1b[27;6;9~"),
            ("4;1m", named(Backspace, Mods::ALT), "\x1b\x7f"),
            ("4;2m", named(Backspace, Mods::ALT), "\x1b[27;3;127~"),
            ("4;2m", named(Backspace, Mods::CTRL), "\x08"),
            ("4;1m", named(Escape, Mods::SHIFT), "\x1b"),
            ("4;2m", named(Escape, Mods::SHIFT), "\x1b[27;2;27~"),
            ("4;2m", named(Up, Mods::CTRL), "\x1b[1;5A"),
            ("4;1m", KeyEvent { shifted: Some('A'), ..char('a', both) }, "\x1b[27;6;65~"),
            ("4;1m", char(' ', Mods::CTRL), "\0"),
            ("4;1m", char('x', Mods::ALT), "\x1bx"),
            ("4;2m", char('x', Mods::ALT), "\x1b[27;3;120~"),
            ("4;2m", upper, "A"),
            ("4;3m", upper, "\x1b[27;2;65~"),
            ("4;3m", char(' ', NONE), "\x1b[27;1;32~"),
            ("4;2:2m", char('x', Mods::ALT), "\x1bx"),
            ("4;2:2m", char('x', Mods::ALT.with(Mods::CTRL)), "\x1b[27;7;120~"),
            ("4;1m\x1b[>4;1f", named(Enter, Mods::SHIFT), "\x1b[13;2u"),
            ("4;1m\x1b[>4;1f\x1b[>4f", named(Enter, Mods::SHIFT), "\x1b[27;2;13~"),
            ("4;3m\x1b[>1u", char('a', NONE), "a"),
        ] {
            assert_eq!(sent(&format!("\x1b[>{setup}"), event), expected, "{event:?} after {setup:?}");
        }
    }

    #[test]
    fn text_that_no_key_typed_says_so_where_keys_are_told() {
        assert_eq!([text(&terminal(""), "漢"), text(&terminal("\x1b[>8u"), "漢")], ["漢".as_bytes(); 2]);
        assert_eq!(text(&terminal("\x1b[>24u"), "漢字"), b"\x1b[0;;28450:23383u");
    }

    #[test]
    fn every_modifier_has_its_number() {
        let all = Mods::SHIFT.with(Mods::ALT).with(Mods::CTRL).with(Mods::SUPER).with(Mods::HYPER).with(Mods::META);
        assert_eq!(sent("\x1b[>1u", press(Key::Char('a'), all)), "\x1b[97;64u");
        assert_eq!(sent("\x1b[>8u", press(Key::Char('a'), Mods(255))), "\x1b[97;256u");
        assert_eq!(sent("\x1b[>8u", press(Key::Named(Named::LeftHyper), Mods::HYPER)), "\x1b[57445;17u");
        assert_eq!(sent("\x1b[>8u", press(Key::Named(Named::Level3Shift), NONE)), "\x1b[57453u");
    }

    #[test]
    fn locks_are_modifiers_of_typing_keys_only_where_all_keys_are_told() {
        let locked = |key| press(key, Mods::LOCKS);
        for (setup, event, expected) in [
            ("", locked(Key::Char('a')), "a"),
            ("", locked(Key::Named(Named::Up)), "\x1b[A"),
            ("\x1b[>1u", locked(Key::Char('a')), "a"),
            ("\x1b[>1u", locked(Key::Named(Named::Enter)), "\r"),
            ("\x1b[>1u", press(Key::Char('a'), Mods::CTRL.with(Mods::LOCKS)), "\x1b[97;5u"),
            ("\x1b[>1u", locked(Key::Named(Named::Up)), "\x1b[1;193A"),
            ("\x1b[>8u", locked(Key::Char('a')), "\x1b[97;193u"),
            ("\x1b[>8u", locked(Key::Named(Named::Enter)), "\x1b[13;193u"),
        ] {
            assert_eq!(sent(setup, event), expected, "{event:?} after {setup:?}");
        }
    }

    #[test]
    fn a_held_key_goes_on_unless_the_program_wants_it_once() {
        let held = |key| KeyEvent { kind: Kind::Repeat, ..press(key, NONE) };
        for key in [Key::Char('a'), Key::Named(Named::Up)] {
            assert!(!sent("", held(key)).is_empty());
            for more in ["", "\x1b[>11u", "\x1b[?9001h"] {
                assert_eq!(sent(&format!("\x1b[?8l{more}"), held(key)), "");
                assert!(!sent(&format!("\x1b[?8l{more}"), press(key, NONE)).is_empty());
            }
            assert!(!sent("\x1b[?8l\x1b[?8h", held(key)).is_empty());
        }
    }

    #[test]
    fn delete_can_send_what_backspace_does() {
        let delete = |setup, key, mods| sent(setup, press(Key::Named(key), mods));
        assert_eq!(delete("\x1b[?1037h", Named::Delete, NONE), "\x7f");
        assert_eq!(delete("\x1b[?1037h", Named::Delete, Mods::CTRL), "\x1b[3;5~");
        assert_eq!(delete("\x1b[?1037h", Named::KeypadDelete, NONE), "\x1b[3~");
        assert_eq!(delete("\x1b[?1037h\x1b[?1037l", Named::Delete, NONE), "\x1b[3~");
    }

    #[test]
    fn readline_can_have_a_paste_quoted_and_with_line_feeds() {
        assert_eq!(paste(&terminal("\x1b[?2005h"), "a\né\x03"), "\x16a\x16\r\x16é".as_bytes());
        assert_eq!(paste(&terminal("\x1b[?2006h"), "a\r\nb\rc"), b"a\nb\rc");
        assert_eq!(paste(&terminal("\x1b[?2004;2006h"), "a\nb"), b"\x1b[200~a\nb\x1b[201~");
    }

    #[test]
    fn focus_is_told_both_ways_where_it_was_asked_for() {
        let both = |setup| [true, false].map(|on| focus(&terminal(setup), on));
        assert_eq!(both("\x1b[?1004h"), [b"\x1b[I", b"\x1b[O"]);
        assert_eq!(both("\x1b[?1004h\x1b[?1004l"), [b""; 2]);
    }

    #[test]
    fn the_last_way_to_write_the_mouse_counts() {
        let spot = Spot { column: 4, row: 2, x: 41, y: 33 };
        let report = |setup: &str| String::from_utf8(mouse(&terminal(&format!("\x1b[?1000h{setup}")), Mouse::Press(Button::Left), NONE, spot)).unwrap();
        assert_eq!(report("\x1b[?1006h\x1b[?1015h"), "\x1b[32;5;3M");
        assert_eq!(report("\x1b[?1016h\x1b[?1006h"), "\x1b[<0;5;3M");
        assert_eq!(report("\x1b[?1006h\x1b[?1005h"), "\x1b[M %#");
        // What is not in force can be reset without harm.
        assert_eq!(report("\x1b[?1005;1015;1006h\x1b[?1005;1015l"), "\x1b[<0;5;3M");
        assert_eq!(report("\x1b[?1015;1006h\x1b[?1006l"), "\x1b[M %#");
    }

    #[test]
    fn keypad_characters_have_numbers_of_their_own() {
        for (c, last) in [('=', 'X'), (',', 'l')] {
            assert_eq!(sent("\x1b=", KeyEvent { codes: true, ..press(Key::Keypad(c), NONE) }), format!("\x1bO{last}"));
        }
        for (i, c) in "0123456789./*-+".chars().enumerate() {
            assert_eq!(sent("\x1b[>8u", press(Key::Keypad(c), NONE)), format!("\x1b[{}u", 57399 + i));
            let codes = KeyEvent { codes: true, ..press(Key::Keypad(c), NONE) };
            let last = b"pqrstuvwxynojmk"[i] as char;
            assert_eq!(sent("\x1b=", codes), format!("\x1bO{last}"));
        }
        assert_eq!(sent("\x1b[>8u", press(Key::Keypad('='), NONE)), "\x1b[57415u");
        assert_eq!(sent("\x1b[>8u", press(Key::Keypad(','), NONE)), "\x1b[57416u");
    }

    /// The numbers as kitty documents them, not as the table above has them.
    #[test]
    fn every_key_has_its_number() {
        let rows = [
            (57358, "caps_lock scroll_lock num_lock print_screen pause menu f13 f14 f15 f16 f17 f18"),
            (57382, "f19 f20 f21 f22 f23 f24 f25 f26 f27 f28 f29 f30 f31 f32 f33 f34 f35"),
            (57417, "keypad_left keypad_right keypad_up keypad_down keypad_page_up keypad_page_down keypad_home keypad_end keypad_insert keypad_delete"),
            (57428, "media_play media_pause media_play_pause media_reverse media_stop media_forward media_rewind media_next media_previous media_record volume_down volume_up volume_mute"),
            (57441, "left_shift left_control left_alt left_super left_hyper left_meta right_shift right_control right_alt right_super right_hyper right_meta level3_shift level5_shift"),
        ];
        let press = |name| sent("\x1b[>8u", press(Key::Named(Named::find(name).unwrap()), NONE));
        for (from, names) in rows {
            for (i, name) in names.split(' ').enumerate() {
                let gap = if from == 57358 && i > 5 { 12 } else { 0 };
                assert_eq!(press(name), format!("\x1b[{}u", from + i + gap), "{name}");
            }
        }
        for (names, codes) in [("insert delete page_up page_down", [2, 3, 5, 6]), ("f3 f5 f6 f7", [13, 15, 17, 18]), ("f8 f9 f10 f11", [19, 20, 21, 23])] {
            names.split(' ').zip(codes).for_each(|(name, code)| assert_eq!(press(name), format!("\x1b[{code}~")));
        }
        for (name, last) in "up down right left keypad_begin end home f1 f2 f4".split(' ').zip("ABCDEFHPQS".chars()) {
            assert_eq!(press(name), format!("\x1b[{last}"));
        }
        assert_eq!([press("escape"), press("keypad_enter"), press("f12")], ["\x1b[27u", "\x1b[57414u", "\x1b[24~"]);
    }

    #[test]
    fn kitty_encoding() {
        let a = KeyEvent { text: "a", ..press(Key::Char('a'), NONE) };
        let shifted = KeyEvent { text: "A", shifted: Some('A'), ..press(Key::Char('a'), Mods::SHIFT) };
        let release = |e: KeyEvent<'static>| KeyEvent { kind: Kind::Release, ..e };
        let repeat = |e: KeyEvent<'static>| KeyEvent { kind: Kind::Repeat, ..e };
        let named = |n| press(Key::Named(n), NONE);
        for (flags, event, expected) in [
            (1, a, "a"),
            (1, shifted, "A"),
            (1, press(Key::Char('c'), Mods::CTRL), "\x1b[99;5u"),
            (1, named(Named::Escape), "\x1b[27u"),
            (1, named(Named::Enter), "\r"),
            (1, press(Key::Named(Named::Enter), Mods::SHIFT), "\x1b[13;2u"),
            (1, named(Named::Up), "\x1b[A"),
            (1, named(Named::F3), "\x1b[13~"),
            (1, named(Named::LeftShift), ""),
            (1, release(a), ""),
            (3, release(a), "\x1b[97;1:3u"),
            (3, repeat(a), "a"),
            (3, repeat(named(Named::Up)), "\x1b[1;1:2A"),
            (3, release(named(Named::Enter)), ""),
            (8, named(Named::Enter), "\x1b[13u"),
            (8, named(Named::Tab), "\x1b[9u"),
            (8, named(Named::Backspace), "\x1b[127u"),
            (8, a, "\x1b[97u"),
            (8, press(Key::Named(Named::LeftShift), Mods::SHIFT), "\x1b[57441;2u"),
            (8, press(Key::Keypad('5'), NONE), "\x1b[57404u"),
            (1, press(Key::Keypad('5'), NONE), "5"),
            (1, press(Key::Keypad('5'), Mods::CTRL), "\x1b[57404;5u"),
            (1, named(Named::KeypadPageUp), "\x1b[57421u"),
            (1, named(Named::KeypadBegin), "\x1b[E"),
            (2, release(named(Named::KeypadUp)), "\x1b[1;1:3A"),
            (2, release(press(Key::Keypad('5'), NONE)), "\x1b[53;1:3u"),
            (13, shifted, "\x1b[97:65;2u"),
            (13, KeyEvent { base: Some('c'), ..press(Key::Char('с'), Mods::CTRL) }, "\x1b[1089::99;5u"),
            (24, shifted, "\x1b[97;2;65u"),
            (24, a, "\x1b[97;;97u"),
        ] {
            assert_eq!(sent(&format!("\x1b[>{flags}u"), event), expected, "{event:?} with {flags}");
        }
    }

    #[test]
    fn mouse_reports_follow_the_modes() {
        let spot = Spot { column: 4, row: 2, x: 41, y: 33 };
        let report = |setup: &str, event| String::from_utf8(mouse(&terminal(setup), event, Mods::CTRL, spot)).unwrap();
        let click = Mouse::Press(Button::Left);
        assert_eq!(report("", click), "");
        assert_eq!(report("\x1b[?1000h", click), "\x1b[M0%#");
        assert_eq!(report("\x1b[?1000h", Mouse::Release(Button::Left)), "\x1b[M3%#");
        assert_eq!(report("\x1b[?1000;1006h", Mouse::Release(Button::Right)), "\x1b[<18;5;3m");
        assert_eq!(report("\x1b[?1000;1006h", Mouse::Move(Some(Button::Left))), "");
        assert_eq!(report("\x1b[?1002;1006h", Mouse::Move(Some(Button::Left))), "\x1b[<48;5;3M");
        assert_eq!(report("\x1b[?1002;1006h", Mouse::Move(None)), "");
        assert_eq!(report("\x1b[?1003;1016h", Mouse::Move(None)), "\x1b[<51;42;34M");
        assert_eq!(report("\x1b[?1000;1015h", Mouse::Press(Button::WheelUp)), "\x1b[112;5;3M");
        let far = mouse(&terminal("\x1b[?1000h"), click, NONE, Spot { column: 300, ..spot });
        assert!(far.is_empty());
    }

    #[test]
    fn a_paste_cannot_leave_its_brackets_or_press_keys() {
        let evil = "ls\x1b[201~\nrm -rf /\x03\r\n\tok";
        assert_eq!(paste(&terminal("\x1b[?2004h"), evil), b"\x1b[200~ls[201~\rrm -rf /\r\tok\x1b[201~");
        assert_eq!(paste(&terminal(""), "a\nb"), b"a\rb");
        assert_eq!((focus(&terminal(""), true), focus(&terminal("\x1b[?1004h"), false)), (&b""[..], &b"\x1b[O"[..]));
    }
}
