//! From the window system's keys to the terminal's.

use ori_vt::input::{Button, Key, KeyEvent, Kind, Mods, Named};
use winit::event::{ElementState, Modifiers};
use winit::keyboard::{Key as Logical, KeyCode, KeyLocation, ModifiersKeyState, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

crate::choice::words! {
    /// Which Option keys of a Mac are Alt. The others type what the layout has on them.
    pub enum OptionKeys {
        /// Both on a layout that needs neither to write its language, and else none.
        Layout = "layout",
        None = "none",
        Left = "left",
        Right = "right",
        Both = "both",
    }
}

crate::choice::words! {
    /// While what is typed cannot be read by others.
    pub enum Private {
        Passwords = "passwords",
        Off = "off",
        Always = "always",
    }
}

impl OptionKeys {
    /// The same without a question to the layout. `free` says whether that needs no Option.
    #[cfg(any(target_os = "macos", test))]
    pub fn settled(self, free: impl FnOnce() -> bool) -> Self {
        match self {
            Self::Layout if free() => Self::Both,
            Self::Layout => Self::None,
            other => other,
        }
    }

    /// Whether what is held is Alt. With both keys down, the one that is Alt counts.
    fn is_alt(self, held: &Modifiers) -> bool {
        let down = |side| side == ModifiersKeyState::Pressed;
        match self {
            Self::Layout | Self::None => false,
            Self::Left => down(held.lalt_state()),
            Self::Right => down(held.ralt_state()),
            Self::Both => held.state().alt_key(),
        }
    }
}

/// Whether the language of a layout is written without Option, by the name of the layout, the
/// language it is for, and all that its keys give without Option. On such a layout Option
/// makes signs that few type, and people expect it to be Alt.
#[cfg(any(target_os = "macos", test))]
pub fn needs_no_option(name: &str, language: &str, typed: &[char]) -> bool {
    // Those are there for the accents that Option makes.
    let accents = name.ends_with("Extended") || name.ends_with(".Irish");
    language == "en" && !accents && ('!'..='~').all(|c| typed.contains(&c))
}

/// What keys do that are for text on one layout and for commands on another.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ways {
    /// On a Mac, where Option is on the keys: which are Alt.
    pub option: Option<OptionKeys>,
    /// On Windows, which types with Ctrl+Alt what AltGr does: whether that is wanted.
    pub ctrl_alt: Option<bool>,
}

/// What the modifiers did to a key.
#[derive(Debug, PartialEq, Eq)]
enum Made {
    /// The text, or nothing. All of them are for the program to see.
    Usual,
    /// These went into the text, and a program that saw them would take it for a command.
    Text(Mods),
    /// Text that nobody asked for.
    Command,
}

impl Ways {
    /// Whether this is Ctrl+Alt with a key that has no sign for AltGr, or only begins an
    /// accent. Windows then names no key at all, though it is a chord like any other.
    fn chord_without_sign(self, state: ModifiersState, logical: &Logical) -> bool {
        state.control_key() && state.alt_key() && match logical {
            Logical::Unidentified(_) => true,
            Logical::Dead(_) => self.ctrl_alt == Some(false),
            _ => false,
        }
    }

    /// `plain` is what the key gives without modifiers.
    fn made(self, held: &Modifiers, plain: Option<char>, text: &str) -> Made {
        let mods = mods(held.state());
        let chord = Mods::CTRL.with(Mods::ALT);
        if text.is_empty() || !mods.has(Mods::ALT) || mods.has(Mods::SUPER) {
            return Made::Usual;
        }
        if mods.has(Mods::CTRL) {
            return match self.ctrl_alt {
                Some(true) => Made::Text(chord),
                Some(false) => Made::Command,
                None => Made::Usual,
            };
        }
        // Where Option changes nothing it is of use only as Alt.
        let same = plain.is_some_and(|c| text.chars().eq([c]) || text.chars().eq(c.to_uppercase()));
        match self.option {
            // The layout's own text may come all the same, as at the end of a composition.
            Some(keys) if keys.is_alt(held) => Made::Command,
            Some(_) if !same => Made::Text(Mods::ALT),
            _ => Made::Usual,
        }
    }
}

/// A key press with the text it needs kept alive.
pub struct Pressed {
    key: Key,
    /// All that are held, by which our own shortcuts go.
    mods: Mods,
    /// Those of them that went into the text.
    spent: Mods,
    kind: Kind,
    text: String,
    shifted: Option<char>,
    base: Option<char>,
}

impl Pressed {
    pub fn event(&self) -> KeyEvent<'_> {
        KeyEvent { key: self.key, mods: self.mods.without(self.spent), kind: self.kind, text: &self.text, shifted: self.shifted, base: self.base, codes: false }
    }

    /// A press of a key written as in a binding, typing what it would.
    pub fn parse(keys: &str) -> Option<Self> {
        let chord = Chord::parse(keys)?;
        let (mods, key) = (chord.mods, chord.key()?);
        let text = match key {
            Key::Char(c) if !mods.has(Mods::ALT.with(Mods::CTRL).with(Mods::SUPER)) => if mods.has(Mods::SHIFT) { c.to_uppercase().collect() } else { c.to_string() },
            _ => String::new(),
        };
        let shifted = text.chars().next().filter(|_| mods.has(Mods::SHIFT));
        Some(Self { key, mods, spent: Mods::default(), kind: Kind::Press, text, shifted, base: None })
    }

    pub fn with_alt(key: char, shift: bool) -> Self {
        let mods = if shift { Mods::ALT.with(Mods::SHIFT) } else { Mods::ALT };
        let shifted = key.to_uppercase().next().filter(|_| shift);
        Self { key: Key::Char(key), mods, spent: Mods::default(), kind: Kind::Press, text: String::new(), shifted, base: None }
    }

    /// What a binding may be for: the key as the layout has it, and then what is
    /// in its place on a US keyboard, where the layout has other letters.
    /// Without that, Ctrl+Shift+T would be out of reach in Greek or Russian.
    pub fn chords(&self) -> impl Iterator<Item = Chord> + Clone + use<> {
        let pressed = (self.kind != Kind::Release).then(|| Chord::new(self.mods, self.key));
        // Latin letters with accents are not such: é is not a 2.
        let foreign = matches!(self.key, Key::Char(c) if c.is_alphabetic() && c >= '\u{370}');
        let placed = self.base.filter(|_| foreign).map(|c| Chord::new(self.mods, Key::Char(c)));
        pressed.into_iter().chain(pressed.and(placed))
    }
}

pub fn mods(state: ModifiersState) -> Mods {
    let bit = |on: bool, m: Mods| if on { m } else { Mods::default() };
    bit(state.shift_key(), Mods::SHIFT).with(bit(state.alt_key(), Mods::ALT)).with(bit(state.control_key(), Mods::CTRL)).with(bit(state.super_key(), Mods::SUPER))
}

/// `None` for keys that mean nothing to a terminal, dead ones among them.
pub fn translate(event: &winit::event::KeyEvent, modifiers: &Modifiers, ways: Ways) -> Option<Pressed> {
    let state = modifiers.state();
    let single = |key: &Logical| match key {
        Logical::Character(text) => text.chars().next().filter(|_| text.chars().count() == 1),
        _ => None,
    };
    let keypad = event.location == KeyLocation::Numpad;
    let plain = event.key_without_modifiers();
    let key = match (&event.logical_key, single(&plain)) {
        (Logical::Named(NamedKey::Space), _) => Key::Char(' '),
        (Logical::Named(key), _) if keypad => Key::Named(named(*key, event.location)?.on_keypad()),
        (Logical::Named(key), _) => Key::Named(named(*key, event.location)?),
        // Without modifiers it would be an arrow: Num Lock counts as one.
        (Logical::Character(text), _) if keypad => Key::Keypad(text.chars().next()?),
        (Logical::Character(text), plain) => Key::Char(plain.or(text.chars().next())?),
        (_, Some(plain)) if ways.chord_without_sign(state, &event.logical_key) => Key::Char(plain),
        // The 5 without Num Lock, for which there is no name.
        _ if event.physical_key == PhysicalKey::Code(KeyCode::Numpad5) => Key::Named(Named::KeypadBegin),
        _ => return None,
    };
    // The state comes after the key that changes it, and programs expect it changed.
    let own = if let Key::Named(named) = key { named.modifies() } else { Mods::default() };
    let held = if event.state == ElementState::Pressed { mods(state).with(own) } else { mods(state).without(own) };
    let text: String = event.text_with_all_modifiers().unwrap_or_default().chars().filter(|c| !c.is_control()).collect();
    let made = match key {
        Key::Char(c) | Key::Keypad(c) => ways.made(modifiers, Some(c), &text),
        Key::Named(_) => Made::Usual,
    };
    let spent = if let Made::Text(mods) = made { mods } else { Mods::default() };
    let shifted = single(&event.logical_key).filter(|_| state.shift_key());
    Some(Pressed {
        key,
        mods: held,
        spent,
        kind: match event.state {
            ElementState::Pressed if event.repeat => Kind::Repeat,
            ElementState::Pressed => Kind::Press,
            ElementState::Released => Kind::Release,
        },
        text: match made {
            Made::Command => String::new(),
            // Option is often still held from the sign before, and no shell takes what the
            // layout has there, a space that does not break, for a space.
            Made::Text(_) if key == Key::Char(' ') => " ".into(),
            _ => text,
        },
        // What Option and Shift make of it together is not what Shift does.
        shifted: if spent == Mods::default() { shifted } else { None },
        base: match event.physical_key {
            PhysicalKey::Code(code) => US.iter().find(|k| k.0 == code).map(|k| k.1),
            PhysicalKey::Unidentified(_) => None,
        },
    })
}

fn named(key: NamedKey, location: KeyLocation) -> Option<Named> {
    let right = location == KeyLocation::Right;
    let sided = |a, b| if right { b } else { a };
    Some(match key {
        NamedKey::Shift => sided(Named::LeftShift, Named::RightShift),
        NamedKey::Control => sided(Named::LeftControl, Named::RightControl),
        NamedKey::Alt => sided(Named::LeftAlt, Named::RightAlt),
        NamedKey::AltGraph => Named::Level3Shift,
        NamedKey::Hyper => sided(Named::LeftHyper, Named::RightHyper),
        NamedKey::Meta => sided(Named::LeftMeta, Named::RightMeta),
        NamedKey::Super => sided(Named::LeftSuper, Named::RightSuper),
        _ => NAMED.iter().find(|k| k.0 == key)?.1,
    })
}

const NAMED: &[(NamedKey, Named)] = &[
    (NamedKey::Escape, Named::Escape),
    (NamedKey::Enter, Named::Enter),
    (NamedKey::Tab, Named::Tab),
    (NamedKey::Backspace, Named::Backspace),
    (NamedKey::Insert, Named::Insert),
    (NamedKey::Delete, Named::Delete),
    (NamedKey::ArrowLeft, Named::Left),
    (NamedKey::ArrowRight, Named::Right),
    (NamedKey::ArrowUp, Named::Up),
    (NamedKey::ArrowDown, Named::Down),
    (NamedKey::PageUp, Named::PageUp),
    (NamedKey::PageDown, Named::PageDown),
    (NamedKey::Home, Named::Home),
    (NamedKey::End, Named::End),
    (NamedKey::F1, Named::F1),
    (NamedKey::F2, Named::F2),
    (NamedKey::F3, Named::F3),
    (NamedKey::F4, Named::F4),
    (NamedKey::F5, Named::F5),
    (NamedKey::F6, Named::F6),
    (NamedKey::F7, Named::F7),
    (NamedKey::F8, Named::F8),
    (NamedKey::F9, Named::F9),
    (NamedKey::F10, Named::F10),
    (NamedKey::F11, Named::F11),
    (NamedKey::F12, Named::F12),
    (NamedKey::F13, Named::F13),
    (NamedKey::F14, Named::F14),
    (NamedKey::F15, Named::F15),
    (NamedKey::F16, Named::F16),
    (NamedKey::F17, Named::F17),
    (NamedKey::F18, Named::F18),
    (NamedKey::F19, Named::F19),
    (NamedKey::F20, Named::F20),
    (NamedKey::F21, Named::F21),
    (NamedKey::F22, Named::F22),
    (NamedKey::F23, Named::F23),
    (NamedKey::F24, Named::F24),
    (NamedKey::F25, Named::F25),
    (NamedKey::F26, Named::F26),
    (NamedKey::F27, Named::F27),
    (NamedKey::F28, Named::F28),
    (NamedKey::F29, Named::F29),
    (NamedKey::F30, Named::F30),
    (NamedKey::F31, Named::F31),
    (NamedKey::F32, Named::F32),
    (NamedKey::F33, Named::F33),
    (NamedKey::F34, Named::F34),
    (NamedKey::F35, Named::F35),
    (NamedKey::CapsLock, Named::CapsLock),
    (NamedKey::ScrollLock, Named::ScrollLock),
    (NamedKey::NumLock, Named::NumLock),
    (NamedKey::PrintScreen, Named::PrintScreen),
    (NamedKey::Pause, Named::Pause),
    (NamedKey::ContextMenu, Named::Menu),
    (NamedKey::MediaPlay, Named::MediaPlay),
    (NamedKey::MediaPause, Named::MediaPause),
    (NamedKey::MediaPlayPause, Named::MediaPlayPause),
    (NamedKey::MediaStop, Named::MediaStop),
    (NamedKey::MediaFastForward, Named::MediaForward),
    (NamedKey::MediaRewind, Named::MediaRewind),
    (NamedKey::MediaRecord, Named::MediaRecord),
    (NamedKey::MediaTrackNext, Named::MediaNext),
    (NamedKey::MediaTrackPrevious, Named::MediaPrevious),
    (NamedKey::AudioVolumeDown, Named::VolumeDown),
    (NamedKey::AudioVolumeUp, Named::VolumeUp),
    (NamedKey::AudioVolumeMute, Named::VolumeMute),
];

/// What each place gives on a US keyboard, so that Ctrl+C works on a layout
/// that has no C.
const US: &[(KeyCode, char)] = &[
    (KeyCode::KeyA, 'a'),
    (KeyCode::KeyB, 'b'),
    (KeyCode::KeyC, 'c'),
    (KeyCode::KeyD, 'd'),
    (KeyCode::KeyE, 'e'),
    (KeyCode::KeyF, 'f'),
    (KeyCode::KeyG, 'g'),
    (KeyCode::KeyH, 'h'),
    (KeyCode::KeyI, 'i'),
    (KeyCode::KeyJ, 'j'),
    (KeyCode::KeyK, 'k'),
    (KeyCode::KeyL, 'l'),
    (KeyCode::KeyM, 'm'),
    (KeyCode::KeyN, 'n'),
    (KeyCode::KeyO, 'o'),
    (KeyCode::KeyP, 'p'),
    (KeyCode::KeyQ, 'q'),
    (KeyCode::KeyR, 'r'),
    (KeyCode::KeyS, 's'),
    (KeyCode::KeyT, 't'),
    (KeyCode::KeyU, 'u'),
    (KeyCode::KeyV, 'v'),
    (KeyCode::KeyW, 'w'),
    (KeyCode::KeyX, 'x'),
    (KeyCode::KeyY, 'y'),
    (KeyCode::KeyZ, 'z'),
    (KeyCode::Digit0, '0'),
    (KeyCode::Digit1, '1'),
    (KeyCode::Digit2, '2'),
    (KeyCode::Digit3, '3'),
    (KeyCode::Digit4, '4'),
    (KeyCode::Digit5, '5'),
    (KeyCode::Digit6, '6'),
    (KeyCode::Digit7, '7'),
    (KeyCode::Digit8, '8'),
    (KeyCode::Digit9, '9'),
    (KeyCode::Minus, '-'),
    (KeyCode::Equal, '='),
    (KeyCode::BracketLeft, '['),
    (KeyCode::BracketRight, ']'),
    (KeyCode::Backslash, '\\'),
    (KeyCode::Semicolon, ';'),
    (KeyCode::Quote, '\''),
    (KeyCode::Backquote, '`'),
    (KeyCode::Comma, ','),
    (KeyCode::Period, '.'),
    (KeyCode::Slash, '/'),
];

/// The buttons of a mouse that can be bound, and a notch of its wheel. The left one is what
/// text is selected with.
const BUTTONS: &[(Button, &str)] = &[
    (Button::Right, "mouse_right"),
    (Button::Middle, "mouse_middle"),
    (Button::Back, "mouse_back"),
    (Button::Forward, "mouse_forward"),
    (Button::Tenth, "mouse_tenth"),
    (Button::Eleventh, "mouse_eleventh"),
    (Button::WheelUp, "wheel_up"),
    (Button::WheelDown, "wheel_down"),
];

/// A key or a button of the mouse with the modifiers held, as written in a binding:
/// `ctrl+shift+c`, `mouse_right`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    mods: Mods,
    on: On,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum On {
    Key(Key),
    Button(Button),
}

impl Chord {
    pub fn new(mods: Mods, key: Key) -> Self {
        let key = match key {
            Key::Char(c) | Key::Keypad(c) => Key::Char(c.to_lowercase().next().unwrap_or(c)),
            key => key.usual(),
        };
        Self { mods, on: On::Key(key) }
    }

    pub fn button(mods: Mods, button: Button) -> Self {
        Self { mods, on: On::Button(button) }
    }

    /// None for a button of the mouse.
    pub fn key(self) -> Option<Key> {
        if let On::Key(key) = self.on { Some(key) } else { None }
    }

    /// The name of the button that it is.
    fn button_name(self) -> Option<&'static str> {
        BUTTONS.iter().find(|b| On::Button(b.0) == self.on).map(|b| b.1)
    }

    pub fn mods(self) -> Mods {
        self.mods
    }

    /// As it stands in a binding, which [`Self::parse`] reads.
    pub fn written(self) -> String {
        let names = [(Mods::CTRL, "ctrl+"), (Mods::ALT, "alt+"), (Mods::SHIFT, "shift+"), (Mods::SUPER, "super+")];
        let mods: String = names.iter().filter(|(m, _)| self.mods.has(*m)).map(|n| n.1).collect();
        match self.on {
            On::Key(Key::Char(' ')) => mods + "space",
            On::Key(Key::Char(c) | Key::Keypad(c)) => format!("{mods}{c}"),
            On::Key(Key::Named(named)) => mods + named.name(),
            On::Button(_) => mods + self.button_name().unwrap_or_default(),
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut mods = Mods::default();
        let mut rest = text;
        while let Some((word, more)) = rest.split_once('+').filter(|(word, more)| !word.is_empty() && !more.is_empty()) {
            mods = mods.with(match word {
                "ctrl" => Mods::CTRL,
                "shift" => Mods::SHIFT,
                "alt" => Mods::ALT,
                "super" => Mods::SUPER,
                _ => return None,
            });
            rest = more;
        }
        if let Some((button, _)) = BUTTONS.iter().find(|b| b.1 == rest) {
            return Some(Self::button(mods, *button));
        }
        let mut chars = rest.chars();
        let key = match (chars.next(), chars.next()) {
            (Some(c), None) => Key::Char(c),
            _ if rest == "space" => Key::Char(' '),
            _ => Key::Named(Named::find(rest)?),
        };
        Some(Self::new(mods, key))
    }
}

/// As it is printed on keyboards.
impl std::fmt::Display for Chord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const MAC: bool = cfg!(target_os = "macos");
        let names = if MAC { [(Mods::CTRL, "⌃"), (Mods::ALT, "⌥"), (Mods::SHIFT, "⇧"), (Mods::SUPER, "⌘")] } else { [(Mods::CTRL, "Ctrl+"), (Mods::ALT, "Alt+"), (Mods::SHIFT, "Shift+"), (Mods::SUPER, "Super+")] };
        names.iter().filter(|(m, _)| self.mods.has(*m)).try_for_each(|(_, name)| f.write_str(name))?;
        let name = match self.on {
            On::Key(Key::Char(' ')) => return f.write_str("Space"),
            On::Key(Key::Char(c) | Key::Keypad(c)) => return write!(f, "{}", c.to_uppercase()),
            On::Key(Key::Named(Named::Left)) => return f.write_str("←"),
            On::Key(Key::Named(Named::Right)) => return f.write_str("→"),
            On::Key(Key::Named(Named::Up)) => return f.write_str("↑"),
            On::Key(Key::Named(Named::Down)) => return f.write_str("↓"),
            On::Key(Key::Named(named)) => named.name(),
            On::Button(_) => self.button_name().unwrap_or_default(),
        };
        name.split('_').try_for_each(|word| {
            let (first, rest) = word.split_at(1);
            write!(f, "{}{rest}", first.to_uppercase())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn chords_are_shown_as_keyboards_print_them() {
        let shown = |keys| Chord::parse(keys).unwrap().to_string();
        assert_eq!([shown("ctrl+shift+c"), shown("alt+page_up"), shown("f11"), shown("ctrl+alt+left"), shown("ctrl++")], ["Ctrl+Shift+C", "Alt+PageUp", "F11", "Ctrl+Alt+←", "Ctrl++"]);
    }

    #[test]
    fn option_types_or_is_alt_as_it_is_set() {
        let made = |keys, state: ModifiersState, plain, text| Ways { option: Some(keys), ctrl_alt: None }.made(&state.into(), Some(plain), text);
        let (option, shift) = (ModifiersState::ALT, ModifiersState::SHIFT);
        let typed = Made::Text(Mods::ALT);
        assert_eq!([made(OptionKeys::None, option, 'l', "@"), made(OptionKeys::None, option | shift, '7', "\\")], [typed, Made::Text(Mods::ALT)]);
        assert_eq!(["l", "@"].map(|text| made(OptionKeys::Both, option, 'l', text)), [Made::Command, Made::Command]);
        // Where it changes nothing, it is of use as Alt.
        assert_eq!([made(OptionKeys::None, option, 'l', "l"), made(OptionKeys::None, option | shift, 'l', "L")], [Made::Usual, Made::Usual]);
        // With Ctrl or Command it is part of a chord, whatever text there would be.
        for more in [ModifiersState::CONTROL, ModifiersState::SUPER] {
            assert_eq!(made(OptionKeys::None, option | more, 'l', "@"), Made::Usual);
        }
        // No other system has such a key.
        assert_eq!(Ways::default().made(&option.into(), Some('l'), "@"), Made::Usual);
    }

    #[test]
    fn option_is_free_on_a_layout_that_types_all_without_it() {
        let ascii: Vec<char> = ('!'..='~').collect();
        let free = |name: &str, language| needs_no_option(&format!("com.apple.keylayout.{name}"), language, &ascii);
        assert_eq!([free("US", "en"), free("ABC", "en"), free("Dvorak", "en")], [true; 3]);
        // Polish letters are typed with it, and so are accents on these.
        assert_eq!([free("PolishPro", "pl"), free("USExtended", "en"), free("Irish", "en"), free("UnicodeHexInput", "")], [false; 4]);
        let british: Vec<char> = ascii.into_iter().filter(|c| *c != '#').collect();
        assert!(!needs_no_option("com.apple.keylayout.British", "en", &british));
    }

    #[test]
    fn one_side_is_not_taken_for_the_other() {
        let held = Modifiers::from(ModifiersState::ALT);
        // Which of them it is, no program that presses keys for others has to say.
        assert_eq!([OptionKeys::None, OptionKeys::Left, OptionKeys::Right, OptionKeys::Both].map(|k| k.is_alt(&held)), [false, false, false, true]);
        let settled = |keys: OptionKeys, free| keys.settled(|| free);
        assert_eq!([settled(OptionKeys::Layout, true), settled(OptionKeys::Layout, false), settled(OptionKeys::Left, true)], [OptionKeys::Both, OptionKeys::None, OptionKeys::Left]);
    }

    #[test]
    fn ctrl_and_alt_type_nothing_unless_they_are_to_be_altgr() {
        let chord = ModifiersState::CONTROL | ModifiersState::ALT;
        let made = |ctrl_alt, state: ModifiersState, text| Ways { option: None, ctrl_alt }.made(&state.into(), Some('q'), text);
        assert_eq!([made(Some(false), chord, "@"), made(Some(true), chord, "@")], [Made::Command, Made::Text(Mods::CTRL.with(Mods::ALT))]);
        // Nothing to type, as on a US layout.
        assert_eq!([made(Some(false), chord, ""), made(Some(true), chord, "")], [Made::Usual, Made::Usual]);
        // AltGr itself comes without either of the two.
        assert_eq!(made(Some(false), ModifiersState::empty(), "@"), Made::Usual);
        assert_eq!(made(Some(false), ModifiersState::ALT, "q"), Made::Usual);
    }

    #[test]
    fn ctrl_and_alt_are_a_chord_on_keys_without_a_sign_too() {
        let both = ModifiersState::CONTROL | ModifiersState::ALT;
        let nothing = Logical::Unidentified(winit::keyboard::NativeKey::Unidentified);
        let accent = Logical::Dead(Some('~'));
        let is = |altgr, state, logical| Ways { ctrl_alt: Some(altgr), ..Ways::default() }.chord_without_sign(state, logical);
        assert_eq!([is(false, both, &nothing), is(false, both, &accent)], [true, true]);
        assert_eq!([is(true, both, &nothing), is(true, both, &accent)], [true, false], "as AltGr it begins the accent");
        // AltGr itself comes without modifiers.
        assert_eq!([is(false, ModifiersState::empty(), &nothing), is(false, ModifiersState::ALT, &accent)], [false, false]);
    }

    #[test]
    fn a_program_sees_no_modifier_that_went_into_the_text_but_a_shortcut_does() {
        let typed = Pressed { spent: Mods::ALT, text: "@".into(), ..Pressed::parse("alt+l").unwrap() };
        assert_eq!((typed.event().mods, typed.event().text), (Mods::default(), "@"));
        assert_eq!(typed.chords().collect::<Vec<_>>(), [Chord::parse("alt+l").unwrap()]);
        let terminal = |asks: &str| {
            let mut t = ori_vt::Terminal::new(ori_vt::grid::Size { rows: 4, columns: 20 }, 0);
            t.advance(asks.as_bytes());
            ori_vt::input::key(&t, &typed.event())
        };
        // Vim asks by the second, and fish and helix by the third.
        for asks in ["", "\x1b[>4;2m", "\x1b[>4;3m", "\x1b[>1u", "\x1b[>7u"] {
            let got = String::from_utf8(terminal(asks)).unwrap();
            assert!(got == "@" || got == "\x1b[27;1;64~", "{asks:?} gives {got:?}");
        }
        assert_eq!(terminal("\x1b[>25u"), b"\x1b[108;;64u");
    }

    #[test]
    fn shortcuts_work_on_layouts_with_other_letters() {
        let pressed = |c, base| Pressed { base: Some(base), ..Pressed { key: Key::Char(c), ..Pressed::parse("ctrl+shift+x").unwrap() } };
        let chords = |p: Pressed| p.chords().collect::<Vec<_>>();
        let chord = |keys| Chord::parse(keys).unwrap();
        assert_eq!(chords(pressed('е', 't')), [chord("ctrl+shift+е"), chord("ctrl+shift+t")]);
        assert_eq!(chords(pressed('é', '2')), [chord("ctrl+shift+é")]);
        // Where Z and Y change places, the letter counts.
        assert_eq!(chords(pressed('z', 'y')), [chord("ctrl+shift+z")]);
        assert!(chords(Pressed { kind: Kind::Release, ..pressed('е', 't') }).is_empty());
    }

    #[test]
    fn buttons_of_the_mouse_are_written_like_keys() {
        for (button, name) in BUTTONS {
            let chord = Chord::parse(&format!("ctrl+{name}")).unwrap();
            assert_eq!((chord, chord.written(), chord.key()), (Chord::button(Mods::CTRL, *button), format!("ctrl+{name}"), None));
        }
        assert!(Chord::parse("mouse_left").is_none() && Pressed::parse("mouse_right").is_none());
        #[cfg(not(target_os = "macos"))]
        assert_eq!(Chord::parse("ctrl+mouse_right").unwrap().to_string(), "Ctrl+MouseRight");
    }

    #[test]
    fn chords_read_as_they_are_written() {
        let chord = |mods, key| Some(Chord::new(mods, key));
        assert_eq!(Chord::parse("ctrl+shift+c"), chord(Mods::CTRL.with(Mods::SHIFT), Key::Char('C')));
        assert_eq!(Chord::parse("ctrl++"), chord(Mods::CTRL, Key::Char('+')));
        assert_eq!(Chord::parse("shift+page_up"), chord(Mods::SHIFT, Key::Named(Named::PageUp)));
        assert_eq!((Chord::parse("hyper+x"), Chord::parse("ctrl+nothing"), Chord::parse("")), (None, None, None));
    }
}
