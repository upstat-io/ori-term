//! GIF files, moving or not. What they declare is looked at before room is made for it, and a
//! film that takes more than there may be is a picture of its first frame.

use super::{Opened, Pixels};
use crate::graphics::{After, Area, Fault, Film, Inks, MOST_FRAMES, Part, bytes};
use crate::parser::make_room;
use std::sync::Arc;

/// Many films say none or one hundredth of a second, and all browsers show those so slowly, in
/// milliseconds.
const HASTY: u32 = 100;
/// Whoever draws a large picture anew needs a while, which must stay a small part of the time:
/// a millisecond for so many pixels.
const PIXELS: u32 = 100_000;
/// A film with more pixels than the largest usual displays have stands still, for the same reason.
const MOST_DRAWN: u32 = 4096 * 2304;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn short(&mut self) -> Option<u32> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32)
    }

    /// The next piece of data, which is empty at the end of it.
    fn piece(&mut self) -> Option<&'a [u8]> {
        let length = self.byte()?;
        self.take(length as usize)
    }

    fn skip(&mut self) -> Option<()> {
        while !self.piece()?.is_empty() {}
        Some(())
    }

    /// The colours that follow, if these flags say that there are any.
    fn colors(&mut self, flags: u8) -> Option<Option<&'a [[u8; 3]]>> {
        if flags & 0x80 == 0 {
            return Some(None);
        }
        Some(Some(self.take(3 << ((flags & 7) + 1))?.as_chunks().0))
    }
}

/// What is said ahead of a frame.
#[derive(Clone, Copy)]
struct Ahead {
    after: After,
    gap: u32,
    clear: Option<u8>,
}

const NOTHING: Ahead = Ahead { after: After::Stays, gap: 0, clear: None };

/// Reads a file, of which no more is held than `most`. With `still` only its first frame.
pub(super) fn read(file: &[u8], most: usize, still: bool) -> Result<Opened, Fault> {
    let mut from = Reader(file);
    let mut size = (0, 0);
    let mut shared = None;
    let mut begin = || {
        from.take(6)?;
        size = (from.short()?, from.short()?);
        let flags = from.take(3)?[0];
        shared = from.colors(flags)?;
        Some(())
    };
    begin().ok_or(Fault::TooLittle)?;
    let (mut parts, mut dots): (Vec<Part>, Vec<u8>) = (Vec::new(), Vec::new());
    let (mut ahead, mut held, mut under) = (NOTHING, 0, 0);
    loop {
        match from.byte() {
            Some(b'!') => {
                let label = from.byte();
                if label == Some(0xf9)
                    && let Some(&[flags, low, high, clear, ..]) = from.piece()
                {
                    let after = match flags >> 2 & 7 {
                        2 => After::Clears,
                        3 => After::Returns,
                        _ => After::Stays,
                    };
                    ahead = Ahead { after, gap: u16::from_le_bytes([low, high]) as u32 * 10, clear: (flags & 1 == 1).then_some(clear) };
                }
                if from.skip().is_none() {
                    break;
                }
            }
            Some(b',') => {
                let Some(head) = from.take(9) else { break };
                let short = |at: usize| u16::from_le_bytes([head[at], head[at + 1]]) as u32;
                let (at, flags) = (Area { x: short(0), y: short(2), width: short(4), height: short(6) }, head[8]);
                let Some(colors) = from.colors(flags) else { break };
                let area = at.width as usize * at.height as usize;
                if area == 0 {
                    if from.byte().and_then(|_| from.skip()).is_none() {
                        break;
                    }
                    ahead = NOTHING;
                    continue;
                }
                if parts.is_empty() {
                    // Some say nothing right of the whole, and all browsers go by the first frame.
                    size = (size.0.max(at.x + at.width), size.1.max(at.y + at.height));
                    held = bytes(size.0, size.1, most)? * 2;
                } else {
                    if ahead.after == After::Returns {
                        under = under.max(area * 4);
                    }
                    if parts.len() == MOST_FRAMES || size.0 * size.1 > MOST_DRAWN || held + under + (parts.len() + 1) * Film::PART + area > most {
                        parts.truncate(1);
                        break;
                    }
                }
                let start = dots.len();
                make_room(&mut dots, area, most);
                // One that is cut off is none.
                let Some(()) = unpack(&mut from, &mut dots, area) else { break };
                if dots.len() == start && parts.is_empty() {
                    return Err(Fault::Invalid);
                }
                dots.resize(start + area, ahead.clear.unwrap_or(0));
                if flags & 0x40 != 0 {
                    unweave(&mut dots[start..], at.width as usize);
                }
                held += area;
                let inks = inks(colors.or(shared).unwrap_or(&[]), ahead.clear);
                let inks = parts.last().map(|p| &p.inks).filter(|last| ***last == inks).cloned().unwrap_or_else(|| Arc::new(inks));
                let solid = dots[start..].iter().all(|dot| inks[*dot as usize][3] != 0);
                let gap = if ahead.gap <= 10 { HASTY } else { ahead.gap };
                parts.push(Part { at, inks, after: ahead.after, gap: gap.max((size.0 * size.1) / PIXELS), start, solid });
                if parts.len() == 1 && ahead.after == After::Returns {
                    under = area * 4;
                }
                ahead = NOTHING;
                if still {
                    break;
                }
            }
            _ => break,
        }
    }
    if parts.is_empty() {
        return Err(Fault::TooLittle);
    }
    let moves = parts.len() > 1;
    if !moves {
        dots.truncate(parts[0].at.width as usize * parts[0].at.height as usize);
    }
    dots.shrink_to_fit();
    let (width, height) = size;
    let mut data = vec![0; bytes(width, height, most)?];
    let mut film = Film::new(parts, dots, data.len());
    film.begin(&mut data, width);
    Ok((Pixels { width, height, data }, moves.then_some(film)))
}

fn inks(colors: &[[u8; 3]], clear: Option<u8>) -> Inks {
    let mut inks = [[0; 4]; 256];
    inks.iter_mut().zip(colors).for_each(|(ink, &[r, g, b])| *ink = [r, g, b, 255]);
    if let Some(clear) = clear {
        inks[clear as usize] = [0; 4];
    }
    inks
}

/// Unpacks up to so many dots, and passes over the rest. None if the file ends before the data
/// does.
///
/// Every string there is stands in what was unpacked, so only its place is kept. The one that
/// is made with each code is the string before and the first letter after it.
fn unpack(from: &mut Reader, dots: &mut Vec<u8>, area: usize) -> Option<()> {
    let least = from.byte()?;
    let end = dots.len() + area;
    let mut open = (1..=8).contains(&least);
    if !open {
        return from.skip();
    }
    let clear = 1usize << least;
    let mut strings = [(0usize, 0usize); 4096];
    let (mut next, mut width) = (clear + 2, least as u32 + 1);
    let mut last: Option<(usize, usize)> = None;
    let (mut bits, mut count) = (0u32, 0);
    loop {
        let piece = from.piece()?;
        if piece.is_empty() {
            return Some(());
        }
        for byte in piece {
            if !open {
                break;
            }
            bits |= (*byte as u32) << count;
            count += 8;
            while count >= width && open {
                let code = (bits & ((1 << width) - 1)) as usize;
                bits >>= width;
                count -= width;
                if code == clear {
                    (next, width, last) = (clear + 2, least as u32 + 1, None);
                    continue;
                }
                if let Some((start, length)) = last
                    && next < strings.len()
                {
                    strings[next] = (start, length + 1);
                    next += 1;
                    width += (next == 1 << width && width < 12) as u32;
                }
                let at = dots.len();
                if code < clear {
                    dots.push(code as u8);
                } else if code > clear + 1 && code < next {
                    let (start, length) = strings[code];
                    let length = length.min(end - at);
                    if start + length <= at {
                        dots.extend_from_within(start..start + length);
                    } else {
                        // It goes on with what it has just begun with.
                        (start..start + length).for_each(|from| dots.push(dots[from]));
                    }
                } else {
                    open = false;
                    break;
                }
                last = Some((at, dots.len() - at));
                open = dots.len() < end;
            }
        }
    }
}

/// Puts rows into their order that came in four passes.
fn unweave(dots: &mut [u8], width: usize) {
    let woven = dots.to_vec();
    let height = dots.len() / width;
    let order = [(0, 8), (4, 8), (2, 4), (1, 2)].into_iter().flat_map(|(first, step)| (first..height).step_by(step));
    woven.chunks_exact(width).zip(order).for_each(|(from, row)| dots[row * width..][..width].copy_from_slice(from));
}
