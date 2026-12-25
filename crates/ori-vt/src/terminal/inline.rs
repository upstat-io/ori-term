//! Pictures as iTerm2 takes them: a whole file, in one sequence or in parts, and how
//! large to show it. Files that are to be saved are for
//! [`super::transfer`].

use super::Machine;
use super::words::{ITERM2, Pairs};
use super::base64::{Fours, Gathered, LONG};
use super::pictures::{Drawn, Place};
use crate::graphics::{Fault, Fixed, Frame, Image, MOST_SIDE};
use crate::picture::{self, MOST_FILE, Opened, Pixels};

/// Longer than what any program says of its file, whose name can be among it.
const MOST_SAID: usize = 8 << 10;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Length {
    Auto,
    Cells(u32),
    Pixels(u32),
    Percent(u32),
}

impl Length {
    fn parse(text: &str) -> Self {
        let digits = text.trim_end_matches(|c: char| !c.is_ascii_digit());
        match (digits.parse().unwrap_or(0), &text[digits.len()..]) {
            (0, _) => Self::Auto,
            (n, "") => Self::Cells(n),
            (n, "px") => Self::Pixels(n),
            (n, "%") => Self::Percent(n.min(100)),
            _ => Self::Auto,
        }
    }

    fn pixels(self, cell: u16, cells: usize) -> Option<f64> {
        match self {
            Self::Auto => None,
            Self::Cells(n) => Some(n as f64 * cell as f64),
            Self::Pixels(n) => Some(n as f64),
            Self::Percent(n) => Some((cells as f64 * cell as f64) * n as f64 / 100.0),
        }
    }
}

/// What a program says of its file.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Told {
    width: Length,
    height: Length,
    keeps_shape: bool,
    shown: bool,
    cursor_stays: bool,
    side: Side,
}

/// Where in the line it stands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Side {
    Left,
    Middle,
    Right,
}

impl Told {
    fn parse(text: &[u8]) -> Self {
        let mut told = Self { width: Length::Auto, height: Length::Auto, keeps_shape: true, shown: false, cursor_stays: false, side: Side::Left };
        for (key, value) in Pairs::new(&String::from_utf8_lossy(text), ';').iter() {
            match key {
                "width" => told.width = Length::parse(value),
                "height" => told.height = Length::parse(value),
                "preserveAspectRatio" => told.keeps_shape = value != "0",
                "inline" => told.shown = value == "1",
                "doNotMoveCursor" => told.cursor_stays = value == "1",
                "align" => told.side = match value {
                    "center" => Side::Middle,
                    "right" => Side::Right,
                    _ => Side::Left,
                },
                _ => {}
            }
        }
        told
    }

    /// The room a picture takes and its own size in there, in pixels. It never reaches
    /// over more columns than are left.
    fn measure(&self, (width, height): (u32, u32), cell: (u16, u16), screen: (usize, usize), left: usize) -> ((u32, u32), (u32, u32)) {
        let (own_width, own_height) = (width as f64, height as f64);
        let asked = (self.width.pixels(cell.0, screen.0), self.height.pixels(cell.1, screen.1));
        let (mut wide, mut high) = match asked {
            (None, None) => (own_width, own_height),
            (Some(wide), None) => (wide, wide * own_height / own_width),
            (None, Some(high)) => (high * own_width / own_height, high),
            (Some(wide), Some(high)) => (wide, high),
        };
        let most = MOST_SIDE as f64;
        let scale = (left as f64 * cell.0 as f64 / wide).min(most / wide).min(most / high).min(1.0);
        (wide, high) = (wide * scale, high * scale);
        let whole = |wide: f64, high: f64| (wide.round().clamp(1.0, most) as u32, high.round().clamp(1.0, most) as u32);
        let fit = (wide / own_width).min(high / own_height);
        let shown = if self.keeps_shape { whole(own_width * fit, own_height * fit) } else { whole(wide, high) };
        (whole(wide, high), shown)
    }
}

/// A file that is on its way.
pub(super) struct File {
    told: Told,
    data: Gathered,
    text: Fours,
}

impl File {
    fn new(told: &[u8]) -> Self {
        let told = Told::parse(told);
        let most = if told.shown { Ok(MOST_FILE) } else { Err(Fault::Unsupported) };
        Self { told, data: Gathered::new(Vec::new(), most), text: Fours::default() }
    }

    fn take(&mut self, text: &[u8]) {
        if self.data.fault().is_none() {
            self.text.take(text, |fours| self.data.take(fours));
        }
    }

    fn finish(mut self, most: usize) -> (Told, Result<Opened, Fault>) {
        self.data.take(&self.text.end());
        (self.told, self.data.finish().and_then(|file| picture::open(&file, most)))
    }
}

impl Machine {
    /// Takes what belongs to a picture, and says whether it did.
    pub(super) fn inline_picture(&mut self, command: &mut Vec<u8>) -> bool {
        let Some(rest) = command.strip_prefix(ITERM2) else { return false };
        if let Some(told) = rest.strip_prefix(b"MultipartFile=") {
            let file = File::new(&told[..told.len().min(MOST_SAID)]);
            if let Some(unfinished) = self.arriving.file.replace(Box::new(file)) {
                self.let_go(unfinished);
            }
        } else if let Some(text) = rest.strip_prefix(b"FilePart=") {
            let start = command.len() - text.len();
            if text.len() < LONG {
                self.arriving.file.iter_mut().for_each(|file| file.take(text));
            } else if let Some(mut file) = self.arriving.file.take() {
                let text = std::mem::take(command);
                let take = move || {
                    file.take(&text[start..]);
                    file
                };
                self.aside(take, |machine, file| machine.arriving.file = Some(file));
            }
        } else if rest == b"FileEnd" {
            if let Some(file) = self.arriving.file.take() {
                let most = self.picture_memory;
                self.aside(move || file.finish(most), Self::show_file);
            }
        } else if let Some(told) = rest.strip_prefix(b"File=") {
            if let Some(unfinished) = self.arriving.file.take() {
                self.let_go(unfinished);
            }
            let Some(end) = told.iter().take(MOST_SAID).position(|b| *b == b':') else { return true };
            let mut file = File::new(&told[..end]);
            if file.data.fault().is_none() {
                let start = command.len() - told.len() + end + 1;
                let text = std::mem::take(command);
                let most = self.picture_memory;
                let read = move || {
                    file.take(&text[start..]);
                    drop(text);
                    file.finish(most)
                };
                self.aside(read, Self::show_file);
            }
        } else {
            return false;
        }
        true
    }

    /// Whatever cannot be read is not shown, as there is nobody to tell.
    fn show_file(&mut self, (told, opened): (Told, Result<Opened, Fault>)) {
        let Ok((Pixels { width, height, data }, film)) = opened else { return };
        let screen = self.size();
        let left = screen.columns - self.cursor().point.column;
        let (size, shown) = told.measure((width, height), self.cell_size(), (screen.columns, screen.rows), left);
        let image = Image::new(0, false, width, height, Frame::new(data));
        let image = Some(match film {
            Some(film) => image.with_film(film),
            None => image,
        });
        let place = if told.cursor_stays { Place::Here } else { Place::Beside };
        // It stands by the whole line, but never on what is in there before it.
        let before = self.cursor().point.column;
        let free = screen.columns - Fixed { size, cell: self.cell_size() }.span().0.min(screen.columns);
        self.cursor().point.column = before.max(match told.side {
            Side::Left => 0,
            Side::Middle => free / 2,
            Side::Right => free,
        });
        self.show_fixed(Drawn { size, shown, image, opaque: false, clear: false }, place);
        if told.cursor_stays {
            self.cursor().point.column = before;
        }
    }
}
