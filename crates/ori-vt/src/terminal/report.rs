//! Replies to queries.

use super::sixel::{LARGEST, REGISTERS};
use super::{CursorShape, Machine, Terminal};
use crate::cell::Flags;
use crate::palette::Slot;
use crate::parser::Params;
use crate::sgr;

/// What XTGETTCAP answers, by the names of terminfo and termcap. The keys are as the
/// description has them, which is for cursor keys that a program has set to send `ESC O`.
const CAPABILITIES: &[(&str, &str)] = &[
    ("TN name", "xterm-256color"),
    ("Co colors", "256"),
    ("RGB", "8/8/8"),
    ("Tc Su XF", ""),
    ("Smulx", "\x1b[4:%p1%dm"),
    ("Setulc", "\x1b[58:2::%p1%{65536}%/%d:%p1%{256}%/%{255}%&%d:%p1%{255}%&%d%;m"),
    ("Smol", "\x1b[53m"),
    ("Ss", "\x1b[%p1%d q"),
    ("Se", "\x1b[2 q"),
    ("Cs", "\x1b]12;%p1%s\x07"),
    ("Cr", "\x1b]112\x07"),
    ("Sync", "\x1b[?2026%?%p1%{1}%-%tl%eh%;"),
    ("Ms", "\x1b]52;%p1%s;%p2%s\x07"),
    ("BE", "\x1b[?2004h"),
    ("BD", "\x1b[?2004l"),
    ("PS", "\x1b[200~"),
    ("PE", "\x1b[201~"),
    ("kxIN", "\x1b[I"),
    ("kxOUT", "\x1b[O"),
    ("E3", "\x1b[3J"),
    ("tsl", "\x1b]2;"),
    ("fsl", "\x07"),
    ("dsl", "\x1b]2;\x07"),
    ("kcuu1 ku", "\x1bOA"),
    ("kcud1 kd", "\x1bOB"),
    ("kcuf1 kr", "\x1bOC"),
    ("kcub1 kl", "\x1bOD"),
    ("khome kh", "\x1bOH"),
    ("kend @7", "\x1bOF"),
    ("kf1 k1", "\x1bOP"),
    ("kf2 k2", "\x1bOQ"),
    ("kf3 k3", "\x1bOR"),
    ("kf4 k4", "\x1bOS"),
    ("kf5 k5", "\x1b[15~"),
    ("kf6 k6", "\x1b[17~"),
    ("kf7 k7", "\x1b[18~"),
    ("kf8 k8", "\x1b[19~"),
    ("kf9 k9", "\x1b[20~"),
    ("kf10 k;", "\x1b[21~"),
    ("kf11 F1", "\x1b[23~"),
    ("kf12 F2", "\x1b[24~"),
    ("kich1 kI", "\x1b[2~"),
    ("kdch1 kD", "\x1b[3~"),
    ("kpp kP", "\x1b[5~"),
    ("knp kN", "\x1b[6~"),
    ("kbs kb", "\x7f"),
    ("kcbt kB", "\x1b[Z"),
    ("kri", "\x1b[1;2A"),
    ("kind", "\x1b[1;2B"),
    ("kRIT %i", "\x1b[1;2C"),
    ("kLFT #4", "\x1b[1;2D"),
    ("kHOM #2", "\x1b[1;2H"),
    ("kEND *7", "\x1b[1;2F"),
    ("kIC #3", "\x1b[2;2~"),
    ("kDC *4", "\x1b[3;2~"),
    ("query-os-name", SYSTEM),
    ("kitty-query-name", "ori-term"),
    ("kitty-query-version", env!("CARGO_PKG_VERSION")),
    ("kitty-query-os_name", std::env::consts::OS),
    ("kitty-query-allow_hyperlinks", "yes"),
];

/// When a program is told of something that the terminal can do.
enum Only {
    Always,
    KeyTexts,
    StatusLines,
}

/// The numbers of DEC for what a program can rely on, in their order: Sixel, erasing what is not
/// protected, characters and texts for keys that it loads, national sets, a status line, technical
/// characters, moving columns, colours, rectangles, a locator, macros and ruled lines. The last is
/// not of DEC and says that text may go to the clipboard. Neovim reads 16 numbers, the class
/// among them, so the sets of single languages, which are there, are not told.
const ATTRIBUTES: &[(u8, Only)] = &[
    (4, Only::Always),
    (6, Only::Always),
    (7, Only::Always),
    (8, Only::KeyTexts),
    (9, Only::Always),
    (11, Only::StatusLines),
    (15, Only::Always),
    (21, Only::Always),
    (22, Only::Always),
    (28, Only::Always),
    (29, Only::Always),
    (32, Only::Always),
    (43, Only::Always),
    (52, Only::Always),
];

/// As `uname` has it.
const SYSTEM: &str = if cfg!(target_os = "macos") {
    "Darwin"
} else if cfg!(windows) {
    "Windows"
} else {
    "Linux"
};

/// How many names one question may have, and how long each may be in its two digits a byte.
/// The answers repeat them.
const MOST_NAMES: usize = 64;
const LONGEST_NAME: usize = 256;

impl Terminal {
    /// Whether what is sent begins with one byte instead of ESC and a letter.
    pub(crate) fn answers_in_single(&self) -> bool {
        self.state.answers_in_single()
    }
}

impl Machine {
    /// In UTF-8 such a byte would be half a character.
    fn answers_in_single(&self) -> bool {
        self.single && self.eight_bit
    }

    pub(super) fn reply(&mut self, bytes: impl AsRef<[u8]>) {
        if self.answers_in_single() {
            return self.reply_in_single(bytes.as_ref());
        }
        self.replies.extend_from_slice(bytes.as_ref());
    }

    /// Has each control of ESC and a letter be the one byte that stands for it.
    #[cold]
    fn reply_in_single(&mut self, mut bytes: &[u8]) {
        while let Some((&first, rest)) = bytes.split_first() {
            bytes = rest;
            match rest.first() {
                Some(letter @ 0x40..=0x5f) if first == 0x1b => {
                    self.replies.push(letter + 0x40);
                    bytes = &rest[1..];
                }
                _ => self.replies.push(first),
            }
        }
    }

    /// What the terminal can do, for DA1 and for DECID, which asked the same before it. What
    /// the owner does not let programs do is not told either.
    pub(super) fn report_attributes(&mut self) {
        let mut out = String::from("\x1b[?62");
        for (number, only) in ATTRIBUTES {
            let there = match only {
                Only::Always => true,
                Only::KeyTexts => self.takes_key_texts,
                Only::StatusLines => self.takes_status_lines,
            };
            if there {
                out.push_str(&format!(";{number}"));
            }
        }
        out.push('c');
        self.reply(out);
    }

    /// DECREPTPARM, of a line that there is not: no parity, eight bits, and the fastest there was.
    pub(super) fn report_line(&mut self, asked: u16) {
        self.reply(format!("\x1b[{};1;1;128;128;1;0x", asked + 2));
    }

    pub(super) fn report_cursor(&mut self, prefix: &str) {
        let point = self.relative_cursor();
        let page = if prefix.is_empty() { String::new() } else { format!(";{}", self.page() + 1) };
        self.reply(format!("\x1b[{prefix}{};{}{page}R", point.row + 1, point.column + 1));
    }

    pub(super) fn report_color_scheme(&mut self) {
        let scheme = if self.palette.is_dark() { 1 } else { 2 };
        self.reply(format!("\x1b[?997;{scheme}n"));
    }

    pub(super) fn report_size(&mut self) {
        let size = self.size();
        let (width, height) = (size.columns * self.cell.0 as usize, size.rows * self.cell.1 as usize);
        self.reply(format!("\x1b[48;{};{};{height};{width}t", size.rows, size.columns));
    }

    /// XTSMGRAPHICS: how many colours a Sixel picture may use, and how large it may be.
    /// Programs cannot change either, and are told so, or what holds if that does for them.
    pub(super) fn report_graphics(&mut self, p: &Params) {
        let (item, action) = (p.get(0, 0), p.get(1, 0));
        let size = self.size();
        let (width, height) = (size.columns as u32 * self.cell.0 as u32, size.rows as u32 * self.cell.1 as u32);
        let answer = match (item, action) {
            // More than there are cannot be had, and fewer make no difference.
            (1, 3) if !(1..=REGISTERS).contains(&p.get(2, 0).into()) => "3".into(),
            (1, 1..=4) => format!("0;{REGISTERS}"),
            // The size goes with the window.
            (2, 3) => "3".into(),
            (2, 1 | 2) if width > 0 && height > 0 => format!("0;{};{}", width.min(LARGEST), height.min(LARGEST)),
            (2, 1..=4) => format!("0;{LARGEST};{LARGEST}"),
            (1 | 2, _) => "2".into(),
            _ => "1".into(),
        };
        self.reply(format!("\x1b[?{item};{answer}S"));
    }

    /// DECRQUPSS
    pub(super) fn report_preferred(&mut self) {
        let set = self.preferred;
        self.reply(format!("\x1bP{}!u{}\x1b\\", set.is_wide() as u8, set.ends()));
    }

    /// DECRQSS
    pub(super) fn report_setting(&mut self, name: &[u8]) {
        let value = match name {
            b"m" => format!("{}m", sgr::describe(&self.screen().cursor.pen)),
            b"r" => format!("{};{}r", self.rows.start + 1, self.rows.end),
            b"s" => format!("{};{}s", self.columns.start + 1, self.columns.end),
            b"\"q" => format!("{}\"q", self.screen().cursor.pen.flags.has(Flags::PROTECTED) as u8),
            b"\"p" => format!("{};{}\"p", self.level, !self.single as u8),
            b"$}" => format!("{}$}}", self.writes_status() as u8),
            b"$~" => format!("{}$~", if self.has_status_line() { 2 } else { 0 }),
            b"t" | b"*|" => format!("{}{}", self.view().grid.size().rows, String::from_utf8_lossy(name)),
            b"$|" => format!("{}$|", self.size().columns),
            b" q" => {
                let steady = !self.cursor_blinks() as u8;
                let shape = match self.cursor_shape.unwrap_or(self.usual.shape) {
                    CursorShape::Block => 1,
                    CursorShape::Underline => 3,
                    CursorShape::Bar => 5,
                };
                format!("{} q", shape + steady)
            }
            b"*x" => format!("{}*x", 1 + self.exact as u8),
            _ => match self.key_setting(name) {
                Some(value) => value,
                None => return self.reply("\x1bP0$r\x1b\\"),
            },
        };
        self.reply(format!("\x1bP1$r{value}\x1b\\"));
    }

    fn key_setting(&self, name: &[u8]) -> Option<String> {
        match name {
            [b'>', option @ b'0'..=b'9', b'm'] => self.key_option((option - b'0').into()),
            [b'>', option @ b'0'..=b'9', b'f'] => self.key_format((option - b'0').into()),
            _ => None,
        }
    }

    /// XTGETTCAP: hex names in, hex `name=value` out.
    pub(super) fn report_capabilities(&mut self, names: &[u8]) {
        for (encoded, name) in asked(names) {
            let color = |slot| self.palette.get(slot).map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"));
            let value = match &name[..] {
                b"kitty-query-foreground" => color(Slot::Foreground),
                b"kitty-query-background" => color(Slot::Background),
                _ => CAPABILITIES.iter().find(|(names, _)| names.split(' ').any(|n| n.as_bytes() == name)).map(|(_, value)| value.to_string()),
            };
            self.reply(match value.as_deref() {
                Some("") => format!("\x1bP1+r{encoded}\x1b\\"),
                Some(value) => format!("\x1bP1+r{encoded}={}\x1b\\", hex(value.as_bytes())),
                None => format!("\x1bP0+r{encoded}\x1b\\"),
            });
        }
    }

    /// XTGETXRES: there are no such resources here.
    pub(super) fn report_resources(&mut self, names: &[u8]) {
        for (encoded, _) in asked(names) {
            self.reply(format!("\x1bP0+R{encoded}\x1b\\"));
        }
    }
}

/// The names in a question, as they were sent and as they are. Those that are no hex are left
/// out, so that no answer carries anything else.
fn asked(names: &[u8]) -> impl Iterator<Item = (&str, Vec<u8>)> {
    names.split(|&b| b == b';').take(MOST_NAMES).filter(|n| n.len() <= LONGEST_NAME).filter_map(|n| Some((std::str::from_utf8(n).ok()?, unhex(n)?)))
}

fn unhex(text: &[u8]) -> Option<Vec<u8>> {
    if text.is_empty() || !text.len().is_multiple_of(2) {
        return None;
    }
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    text.chunks(2).map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?)).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}
