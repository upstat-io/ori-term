//! The kitty graphics protocol: its commands, and the data that comes in parts.
//!
//! Pictures are taken from the stream alone. Files and shared memory are answered
//! with an error, which has programs send the data itself.

use super::{Machine, Terminal};
use super::base64::{Gathered, LONG};
use crate::graphics::{Area, Blend, Colors, Direction, Drawing, Fault, Frame, Graphics, Image, MOST_SIDE, Pace, Placement, Tie, Which, bytes, runs};
use crate::palette::{Palette, Slot};
use crate::picture::{self, MOST_FILE, Pixels};
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

/// Longer than all keys there are, with their values.
const MOST_KEYS: usize = 1024;

/// The keys of a command, each a single letter. Zero is what they all default to.
#[derive(Debug, Clone, Copy)]
struct Command {
    values: [i64; 58],
}

impl Command {
    fn parse(keys: &[u8]) -> Option<Self> {
        let mut command = Self { values: [0; 58] };
        for pair in keys.split(|b| *b == b',').filter(|p| !p.is_empty()) {
            let [key, b'=', value @ ..] = pair else { return None };
            let slot = command.values.get_mut(key.checked_sub(b'A')? as usize).filter(|_| key.is_ascii_alphabetic())?;
            *slot = match (key, value) {
                (b'a' | b't' | b'd' | b'o' | b'e', [letter]) => *letter as i64,
                (b'a' | b't' | b'd' | b'o' | b'e', _) => return None,
                _ => {
                    let number: i64 = std::str::from_utf8(value).ok()?.parse().ok()?;
                    // Only positions among other things may lie below zero.
                    let least = if matches!(key, b'z' | b'H' | b'V') { i32::MIN as i64 } else { 0 };
                    Some(number).filter(|n| (least..=u32::MAX as i64).contains(n))?
                }
            };
        }
        Some(command)
    }

    fn signed(&self, key: u8) -> i64 {
        self.values[(key - b'A') as usize]
    }

    fn get(&self, key: u8) -> u32 {
        self.signed(key) as u32
    }

    fn letter(&self, key: u8, default: u8) -> u8 {
        match self.signed(key) as u8 {
            0 => default,
            letter => letter,
        }
    }

    /// The same, where there is nothing before it, for whoever says in full what it sends.
    fn is_stray(&self) -> bool {
        matches!(self.signed(b'a') as u8, 0 | b'f') && self.continues()
    }

    /// Whether this can only be more of the data before it. One that was left
    /// unfinished must not swallow the next picture.
    fn continues(&self) -> bool {
        matches!(self.letter(b'a', b't'), b't' | b'T' | b'f' | b'q') && b"fsvto".iter().all(|key| self.signed(*key) == 0)
    }

    /// The bytes of each pixel, unless they come in a file.
    fn depth(&self) -> Option<usize> {
        match self.get(b'f') {
            0 => Some(4),
            depth @ (8 | 16 | 24 | 32) => Some(depth as usize / 8),
            _ => None,
        }
    }

    /// Where its data is, unless it comes along.
    fn medium(&self) -> Option<Medium> {
        match self.letter(b't', b'd') {
            b'f' => Some(Medium::File),
            b't' => Some(Medium::Temporary),
            b's' => Some(Medium::Shared),
            _ => None,
        }
    }

    fn is_indexed(&self) -> bool {
        matches!(self.get(b'f'), 8 | 16)
    }

    /// The action, and of its keys those that do something here, with what they were given.
    fn known(&self, files: bool) -> String {
        let sent = "tofsvSON";
        let place = "pxywhXYcrCUzPQHV";
        let action = self.letter(b'e', 0);
        let keys = match action {
            b't' | b'q' => sent.to_string(),
            b'T' => format!("{sent}{place}"),
            b'f' => format!("{sent}xycrzXY"),
            b'p' => place.into(),
            b'd' => "dpxyz".into(),
            b'a' => "svrcz".into(),
            b'c' => "rcxywhXYC".into(),
            _ => return String::new(),
        };
        let mut told = format!(",e={}", action as char);
        for key in keys.bytes() {
            let value = self.signed(key);
            let done = match (action, key) {
                _ if value == 0 => false,
                (b'd', b'd') => b"aincpqrxyzf".contains(&(value as u8).to_ascii_lowercase()),
                (b'a', b's') => value <= 3,
                (_, b't') => value as u8 == b'd' || files && self.medium().is_some(),
                (_, b'S' | b'O') => files,
                (_, b'o') => value as u8 == b'z',
                (_, b'f') => value == 100 || self.depth().is_some() && !(action == b'f' && self.is_indexed()),
                (b't' | b'T' | b'q' | b'f', b's' | b'v') => value <= MOST_SIDE as i64,
                (b'f', b'X') | (_, b'C' | b'U' | b'N') => value == 1,
                _ => true,
            };
            if done {
                told.push_str(&match key {
                    b't' | b'o' | b'd' => format!(",{}={}", key as char, value as u8 as char),
                    _ => format!(",{}={value}", key as char),
                });
            }
        }
        told
    }

    fn whole(&self, key: u8) -> i32 {
        self.signed(key).min(i32::MAX as i64) as i32
    }

    fn direction(&self) -> Direction {
        let pace = match self.get(b's') {
            1 => Some(Pace::Still),
            2 => Some(Pace::Awaiting),
            3 => Some(Pace::Looping),
            _ => None,
        };
        Direction { pace, current: self.get(b'c') as usize, gap: (self.get(b'r') as usize, self.whole(b'z')), loops: self.get(b'v') }
    }

    fn blend(&self, key: u8) -> Blend {
        if self.get(key) == 1 { Blend::Replace } else { Blend::Over }
    }
}

/// A picture whose data has not all come.
pub(super) struct Loading {
    command: Command,
    data: Gathered,
    /// The most bytes of pixels that a picture may take.
    held: usize,
}

/// Where a program put what it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Medium {
    File,
    /// To be deleted once it was read.
    Temporary,
    /// Memory that programs share, to be given back once it was read.
    Shared,
}

/// Something that a program names in place of sending it. Nothing about it can be trusted.
#[derive(Debug)]
pub struct Named {
    pub name: Vec<u8>,
    pub medium: Medium,
    pub offset: u64,
    /// No more than this is to be read.
    pub most: usize,
}

/// Reads what a program names, for a terminal that has no files. What cannot or must not be
/// read is `None`, whatever the reason.
pub type Reads = Arc<dyn Fn(&Named) -> Option<Vec<u8>> + Send + Sync>;

/// No path is longer.
const MOST_NAME: usize = 2048;

impl Loading {
    fn new(command: Command, graphics: &mut Graphics, held: usize) -> Self {
        let most = if command.is_stray() { Err(Fault::Stray) } else { Self::most(&command, held) };
        let mut data = Vec::new();
        // Pixels that come as they are stay where they are gathered.
        if let (Ok(most), 0 | 32, 0, None) = (most, command.get(b'f'), command.letter(b'o', 0), command.medium()) {
            data = graphics.room(most);
            data.clear();
        }
        Self { command, data: Gathered::new(data, most), held }
    }

    /// The most data that can be right.
    fn most(command: &Command, held: usize) -> Result<usize, Fault> {
        if !matches!(command.letter(b't', b'd'), b'd' | b'f' | b't' | b's') || !matches!(command.letter(b'o', 0), 0 | b'z') {
            return Err(Fault::Unsupported);
        }
        let packed = Self::packed(command, held)?;
        Ok(if command.medium().is_some() { MOST_NAME } else { packed })
    }

    /// The most bytes of pixels that can be right, as they come.
    fn packed(command: &Command, held: usize) -> Result<usize, Fault> {
        let raw = match command.depth() {
            Some(depth) => bytes(command.get(b's'), command.get(b'v'), held)? / 4 * depth,
            None if command.get(b'f') == 100 => return Ok(MOST_FILE),
            None => return Err(Fault::Unsupported),
        };
        // What does not shrink grows a little.
        Ok(if command.letter(b'o', 0) == b'z' { raw + raw / 1000 + 1024 } else { raw })
    }

    /// The bytes of pixels to unpack.
    fn unpacks(&self) -> usize {
        let raw = self.command.letter(b'o', 0) == b'z' && self.command.get(b'f') != 100;
        if raw && self.data.fault().is_none() { self.whole().unwrap_or(0) } else { 0 }
    }

    /// The bytes there are to be, or the most there may be.
    fn whole(&self) -> Result<usize, Fault> {
        match self.command.depth() {
            Some(depth) => Ok(bytes(self.command.get(b's'), self.command.get(b'v'), self.held)? / 4 * depth),
            None => Ok(MOST_FILE),
        }
    }

    /// The pixels, for which there may be some room already. Colours that have numbers stay
    /// as they are.
    fn finish(self, room: Vec<u8>, reads: Option<Reads>) -> Result<Pixels, Fault> {
        // What was wrong with the data is told first.
        let (whole, data) = (self.whole(), self.data.finish()?);
        let (whole, held) = (whole?, self.held);
        let Some(medium) = self.command.medium() else { return Self::pixels(&self.command, data, room, (whole, held)) };
        let reads = reads.ok_or(Fault::Unsupported)?;
        let size = match self.command.get(b'S') {
            0 => usize::MAX,
            size => size as usize,
        };
        let named = Named { name: data, medium, offset: self.command.get(b'O') as u64, most: Self::packed(&self.command, self.held)?.min(size) };
        // Whatever is wrong with it is told in the same way, or a program elsewhere could find
        // out which files there are and what is in them.
        let data = reads(&named).ok_or(Fault::Unreadable)?;
        Self::pixels(&self.command, data, room, (whole, held)).map_err(|_| Fault::Unreadable)
    }

    fn pixels(command: &Command, mut data: Vec<u8>, room: Vec<u8>, (whole, held): (usize, usize)) -> Result<Pixels, Fault> {
        let (width, height, format) = (command.get(b's'), command.get(b'v'), command.get(b'f'));
        if command.letter(b'o', 0) == b'z' {
            data = if format == 100 { miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&data, whole).ok() } else { unpack(&data, room, whole) }.ok_or(Fault::Invalid)?;
        }
        if format == 100 {
            return picture::png(&data, held);
        }
        if data.len() < whole {
            return Err(Fault::TooLittle);
        }
        data.truncate(whole);
        if format == 24 {
            data = picture::opaque(&data);
        }
        Ok(Pixels { width, height, data })
    }
}

/// Unpacks what cannot be longer than this, into memory that is used again if there
/// is any. Room that grows on the way would be cleared and copied several times over.
fn unpack(packed: &[u8], mut data: Vec<u8>, most: usize) -> Option<Vec<u8>> {
    if data.len() != most {
        data = vec![0; most];
    }
    let length = miniz_oxide::inflate::decompress_slice_iter_to_slice(&mut data, std::iter::once(packed), true, false).ok()?;
    data.truncate(length);
    Some(data)
}

/// The colours that a picture has whose pixels are numbers: those of the palette, and at the
/// end, where that has greys, some that the terminal uses itself.
fn colors(palette: &Palette) -> Colors {
    let of = |slot| palette.get(slot);
    let (text, back) = (of(Slot::Foreground).unwrap_or_default(), of(Slot::Background).unwrap_or_default());
    std::array::from_fn(|index| match index {
        248 => back,
        250 => of(Slot::SelectionBackground).unwrap_or(text),
        251 => of(Slot::SelectionForeground).unwrap_or(back),
        252 => of(Slot::Cursor).unwrap_or(text),
        253 => back,
        // Links have the colour of their text.
        249 | 254 | 255 => text,
        _ => of(Slot::Indexed(index as u8)).unwrap_or(text),
    })
}

impl Terminal {
    /// Has files with pictures read by this. Without it they are refused.
    pub fn read_files(&mut self, reads: Reads) {
        self.state.reads = Some(reads);
    }

    /// All pictures that are seen in some lines, the lowest layer first.
    pub fn pictures(&self, lines: Range<u64>) -> Vec<(Placement, &Image)> {
        let graphics = self.graphics();
        let mut cells = Vec::new();
        if graphics.has_virtual() {
            for line in lines.clone() {
                if let Some(row) = self.grid().line(line) {
                    runs(&row, line, &mut cells);
                }
            }
        }
        graphics.seen(lines, &cells)
    }

    /// Brings the pictures in these lines to what they are at this time. Returns when that
    /// will be something else, if it will. To be asked before each look at them.
    pub fn play(&mut self, lines: Range<u64>, now: Instant) -> Option<Instant> {
        if self.graphics().is_empty() {
            return None;
        }
        if self.graphics().has_indexed() {
            let colors = colors(&self.state.palette);
            self.state.view_mut().graphics.recolor(&colors);
        }
        if !self.graphics().is_moving() {
            return None;
        }
        let seen = self.pictures(lines).iter().map(|(p, _)| p.image).collect();
        self.state.view_mut().graphics.play(&seen, now)
    }
}

impl Machine {
    pub(super) fn graphics_command(&mut self, data: &mut Vec<u8>) {
        let end = data.iter().take(MOST_KEYS).position(|b| *b == b';').unwrap_or(data.len());
        if end > MOST_KEYS {
            return;
        }
        let Some(command) = Command::parse(&data[1..end]) else { return };
        match command.letter(b'a', b't') {
            // Asks what is known, and leaves a transfer that has begun alone.
            b'q' if command.get(b'e') != 0 => return self.tell(&command, command.get(b'i'), Ok(()), &command.known(self.reads.is_some())),
            // Pictures may be private, and nobody was given leave to read them.
            b'r' => return self.answer(&command, command.get(b'i'), Err(Fault::Forbidden)),
            _ => {}
        }
        let mut before = self.arriving.kitty.take();
        if let Some(unfinished) = before.take_if(|_| !command.continues()) {
            self.let_go(unfinished);
        }
        if before.is_none() && !matches!(command.letter(b'a', b't'), b't' | b'T' | b'q' | b'f') {
            return self.graphics_action(&command);
        }
        let mut loading = before.unwrap_or_else(|| Box::new(Loading::new(command, &mut self.screen.graphics, self.picture_memory)));
        if command.signed(b'q') != 0 {
            loading.command.values[(b'q' - b'A') as usize] = command.signed(b'q');
        }
        let (start, more) = ((end + 1).min(data.len()), command.get(b'm') == 1);
        let mut left = Vec::new();
        if data.len() - start < LONG {
            loading.data.take(&data[start..]);
            if more {
                self.arriving.kitty = Some(loading);
                return;
            }
        } else {
            left = std::mem::take(data);
        }
        let room = if more { Vec::new() } else { self.screen_mut().graphics.room(loading.unpacks()) };
        // What was written down long ago must not read or delete anything now.
        let reads = self.reads.clone().filter(|_| !self.printing_again);
        let long = move || {
            if !left.is_empty() {
                loading.data.take(&left[start..]);
                drop(left);
            }
            if more { Err(loading) } else { Ok((loading.command, loading.finish(room, reads))) }
        };
        self.aside(long, |machine, done| match done {
            Err(loading) => machine.arriving.kitty = Some(loading),
            Ok((command, pixels)) => machine.loaded(command, pixels),
        });
    }

    fn loaded(&mut self, command: Command, pixels: Result<Pixels, Fault>) {
        let action = command.letter(b'a', b't');
        let mut told = String::new();
        let (mut id, number) = (command.get(b'i'), command.get(b'I'));
        if id != 0 && number != 0 {
            return self.answer(&command, id, Err(Fault::Invalid));
        }
        let done = pixels.and_then(|Pixels { width, height, data }| {
            if action == b'q' {
                return Ok(());
            }
            let indexed = command.is_indexed().then(|| colors(&self.palette));
            let graphics = &mut self.screen_mut().graphics;
            if action == b'f' {
                if indexed.is_some() {
                    return Err(Fault::Unsupported);
                }
                id = if number != 0 { graphics.numbered(number).ok_or(Fault::Missing)? } else { id };
                let at = Area { x: command.get(b'x'), y: command.get(b'y'), width, height };
                let new = Drawing { frame: command.get(b'r') as usize, base: command.get(b'c') as usize, ground: command.get(b'Y').to_be_bytes(), gap: command.whole(b'z') };
                let needs = graphics.needs(id, new);
                self.make_room_for_picture(needs, Some(id));
                told = format!(",r={}", self.screen.graphics.draw_frame(id, new, (at, &data), command.blend(b'X'))?);
                return Ok(());
            }
            let named = id != 0 || number != 0;
            if !named && action == b't' {
                // Nobody could ever show it.
                return Ok(());
            }
            if id == 0 {
                id = graphics.spare_id();
            }
            let mut image = match &indexed {
                Some(colors) => Image::indexed(number, named, width, height, data, colors),
                None => Image::new(number, named, width, height, Frame::new(data)),
            };
            image.brief = command.get(b'N') & 1 == 1;
            self.add_picture(id, image)?;
            let put = if action == b'T' { self.put_picture(id, &command) } else { Ok(()) };
            if put.is_err() && !named {
                self.screen.graphics.sweep();
            }
            put
        });
        self.tell(&command, id, done, &told);
    }

    fn graphics_action(&mut self, command: &Command) {
        let (given, number) = (command.get(b'i'), command.get(b'I'));
        let graphics = &mut self.screen_mut().graphics;
        let found = if number != 0 { graphics.numbered(number) } else { Some(given).filter(|id| *id != 0) };
        let id = found.ok_or(Fault::Missing);
        let done = match command.letter(b'a', b't') {
            _ if given != 0 && number != 0 => Err(Fault::Invalid),
            b'd' => return self.delete_pictures(command, found),
            b'p' => id.and_then(|id| self.put_picture(id, command)),
            // That it was done is not told.
            b'a' => match id.and_then(|id| graphics.direct(id, command.direction())) {
                Ok(()) => return,
                fault => fault,
            },
            b'c' => id.and_then(|id| {
                let image = graphics.image(id).ok_or(Fault::Missing)?;
                let or = |key, whole| if command.get(key) == 0 { whole } else { command.get(key) };
                let (width, height) = (or(b'w', image.width), or(b'h', image.height));
                let part = |x, y| Area { x: command.get(x), y: command.get(y), width, height };
                let (from, to) = ((command.get(b'r') as usize, part(b'X', b'Y')), (command.get(b'c') as usize, part(b'x', b'y')));
                graphics.copy_frame(id, from, to, command.blend(b'C'))
            }),
            _ => Err(Fault::Unsupported),
        };
        self.answer(command, found.unwrap_or(given), done);
    }

    /// Shows a picture at the cursor, and moves the cursor past it unless told not
    /// to.
    fn put_picture(&mut self, id: u32, command: &Command) -> Result<(), Fault> {
        let (in_cells, parent) = (command.get(b'U') == 1, command.get(b'P'));
        if in_cells && parent != 0 {
            return Err(Fault::Invalid);
        }
        let cell = self.cell_size();
        let screen = self.screen_mut();
        let image = screen.graphics.image(id).ok_or(Fault::Missing)?;
        let (x, y) = (command.get(b'x'), command.get(b'y'));
        let length = |asked: u32, start: u32, whole: u32| {
            let rest = whole.saturating_sub(start);
            if asked == 0 { rest } else { asked.min(rest) }
        };
        let source = Area { x, y, width: length(command.get(b'w'), x, image.width), height: length(command.get(b'h'), y, image.height) };
        let point = screen.cursor.point;
        let mut placement = Placement::new(id, command.get(b'p'), (screen.grid.number(point.row) as i64, point.column), source);
        placement.offset = (command.get(b'X'), command.get(b'Y'));
        placement.cells = (command.get(b'c'), command.get(b'r'));
        placement.z = command.whole(b'z');
        let (columns, rows) = screen.graphics.span(&placement, cell)?;
        if parent != 0 {
            let tie = Tie { image: parent, placement: command.get(b'Q'), by: (command.whole(b'V'), command.whole(b'H')) };
            placement = screen.graphics.tie(placement, tie)?;
        }
        if in_cells {
            placement = placement.in_cells();
        }
        let stays = command.get(b'C') == 1 || in_cells || parent != 0;
        let (top, seen) = if stays { (placement.top(), placement.top()) } else { self.go_down(rows, |_| {}) };
        self.screen_mut().graphics.place(placement.starting(top), cell, seen)?;
        if !stays {
            let end = self.size().columns;
            let cursor = self.cursor();
            cursor.pending_wrap = false;
            cursor.point.column += columns;
            if cursor.point.column >= end {
                cursor.point.column = 0;
                self.index();
            }
            self.mind_large();
        }
        Ok(())
    }

    fn delete_pictures(&mut self, command: &Command, id: Option<u32>) {
        let what = command.letter(b'd', b'a');
        let size = self.size();
        let screen = &mut self.screen;
        let (first, point) = (screen.grid.number(0), screen.cursor.point);
        let row = |y: u32| (y as usize).checked_sub(1).filter(|y| *y < size.rows).map(|y| first + y as u64);
        let column = (command.get(b'x') as usize).checked_sub(1);
        let which = match what.to_ascii_lowercase() {
            b'a' => Some(Which::OnScreen),
            b'i' | b'n' => id.map(|id| Which::Image { id, placement: command.get(b'p') }),
            b'c' => Some(Which::Cell { line: first + point.row as u64, column: point.column, z: None }),
            b'p' => row(command.get(b'y')).zip(column).map(|(line, column)| Which::Cell { line, column, z: None }),
            b'q' => row(command.get(b'y')).zip(column).map(|(line, column)| Which::Cell { line, column, z: Some(command.signed(b'z') as i32) }),
            b'r' => Some(Which::Ids { first: command.get(b'x'), last: command.get(b'y') }),
            b'x' => column.map(Which::Column),
            b'y' => row(command.get(b'y')).map(Which::Line),
            b'z' => Some(Which::Layer(command.signed(b'z') as i32)),
            b'f' => {
                let alone = id.filter(|id| screen.graphics.delete_frame(*id, command.get(b'r') as usize));
                alone.filter(|_| what == b'F').map(|id| Which::Image { id, placement: 0 })
            }
            _ => None,
        };
        if let Some(which) = which {
            screen.graphics.delete(which, first..first + size.rows as u64, what.is_ascii_uppercase());
        }
    }

    /// Nothing that a program sent is repeated but its own numbers.
    fn answer(&mut self, command: &Command, id: u32, done: Result<(), Fault>) {
        self.tell(command, id, done, "");
    }

    /// The same, with more keys if it was done.
    fn tell(&mut self, command: &Command, id: u32, done: Result<(), Fault>, keys: &str) {
        let (number, placement) = (command.get(b'I'), command.get(b'p'));
        let quiet = command.get(b'q');
        if command.get(b'i') == 0 && number == 0 || quiet >= 2 || quiet == 1 && done.is_ok() {
            return;
        }
        let words = match done {
            Ok(()) => "OK",
            Err(Fault::Invalid) => "EINVAL:not valid",
            Err(Fault::Unsupported) => "EINVAL:not supported",
            Err(Fault::Missing) => "ENOENT:no such image or frame",
            Err(Fault::TooLittle) => "ENODATA:too little data",
            Err(Fault::TooLarge) => "EFBIG:too large",
            Err(Fault::Full) => "ENOSPC:no room",
            Err(Fault::NoParent) => "ENOPARENT:no such placement",
            Err(Fault::Cycle) => "ECYCLE:it would hang on itself",
            Err(Fault::TooDeep) => "ETOODEEP:too many hang on each other",
            // The same whatever the reason, in the words of kitty.
            Err(Fault::Unreadable) => "EBADF:Failed to read image file",
            Err(Fault::Stray) => "EILSEQ:nothing came before it",
            Err(Fault::Forbidden) => "EPERM:not allowed",
        };
        let mut reply = String::from("\x1b_G");
        for (key, value) in [("i", id), ("I", number), ("p", placement)] {
            if value != 0 {
                let comma = if reply.len() > 3 { "," } else { "" };
                reply.push_str(&format!("{comma}{key}={value}"));
            }
        }
        if done.is_ok() {
            reply.push_str(keys);
        }
        self.reply(reply + ";" + words + "\x1b\\");
    }
}
