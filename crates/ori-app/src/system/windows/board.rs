//! The clipboard of Windows, which has numbers for its oldest kinds of data and names for
//! all others. Programs on it ask by the names that the web gave them.

use crate::clipboard::MOST;
use ori_vt::terminal::clip::{Part, Trouble};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL};
use windows_sys::Win32::System::DataExchange::{CloseClipboard, CountClipboardFormats, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardFormatNameW, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};

/// One program at a time has it open, for an instant.
const PATIENCE: Duration = Duration::from_millis(200);
/// Kinds that have a name of their own here.
const NAMED: [(&str, &str); 3] = [("image/png", "PNG"), ("text/html", "HTML Format"), ("text/rtf", "Rich Text Format")];
const PLAIN: &str = "text/plain";
const HTML: &str = "text/html";
const BITMAP: &str = "image/bmp";

/// It is open as long as this is there.
struct Open;

impl Open {
    fn new() -> Result<Self, Trouble> {
        let until = Instant::now() + PATIENCE;
        // SAFETY: it needs no window, only one to hear that others took it.
        while unsafe { OpenClipboard(std::ptr::null_mut()) } == 0 {
            if Instant::now() > until {
                return Err(Trouble::Busy);
            }
            // Nothing tells that it is free again.
            std::thread::yield_now();
        }
        Ok(Self)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: this thread opened it.
        unsafe { CloseClipboard() };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The number of a kind.
fn format(kind: &str) -> u32 {
    match kind {
        PLAIN => CF_UNICODETEXT.into(),
        BITMAP => CF_DIB.into(),
        _ => {
            let name = wide(NAMED.iter().find(|n| n.0 == kind).map_or(kind, |n| n.1));
            // SAFETY: the name ends with a zero.
            unsafe { RegisterClipboardFormatW(name.as_ptr()) }
        }
    }
}

/// The kind that a number stands for, if programs know it.
fn kind(format: u32) -> Option<String> {
    if format == u32::from(CF_UNICODETEXT) {
        return Some(PLAIN.into());
    }
    if format == u32::from(CF_DIB) {
        return Some(BITMAP.into());
    }
    let mut name = [0; 256];
    // SAFETY: it is told how much room there is.
    let length = unsafe { GetClipboardFormatNameW(format, name.as_mut_ptr(), name.len() as i32) };
    let name = String::from_utf16_lossy(&name[..length.max(0) as usize]);
    let known = NAMED.iter().find(|n| n.1 == name).map(|n| n.0.to_string());
    known.or_else(|| (name.contains('/') && !name.contains(|c: char| c.is_whitespace() || c.is_control())).then_some(name))
}

/// What is there as bytes. The clipboard has to be open.
fn data(format: u32) -> Result<Vec<u8>, Trouble> {
    // SAFETY: what is there belongs to the clipboard, which stays open meanwhile, and as much
    // is read as it says it is long.
    unsafe {
        let memory: HGLOBAL = GetClipboardData(format);
        let start = if memory.is_null() { std::ptr::null_mut() } else { GlobalLock(memory) };
        if start.is_null() {
            return Err(Trouble::Failed);
        }
        let length = GlobalSize(memory);
        let copy = if length > MOST { Err(Trouble::TooLarge) } else { Ok(std::slice::from_raw_parts(start.cast::<u8>(), length).to_vec()) };
        GlobalUnlock(memory);
        copy
    }
}

/// Gives it to the clipboard, which has to be open.
fn give(format: u32, data: &[u8]) -> Result<(), Trouble> {
    // SAFETY: as much is written as was asked for, and it is ours until the clipboard takes it.
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1));
        let start = if memory.is_null() { std::ptr::null_mut() } else { GlobalLock(memory) };
        if start.is_null() {
            return Err(Trouble::Failed);
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), start.cast(), data.len());
        GlobalUnlock(memory);
        if SetClipboardData(format, memory).is_null() {
            GlobalFree(memory);
            return Err(Trouble::Failed);
        }
        Ok(())
    }
}

/// Text ends with the first zero, whatever follows.
fn text(bytes: &[u8]) -> Vec<u8> {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units).replace("\r\n", "\n").into_bytes()
}

fn as_text(data: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(data).replace("\r\n", "\n").replace('\n', "\r\n");
    wide(&text).into_iter().flat_map(u16::to_le_bytes).collect()
}

/// A page comes with a list of where in it the part that was copied begins and ends.
fn page(bytes: &[u8]) -> Vec<u8> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
    let at = |name: &str| head.lines().find_map(|l| l.strip_prefix(name)?.trim().parse::<usize>().ok());
    let part = at("StartFragment:").zip(at("EndFragment:")).and_then(|(start, end)| bytes.get(start..end));
    part.unwrap_or(bytes).to_vec()
}

fn as_page(data: &[u8]) -> Vec<u8> {
    const BEFORE: &str = "<html><body>\r\n<!--StartFragment-->";
    const AFTER: &str = "<!--EndFragment-->\r\n</body>\r\n</html>";
    let head = |html, start, end, all| format!("Version:0.9\r\nStartHTML:{html:010}\r\nEndHTML:{all:010}\r\nStartFragment:{start:010}\r\nEndFragment:{end:010}\r\n");
    let html = head(0, 0, 0, 0).len();
    let (start, end) = (html + BEFORE.len(), html + BEFORE.len() + data.len());
    [head(html, start, end, end + AFTER.len()).as_bytes(), BEFORE.as_bytes(), data, AFTER.as_bytes()].concat()
}

/// A picture as a file has a head before what the clipboard has of it.
fn picture(bytes: &[u8]) -> Vec<u8> {
    let number = |at: usize, long: usize| bytes.get(at..at + long).map_or(0, |b| b.iter().rev().fold(0_usize, |n, b| n << 8 | usize::from(*b)));
    let (head, depth, packing, colors) = (number(0, 4), number(14, 2), number(16, 4), number(32, 4));
    let palette = if colors > 0 { colors } else if depth <= 8 { 1 << depth } else { 0 };
    let masks = if head == 40 && packing == 3 { 12 } else { 0 };
    let begins = 14 + head.saturating_add(masks).saturating_add(palette.saturating_mul(4)).min(bytes.len());
    [b"BM".as_slice(), &(14 + bytes.len() as u32).to_le_bytes(), &[0; 4], &(begins as u32).to_le_bytes(), bytes].concat()
}

pub struct Board;

impl Board {
    pub fn new() -> Option<Self> {
        Some(Self)
    }

    pub fn kinds(&self, primary: bool) -> Result<Vec<String>, Trouble> {
        if primary {
            return Err(Trouble::Missing);
        }
        let _open = Open::new()?;
        // SAFETY: each number is the one that came before it, and the first is 0.
        let formats = std::iter::successors(Some(0), |last| Some(unsafe { EnumClipboardFormats(*last) }).filter(|f| *f != 0)).skip(1);
        // SAFETY: it only counts.
        let many = unsafe { CountClipboardFormats() }.max(0) as usize;
        let mut kinds: Vec<String> = Vec::new();
        for kind in formats.take(many).filter_map(kind) {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        // Text first, as everywhere.
        kinds.sort_by_key(|k| k != PLAIN);
        Ok(kinds)
    }

    pub fn get(&self, primary: bool, wanted: &[String]) -> Result<Vec<(String, Vec<u8>)>, Trouble> {
        if primary {
            return Err(Trouble::Missing);
        }
        let _open = Open::new()?;
        let (mut room, mut found) = (MOST, Vec::new());
        for kind in wanted {
            let format = format(kind);
            // SAFETY: it only looks.
            if format == 0 || unsafe { IsClipboardFormatAvailable(format) } == 0 {
                continue;
            }
            let data = data(format)?;
            let data = match kind.as_str() {
                PLAIN => text(&data),
                HTML => page(&data),
                BITMAP => picture(&data),
                _ => data,
            };
            room = room.checked_sub(data.len()).ok_or(Trouble::TooLarge)?;
            found.push((kind.clone(), data));
        }
        Ok(found)
    }

    pub fn put(&mut self, primary: bool, parts: Vec<Part>) -> Result<(), Trouble> {
        if primary {
            return Err(Trouble::Missing);
        }
        let _open = Open::new()?;
        // SAFETY: this thread has it open.
        if unsafe { EmptyClipboard() } == 0 {
            return Err(Trouble::Failed);
        }
        // Each name has the data once more.
        let mut room = 2 * MOST;
        for part in parts {
            for kind in &part.kinds {
                let Some(left) = room.checked_sub(part.data.len()) else { break };
                room = left;
                let format = format(kind);
                match kind.as_str() {
                    PLAIN => give(format, &as_text(&part.data))?,
                    HTML => give(format, &as_page(&part.data))?,
                    BITMAP => give(format, part.data.get(14..).ok_or(Trouble::Invalid)?)?,
                    _ if format == 0 => return Err(Trouble::Failed),
                    _ => give(format, &part.data)?,
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_end_as_each_side_has_them() {
        assert_eq!(text(&as_text("aä\nb\r\nc".as_bytes())), "aä\nb\nc".as_bytes());
        assert_eq!(as_text(b"\n"), [13, 0, 10, 0, 0, 0]);
        assert_eq!(text(&[b'a', 0, 0, 0, b'b', 0]), b"a");
    }

    #[test]
    fn a_page_is_what_was_copied_of_it() {
        assert_eq!(page(&as_page("<b>ä</b>".as_bytes())), "<b>ä</b>".as_bytes());
        for odd in ["", "<b>", "StartFragment:9\r\nEndFragment:3\r\n", "StartFragment:1\r\nEndFragment:999\r\n"] {
            assert_eq!(page(odd.as_bytes()), odd.as_bytes());
        }
    }

    #[test]
    fn a_picture_says_where_its_dots_begin() {
        let mut head = vec![0; 40];
        head[0] = 40;
        head[14] = 8;
        let file = picture(&[head.clone(), vec![7; 1024 + 4]].concat());
        assert_eq!((&file[..2], file[10] as usize + ((file[11] as usize) << 8)), (b"BM".as_slice(), 14 + 40 + 1024));
        head[14] = 32;
        head[32..36].fill(255);
        assert_eq!(picture(&head).len(), 54);
        assert_eq!(picture(&[]).len(), 14);
    }

    /// Takes the clipboard, so it runs only where nobody works.
    #[test]
    #[ignore = "takes the clipboard"]
    fn what_is_put_is_found() {
        let part = |kinds: &[&str], data: &[u8]| Part { kinds: kinds.iter().map(|k| k.to_string()).collect(), data: data.into() };
        let mut board = Board::new().unwrap();
        board.put(false, vec![part(&["text/plain"], "aä\nb".as_bytes()), part(&["text/html"], b"<b>a</b>"), part(&["image/png", "a/b"], &[1, 2, 3])]).unwrap();
        assert_eq!(board.kinds(false).unwrap()[0], "text/plain");
        let all = ["text/plain", "text/html", "image/png", "a/b", "none/such"].map(String::from);
        let found = board.get(false, &all).unwrap();
        assert_eq!(found[0].1, "aä\nb".as_bytes());
        assert_eq!(found[1].1, b"<b>a</b>");
        assert_eq!(found.len(), 4);
        assert!(found[2..].iter().all(|f| f.1.starts_with(&[1, 2, 3])));
        assert_eq!(board.kinds(true), Err(Trouble::Missing));
    }
}
