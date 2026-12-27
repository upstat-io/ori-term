//! Terminal modes, declared once: setting, resetting, querying and saving all
//! read this table.

macro_rules! modes {
    ($($name:ident = $space:ident $number:literal $(default $on:literal)? $(in $group:ident)?;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Mode { $($name),* }

        impl Mode {
            pub const ALL: &[(Mode, Space, u16, bool)] = &[$((Mode::$name, Space::$space, $number, false $(|| $on)?)),*];
        }

        const GROUPS: &[(Mode, Group)] = &[$($((Mode::$name, Group::$group),)?)*];
    };
}

/// `CSI h` and `CSI ? h` each count their modes from the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    Ansi,
    Dec,
}

/// What modes have in common beyond how they are set.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    /// The soft reset puts them back to what they are at first.
    Soft,
    /// What of the mouse is reported. They replace one another.
    Tracking,
    /// How that is written. So do these.
    Encoding,
}

modes! {
    Insert = Ansi 4 in Soft;
    // Text is put in order here. Without it, the program has done that.
    Arranged = Ansi 8 default true;
    LineFeedNewLine = Ansi 20;
    CursorKeys = Dec 1 in Soft;
    Columns132 = Dec 3;
    ReverseScreen = Dec 5;
    Origin = Dec 6 in Soft;
    AutoWrap = Dec 7 default true in Soft;
    AutoRepeat = Dec 8 default true;
    MouseX10 = Dec 9 in Tracking;
    CursorBlink = Dec 12;
    CursorVisible = Dec 25 default true in Soft;
    AllowColumns132 = Dec 40;
    // National sets take the place of ASCII where they are designated.
    NationalSets = Dec 42 in Soft;
    ReverseWrap = Dec 45;
    KeypadApplication = Dec 66 in Soft;
    BackarrowSendsBackspace = Dec 67;
    LeftRightMargins = Dec 69 in Soft;
    // Sixel pictures start at the top left, and nothing scrolls for them.
    SixelDisplay = Dec 80;
    // A change of width leaves the text there.
    KeepScreen = Dec 95;
    // Erased cells take the usual background, not the current one.
    PlainErase = Dec 117;
    MouseNormal = Dec 1000 in Tracking;
    MouseButton = Dec 1002 in Tracking;
    MouseAny = Dec 1003 in Tracking;
    FocusEvents = Dec 1004;
    MouseUtf8 = Dec 1005 in Encoding;
    MouseSgr = Dec 1006 in Encoding;
    AlternateScroll = Dec 1007 default true;
    MouseUrxvt = Dec 1015 in Encoding;
    MouseSgrPixels = Dec 1016 in Encoding;
    DeleteSendsDel = Dec 1037;
    // A bell asks for attention. On, as it always did so before programs could choose.
    BellAttention = Dec 1042 default true;
    // Left and right change places where a paragraph runs from right to left.
    ArrowsTurn = Dec 1243 default true;
    // Frame lines are mirrored there.
    FramesTurn = Dec 2500;
    // The first letter that has a direction gives it to its paragraph.
    DirectionGuessed = Dec 2501;
    // Reverse wrap that also crosses into lines that did not wrap.
    ReverseWrapAnywhere = Dec 1045;
    AllowAlternate = Dec 1046 default true;
    // Each Sixel picture begins with the usual colours, not with those of the last.
    PrivateColors = Dec 1070 default true;
    BracketedPaste = Dec 2004;
    // For readline, which takes what follows Ctrl+V as it is.
    PasteQuoted = Dec 2005;
    PasteLineFeeds = Dec 2006;
    Synchronized = Dec 2026;
    GraphemeClusters = Dec 2027 default true;
    ColorSchemeReports = Dec 2031;
    VisibilityReports = Dec 2033;
    ResizeReports = Dec 2048;
    // A paste is told of with the kinds of data there are, and the program asks for one.
    PasteKinds = Dec 5522;
    // The cursor ends at the right of a Sixel picture.
    SixelCursorRight = Dec 8452;
    // Keys as records of the Windows console.
    Win32Input = Dec 9001;
}

impl Mode {
    pub fn find(space: Space, number: u16) -> Option<Self> {
        Self::ALL.iter().find(|m| m.1 == space && m.2 == number).map(|m| m.0)
    }

    /// Whether a mode that nobody can change here is always on or always off. `None` for
    /// one that can be changed, and for one that means nothing here.
    pub fn fixed(space: Space, number: u16) -> Option<bool> {
        let (on, off) = match space {
            Space::Ansi => (FIXED_ON.0, FIXED_OFF.0),
            Space::Dec => (FIXED_ON.1, FIXED_OFF.1),
        };
        if on.contains(&number) { Some(true) } else { off.contains(&number).then_some(false) }
    }
}

/// Modes whose set state is how this terminal always is, first those of `CSI h`.
#[rustfmt::skip]
const FIXED_ON: (&[u16], &[u16]) = (
    &[
        6, // Erasing takes protected characters too.
        12, // Nothing typed shows unless the program sends it back.
        21, // Each SGR adds to what is set.
        22, // A zero stands for the default.
    ],
    &[
        2, // Not a VT52.
        60, 61, // The view goes with the cursor, as pages are as large as it.
        1011, // A key brings the view back to the end.
        1020, 1022, // UTF-8, and emoji of two columns.
        1035, // Num Lock is no modifier of a key.
        1036, 1039, // Alt sends an escape first.
    ],
);

/// Those whose reset state is.
#[rustfmt::skip]
const FIXED_OFF: (&[u16], &[u16]) = (
    // Areas are never sent, the keyboard is never locked, controls act, editing moves what
    // follows, places are cells, and a tab stop is for every row.
    &[1, 2, 3, 7, 9, 10, 11, 13, 14, 18],
    &[
        4, // Scrolling at a program's pace.
        10, 30, // No bar of tools, and none to scroll with.
        13, 14, // Nothing but mode 12 has the cursor blink.
        34, 35, 36, 96, // Text from the right, and Hebrew.
        38, // Tektronix.
        41, 44, // A fix for `more`, and a bell near the margin.
        46, // A log would be a file that a program writes.
        49, 50, 57, 59, 90, // Thai, Greek and Katakana.
        68, 73, 81, // Keys as positions, or at a limited rate.
        98, 111, 112, // Windows that fit a page, frames, and a look back.
        114, 115, 116, // Colours in place of underline, blinking and bold.
        1010, 1014, // Output leaves the view where the person put it.
        1021, 1023, // Characters of unclear width take one column.
        1034, // An eighth bit is part of another character in UTF-8.
        1043, // A program must not take the person's focus.
        1050, 1051, 1052, 1053, 1060, 1061, // Keyboards of other terminals.
    ],
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Modes(u128);

// The highest are left for what is told along with them, and three for what is noted here.
// Those are in the lower half with the modes that are tested with them.
const _: () = assert!(Mode::ALL.len() <= 61);

impl Default for Modes {
    fn default() -> Self {
        let mut modes = Self(0);
        for &(mode, _, _, on) in Mode::ALL {
            modes.set(mode, on);
        }
        modes
    }
}

impl Modes {
    /// Not a mode of its own, but saved with them: whether the alternate screen shows.
    const ALTERNATE: u128 = 1 << 127;

    /// What is printed is copied along, lines are given a direction, and one on the screen may
    /// have large letters. All are seldom so
    /// and would be asked for each character or line, so that one test does for them and for
    /// the modes that are asked for there.
    pub(crate) const COPYING: Self = Self(1 << 63);
    pub(crate) const TURNED: Self = Self(1 << 62);
    pub(crate) const LARGE: Self = Self(1 << 61);

    pub(crate) const SOFT: Self = Self::group(Group::Soft);
    pub(crate) const TRACKING: Self = Self::group(Group::Tracking);
    pub(crate) const ENCODING: Self = Self::group(Group::Encoding);

    const fn group(group: Group) -> Self {
        let (mut bits, mut at) = (0, 0);
        while at < GROUPS.len() {
            if GROUPS[at].1 as u8 == group as u8 {
                bits |= 1 << GROUPS[at].0 as u8;
            }
            at += 1;
        }
        Self(bits)
    }

    /// Puts these back to what they are at first.
    pub(crate) fn restore(&mut self, modes: Self) {
        self.0 = self.0 & !modes.0 | Self::default().0 & modes.0;
    }

    pub(crate) const fn and(self, more: Self) -> Self {
        Self(self.0 | more.0)
    }

    /// Those that are not among these.
    pub(crate) const fn others(self) -> Self {
        Self(!self.0)
    }

    /// Those of `which` that are not as they are there.
    pub(crate) fn unlike(self, there: Self, which: Self) -> Self {
        Self((self.0 ^ there.0) & which.0)
    }

    /// The line of the table for each of these.
    pub(crate) fn each(self) -> impl Iterator<Item = &'static (Mode, Space, u16, bool)> {
        let mut left = self.0 & ((1 << Mode::ALL.len()) - 1);
        std::iter::from_fn(move || {
            let mode = Mode::ALL.get(left.trailing_zeros() as usize)?;
            left &= left - 1;
            Some(mode)
        })
    }

    pub(crate) fn note(&mut self, what: Self, on: bool) {
        self.0 = self.0 & !what.0 | if on { what.0 } else { 0 };
    }

    pub(crate) fn alternate(self) -> bool {
        self.0 & Self::ALTERNATE != 0
    }

    pub(crate) fn set_alternate(&mut self, on: bool) {
        self.0 = self.0 & !Self::ALTERNATE | if on { Self::ALTERNATE } else { 0 };
    }

    /// Without what is only noted here.
    pub fn bits(self) -> u128 {
        self.0 & !Self::COPYING.0 & !Self::TURNED.0 & !Self::LARGE.0
    }

    pub(crate) fn plain(self) -> Self {
        Self(self.bits())
    }

    pub fn get(self, mode: Mode) -> bool {
        self.0 >> mode as u8 & 1 == 1
    }

    /// Whether one of these is set, with a single test for all of them.
    pub(crate) const fn any(self, modes: Self) -> bool {
        self.0 & modes.0 != 0
    }

    pub(crate) const fn of(modes: &[Mode]) -> Self {
        let (mut bits, mut at) = (0, 0);
        while at < modes.len() {
            bits |= 1 << modes[at] as u8;
            at += 1;
        }
        Self(bits)
    }

    pub fn set(&mut self, mode: Mode, on: bool) {
        self.0 = self.0 & !(1 << mode as u8) | (on as u128) << mode as u8;
    }
}
