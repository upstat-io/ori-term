//! What can happen at the keyboard and the mouse, and what programs ask to hear of it. It says
//! nothing of a terminal, which knows these as well.

use std::io::Write;

/// One bit for each, as the kitty keyboard protocol has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods(pub u16);

impl Mods {
    pub const SHIFT: Self = Self(1);
    pub const ALT: Self = Self(2);
    pub const CTRL: Self = Self(4);
    pub const SUPER: Self = Self(8);
    pub const HYPER: Self = Self(16);
    pub const META: Self = Self(32);
    /// Caps Lock and Num Lock, while they are on.
    pub const LOCKS: Self = Self(64 | 128);

    pub const fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Press,
    Repeat,
    Release,
}

macro_rules! named {
    ($($name:ident $word:literal $code:literal $last:literal;)*) => {
        /// Keys that are not characters.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Named { $($name),* }

        impl Named {
            /// Each key with its name for scripts, and its number and final
            /// character in an escape sequence.
            pub const ALL: &[(Named, &str, u32, char)] = &[$((Named::$name, $word, $code, $last)),*];
        }
    };
}

named! {
    Escape "escape" 27 'u';
    Enter "enter" 13 'u';
    Tab "tab" 9 'u';
    Backspace "backspace" 127 'u';
    Insert "insert" 2 '~';
    Delete "delete" 3 '~';
    Left "left" 1 'D';
    Right "right" 1 'C';
    Up "up" 1 'A';
    Down "down" 1 'B';
    PageUp "page_up" 5 '~';
    PageDown "page_down" 6 '~';
    Home "home" 1 'H';
    End "end" 1 'F';
    F1 "f1" 1 'P';
    F2 "f2" 1 'Q';
    F3 "f3" 13 '~';
    F4 "f4" 1 'S';
    F5 "f5" 15 '~';
    F6 "f6" 17 '~';
    F7 "f7" 18 '~';
    F8 "f8" 19 '~';
    F9 "f9" 20 '~';
    F10 "f10" 21 '~';
    F11 "f11" 23 '~';
    F12 "f12" 24 '~';
    F13 "f13" 57376 'u';
    F14 "f14" 57377 'u';
    F15 "f15" 57378 'u';
    F16 "f16" 57379 'u';
    F17 "f17" 57380 'u';
    F18 "f18" 57381 'u';
    F19 "f19" 57382 'u';
    F20 "f20" 57383 'u';
    F21 "f21" 57384 'u';
    F22 "f22" 57385 'u';
    F23 "f23" 57386 'u';
    F24 "f24" 57387 'u';
    F25 "f25" 57388 'u';
    F26 "f26" 57389 'u';
    F27 "f27" 57390 'u';
    F28 "f28" 57391 'u';
    F29 "f29" 57392 'u';
    F30 "f30" 57393 'u';
    F31 "f31" 57394 'u';
    F32 "f32" 57395 'u';
    F33 "f33" 57396 'u';
    F34 "f34" 57397 'u';
    F35 "f35" 57398 'u';
    CapsLock "caps_lock" 57358 'u';
    ScrollLock "scroll_lock" 57359 'u';
    NumLock "num_lock" 57360 'u';
    PrintScreen "print_screen" 57361 'u';
    Pause "pause" 57362 'u';
    Menu "menu" 57363 'u';
    KeypadEnter "keypad_enter" 57414 'u';
    KeypadLeft "keypad_left" 57417 'u';
    KeypadRight "keypad_right" 57418 'u';
    KeypadUp "keypad_up" 57419 'u';
    KeypadDown "keypad_down" 57420 'u';
    KeypadPageUp "keypad_page_up" 57421 'u';
    KeypadPageDown "keypad_page_down" 57422 'u';
    KeypadHome "keypad_home" 57423 'u';
    KeypadEnd "keypad_end" 57424 'u';
    KeypadInsert "keypad_insert" 57425 'u';
    KeypadDelete "keypad_delete" 57426 'u';
    KeypadBegin "keypad_begin" 1 'E';
    MediaPlay "media_play" 57428 'u';
    MediaPause "media_pause" 57429 'u';
    MediaPlayPause "media_play_pause" 57430 'u';
    MediaReverse "media_reverse" 57431 'u';
    MediaStop "media_stop" 57432 'u';
    MediaForward "media_forward" 57433 'u';
    MediaRewind "media_rewind" 57434 'u';
    MediaNext "media_next" 57435 'u';
    MediaPrevious "media_previous" 57436 'u';
    MediaRecord "media_record" 57437 'u';
    VolumeDown "volume_down" 57438 'u';
    VolumeUp "volume_up" 57439 'u';
    VolumeMute "volume_mute" 57440 'u';
    LeftShift "left_shift" 57441 'u';
    LeftControl "left_control" 57442 'u';
    LeftAlt "left_alt" 57443 'u';
    LeftSuper "left_super" 57444 'u';
    LeftHyper "left_hyper" 57445 'u';
    LeftMeta "left_meta" 57446 'u';
    RightShift "right_shift" 57447 'u';
    RightControl "right_control" 57448 'u';
    RightAlt "right_alt" 57449 'u';
    RightSuper "right_super" 57450 'u';
    RightHyper "right_hyper" 57451 'u';
    RightMeta "right_meta" 57452 'u';
    Level3Shift "level3_shift" 57453 'u';
    Level5Shift "level5_shift" 57454 'u';
}

/// Keys that a keyboard has twice: on the keypad, and elsewhere.
const TWICE: [(Named, Named); 11] = [
    (Named::KeypadEnter, Named::Enter),
    (Named::KeypadLeft, Named::Left),
    (Named::KeypadRight, Named::Right),
    (Named::KeypadUp, Named::Up),
    (Named::KeypadDown, Named::Down),
    (Named::KeypadPageUp, Named::PageUp),
    (Named::KeypadPageDown, Named::PageDown),
    (Named::KeypadHome, Named::Home),
    (Named::KeypadEnd, Named::End),
    (Named::KeypadInsert, Named::Insert),
    (Named::KeypadDelete, Named::Delete),
];

impl Named {
    /// The key of this name that is not on the keypad.
    pub fn usual(self) -> Self {
        TWICE.iter().find(|k| k.0 == self).map_or(self, |k| k.1)
    }

    /// The key of this name on the keypad, if it has one.
    pub fn on_keypad(self) -> Self {
        TWICE.iter().find(|k| k.1 == self).map_or(self, |k| k.0)
    }

    pub fn find(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|k| k.1 == name).map(|k| k.0)
    }

    /// The word it is written with, as in `page_up`.
    pub fn name(self) -> &'static str {
        Self::ALL[self as usize].1
    }

    pub(super) fn sequence(self) -> (u32, char) {
        let entry = Self::ALL[self as usize];
        (entry.2, entry.3)
    }

    /// What it adds to the keys pressed with it.
    pub fn modifies(self) -> Mods {
        match self {
            Self::LeftShift | Self::RightShift => Mods::SHIFT,
            Self::LeftControl | Self::RightControl => Mods::CTRL,
            Self::LeftAlt | Self::RightAlt => Mods::ALT,
            Self::LeftSuper | Self::RightSuper => Mods::SUPER,
            Self::LeftHyper | Self::RightHyper => Mods::HYPER,
            Self::LeftMeta | Self::RightMeta => Mods::META,
            _ => Mods::default(),
        }
    }

    pub fn is_modifier(self) -> bool {
        (57441..=57454).contains(&self.sequence().0) || matches!(self, Self::CapsLock | Self::NumLock | Self::ScrollLock)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// The character the key gives without modifiers.
    Char(char),
    /// The same, on the numeric keypad.
    Keypad(char),
    Named(Named),
}

impl Key {
    /// The same key as if there were no keypad.
    pub fn usual(self) -> Self {
        match self {
            Self::Keypad(c) => Self::Char(c),
            Self::Named(named) => Self::Named(named.usual()),
            key => key,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyEvent<'a> {
    pub key: Key,
    pub mods: Mods,
    pub kind: Kind,
    /// What the key types here, modifiers included, without control characters.
    pub text: &'a str,
    /// The character it gives with shift.
    pub shifted: Option<char>,
    /// The character at this place on a US keyboard, if another.
    pub base: Option<char>,
    /// Whether a program that asks for it gets the codes of a DEC keypad instead of the
    /// characters printed on the keys. Most that ask do not know them.
    pub codes: bool,
}

impl KeyEvent<'_> {
    /// Whether it does nothing by itself: a modifier, or a key that comes up.
    pub fn is_quiet(&self) -> bool {
        self.kind == Kind::Release || matches!(self.key, Key::Named(named) if named.is_modifier())
    }

    pub fn new(key: Key, mods: Mods) -> Self {
        Self { key, mods, kind: Kind::Press, text: "", shifted: None, base: None, codes: false }
    }
}

/// What a program asked for by the older way to tell more keys apart, that of xterm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OtherKeys {
    /// From 0, none, to 3, all keys with or without modifiers.
    pub level: u8,
    /// A modifier among these is left out where it is the only one.
    pub except: Mods,
    /// Written as `CSI code ; mods u`.
    pub short: bool,
}

impl OtherKeys {
    /// Whether a key that has a character of its own is told as a sequence.
    pub(super) fn tells(self, named: Named, mods: Mods) -> bool {
        let more = |usual: Mods| mods.without(usual) != Mods::default();
        match (self.level, named) {
            (0, _) | (1, Named::Backspace) => false,
            (1 | 2, Named::Tab) => more(Mods::SHIFT),
            (1, Named::Escape) => more(Mods::SHIFT.with(Mods::CTRL)),
            (2, Named::Backspace) => more(Mods::CTRL),
            (1 | 2, _) => more(Mods::default()),
            _ => true,
        }
    }

    /// The same for one that types `typed`, of which Ctrl may make `control`.
    pub(super) fn tells_typed(self, typed: char, control: Option<u8>, mods: Mods) -> bool {
        let (ctrl, shift, alt) = (mods.has(Mods::CTRL), mods.has(Mods::SHIFT), mods.has(Mods::ALT));
        match self.level {
            0 => false,
            // Ctrl+Shift with a letter is not what Ctrl alone makes of it.
            1 => ctrl && (control.is_none() || shift && !alt && ('@'..='~').contains(&typed)),
            // What Shift makes of a key is text, and stays so: a program that takes it for
            // something else cannot be typed in.
            2 => mods.without(Mods::SHIFT) != Mods::default(),
            _ => true,
        }
    }

    pub(super) fn write(self, code: u32, mods: Mods, out: &mut Vec<u8>) {
        let mods = mods.0 + 1;
        let _ = if self.short { write!(out, "\x1b[{code};{mods}u") } else { write!(out, "\x1b[27;{mods};{code}~") };
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
    Back,
    Forward,
    /// The two after those, which have no names.
    Tenth,
    Eleventh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mouse {
    Press(Button),
    Release(Button),
    /// Movement, with the button held during it.
    Move(Option<Button>),
    /// It left the text, from the place that is given with it.
    Leave,
}

/// Zero-based places of the pointer, in cells and in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Spot {
    pub column: usize,
    pub row: usize,
    pub x: usize,
    pub y: usize,
}
