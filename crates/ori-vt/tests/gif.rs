//! Pictures that move and came as one file, by a clock that the test holds.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ori_vt::Terminal;
use ori_vt::grid::Size;
use std::time::{Duration, Instant};

const SIZE: Size = Size { rows: 5, columns: 20 };
/// Black, red, green and blue.
const COLORS: [u8; 12] = [0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255];

/// Numbers of three bits, as they are packed when every second one empties the table.
fn packed(dots: &[u8]) -> Vec<u8> {
    let codes = dots.iter().flat_map(|d| [4, *d as u32]).chain([5]);
    let (mut out, mut bits, mut count) = (Vec::new(), 0, 0);
    for code in codes {
        bits |= code << count;
        count += 3;
        while count >= 8 {
            out.push(bits as u8);
            bits >>= 8;
            count -= 8;
        }
    }
    out.push(bits as u8);
    let mut data = vec![2];
    out.chunks(255).for_each(|c| data.extend([&[c.len() as u8], c].concat()));
    data.push(0);
    data
}

fn shorts(numbers: &[u16]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

struct Frame<'a> {
    at: [u16; 4],
    dots: &'a [u8],
    /// Hundredths of a second.
    gap: u16,
    /// What becomes of it: 1 stays, 2 clears, 3 returns.
    after: u8,
    clear: Option<u8>,
}

impl Frame<'_> {
    fn bytes(&self) -> Vec<u8> {
        let mut out = vec![b'!', 0xf9, 4, self.after << 2 | self.clear.is_some() as u8];
        out.extend(shorts(&[self.gap]));
        out.extend([self.clear.unwrap_or(0), 0, b',']);
        out.extend(shorts(&self.at));
        out.push(0);
        out.extend(packed(self.dots));
        out
    }
}

fn head(width: u16, height: u16) -> Vec<u8> {
    [&b"GIF89a"[..], &shorts(&[width, height]), &[0x81, 0, 0], &COLORS].concat()
}

fn gif(width: u16, height: u16, frames: &[Frame]) -> Vec<u8> {
    let mut file = head(width, height);
    frames.iter().for_each(|f| file.extend(f.bytes()));
    file.push(b';');
    file
}

fn terminal() -> Terminal {
    let mut t = Terminal::new(SIZE, 50);
    t.resize(SIZE, (10, 20));
    t
}

fn shown(file: &[u8]) -> Terminal {
    let mut t = terminal();
    show(&mut t, file);
    t
}

fn show(t: &mut Terminal, file: &[u8]) {
    t.advance(format!("\x1b]1337;File=inline=1:{}\x07", STANDARD.encode(file)).as_bytes());
}

/// The first letter of the colour of each pixel, or a dot where there is none.
fn dots(t: &Terminal) -> String {
    let pictures = t.pictures(0..5);
    let pixels = pictures.last().map_or(&[][..], |(_, i)| &i.frame().pixels[..]);
    pixels.chunks(4).map(|p| match p { [255, 0, 0, 255] => 'r', [0, 255, 0, 255] => 'g', [0, 0, 255, 255] => 'b', [0, 0, 0, 255] => 'k', [_, _, _, 0] => '.', _ => '?' }).collect()
}

const DOT: Frame = Frame { at: [0, 0, 1, 1], dots: &[1], gap: 5, after: 1, clear: None };

#[test]
fn each_frame_leaves_what_it_says() {
    let whole = [0, 0, 3, 1];
    let cases = [
        // What it changed stays, and is seen where the next has nothing.
        (1, "rrr", "rgr", "rgb"),
        (2, "rrr", "rgr", "r.b"),
        (3, "rrr", "rgr", "rrb"),
    ];
    for (after, first, second, third) in cases {
        let file = gif(3, 1, &[
            Frame { at: whole, dots: &[1, 1, 1], ..DOT },
            Frame { at: [1, 0, 1, 1], dots: &[2], after, gap: 30, ..DOT },
            Frame { at: [1, 0, 2, 1], dots: &[0, 3], clear: Some(0), ..DOT },
        ]);
        let mut t = shown(&file);
        let start = Instant::now();
        let mut at = |time| {
            let next = t.play(0..5, start + Duration::from_millis(time));
            (dots(&t), next.map(|n| (n - start).as_millis()))
        };
        assert_eq!(at(0), (first.into(), Some(50)));
        assert_eq!(at(50), (second.into(), Some(350)));
        assert_eq!(at(350), (third.into(), Some(400)));
        // It begins again on nothing, and does so without end.
        assert_eq!(at(400), (first.into(), Some(450)));
        for round in 1..50 {
            assert_eq!(at(round * 400), (first.into(), Some(round as u128 * 400 + 50)));
            assert_eq!(at(round * 400 + 50).0, second);
            assert_eq!(at(round * 400 + 350).0, third);
        }
    }
}

#[test]
fn nobody_is_woken_for_one_that_is_not_seen_or_does_not_move() {
    let two = [Frame { ..DOT }, Frame { dots: &[2], ..DOT }];
    let mut t = shown(&gif(1, 1, &two));
    let now = Instant::now();
    assert!(t.play(0..5, now).is_some());
    t.advance(b"\r\n\n\n\n\n\n\n\n");
    let first = t.grid().number(0);
    assert_eq!(t.play(first..first + 5, now), None);
    // Back in view it goes on from where it was, and makes up for nothing.
    let later = now + Duration::from_secs(3600);
    assert_eq!(t.play(0..5, later), Some(later + Duration::from_millis(50)));
    // Written over, it is gone.
    let mut t = shown(&gif(1, 1, &two));
    t.advance(b"\x1b[Hx");
    assert_eq!(t.play(0..5, now), None);
    let mut t = shown(&gif(1, 1, &two[..1]));
    assert_eq!((t.play(0..5, now), dots(&t).as_str()), (None, "r"));
}

#[test]
fn a_frame_lasts_long_enough_to_be_seen_and_drawn() {
    for (gap, expected) in [(0, 100), (1, 100), (2, 20), (5, 50), (u16::MAX, 655_350)] {
        let mut t = shown(&gif(1, 1, &[Frame { gap, ..DOT }, DOT]));
        let now = Instant::now();
        assert_eq!(t.play(0..5, now), Some(now + Duration::from_millis(expected)), "{gap}");
    }
    // 4000 by 2000 pixels, of which two change.
    let mut t = shown(&gif(4000, 2000, &[DOT, DOT]));
    let now = Instant::now();
    assert_eq!(t.play(0..5, now), Some(now + Duration::from_millis(80)));
}

#[test]
fn a_film_that_takes_too_much_stands_still() {
    let mut t = terminal();
    t.set_picture_memory(20_000);
    let dots_of = vec![1; 1000];
    let frame = || Frame { at: [0, 0, 100, 10], dots: &dots_of, ..DOT };
    let some: Vec<_> = (0..5).map(|_| frame()).collect();
    show(&mut t, &gif(100, 10, &some));
    assert!(t.play(0..5, Instant::now()).is_some());
    let many: Vec<_> = (0..20).map(|_| frame()).collect();
    show(&mut t, &gif(100, 10, &many));
    assert_eq!((t.play(0..5, Instant::now()), dots(&t)), (None, "r".repeat(1000)));
    // More frames than anybody looks at, each of which takes nearly nothing.
    let many: Vec<_> = (0..5000).map(|_| DOT).collect();
    let mut t = shown(&gif(1, 1, &many));
    assert_eq!((t.play(0..5, Instant::now()), dots(&t).as_str()), (None, "r"));
}

#[test]
fn whoever_still_looks_at_a_frame_keeps_it_as_it_was() {
    let mut t = shown(&gif(1, 1, &[DOT, Frame { dots: &[2], ..DOT }, Frame { dots: &[3], ..DOT }]));
    let (now, mut before, mut places) = (Instant::now(), None, std::collections::BTreeSet::new());
    for n in 0..30 {
        t.play(0..5, now + Duration::from_millis(n * 50));
        let frame = t.pictures(0..5)[0].1.frame().clone();
        assert_eq!(dots(&t), ["r", "g", "b"][n as usize % 3]);
        places.insert(frame.pixels.as_ptr());
        if let Some((pixels, frame)) = before.replace((frame.pixels.to_vec(), frame)) {
            let frame: ori_vt::graphics::Frame = frame;
            assert_eq!(pixels, **frame.pixels);
        }
    }
    // They take turns, and no memory is asked for with each frame.
    assert_eq!(places.len(), 2);
}

#[test]
fn a_film_larger_than_any_display_stands_still() {
    for (height, moves) in [(2304, true), (2305, false)] {
        let mut t = shown(&gif(4096, height, &[DOT, DOT]));
        assert_eq!(t.play(0..5, Instant::now()).is_some(), moves);
    }
}

#[test]
fn what_it_declares_is_not_believed() {
    // As large as can be said, longer than a side may be, and more bytes than there may be.
    for (width, height) in [(u16::MAX, u16::MAX), (10_001, 1), (9000, 9000)] {
        let t = shown(&gif(width, height, &[DOT]));
        assert!(t.graphics().is_empty(), "{width} {height}");
    }
    // A later frame that is larger than the whole, or beside it.
    for at in [[0, 0, u16::MAX, u16::MAX], [u16::MAX, u16::MAX, 1, 1], [0, 0, 3, 3], [0, 0, 0, 5], [0, 0, 5, 0]] {
        let mut t = shown(&gif(1, 1, &[DOT, Frame { at, dots: &[2; 9], ..DOT }]));
        let now = Instant::now();
        for n in 0..5 {
            t.play(0..5, now + Duration::from_millis(n * 100));
        }
        assert_eq!(dots(&t).len(), 1, "{at:?}");
    }
    // The first frame says how large it is, if that is more.
    let t = shown(&gif(0, 0, &[Frame { at: [1, 0, 1, 1], ..DOT }]));
    assert_eq!(dots(&t), ".r");
}

#[test]
fn codes_that_stand_for_nothing_end_a_frame_and_no_more() {
    let frame = |data: &[u8]| [&[b','][..], &shorts(&[0, 0, 4, 1]), &[0], data].concat();
    let file = |data: &[u8]| [head(4, 1), frame(data), vec![b';']].concat();
    // Of three bits each, the lowest first: a red dot, then 7, for which there is no string yet.
    let wrong = 4 | 1 << 3 | 7 << 6;
    assert_eq!(dots(&shown(&file(&[2, 2, wrong as u8, (wrong >> 8) as u8, 0]))), "rkkk");
    // The next string there will be is the last with its first letter once more.
    let again = 4 | 1 << 3 | 6 << 6 | 5 << 9;
    assert_eq!(dots(&shown(&file(&[2, 2, again as u8, (again >> 8) as u8, 0]))), "rrrk");
    // A string right after the table was emptied, no string at all, and letters of no size.
    for data in [&[2, 1, 4 | 6 << 3, 0][..], &[2, 0], &[0, 1, 1, 0], &[9, 1, 1, 0], &[255, 1, 1, 0]] {
        assert!(shown(&file(data)).graphics().is_empty(), "{data:?}");
    }
}

#[test]
fn a_file_that_is_cut_off_plays_what_is_whole() {
    let file = gif(2, 1, &[Frame { at: [0, 0, 2, 1], dots: &[1, 1], ..DOT }, Frame { dots: &[2], ..DOT }, Frame { dots: &[3], ..DOT }]);
    let (mut still, mut moving) = (0, 0);
    for end in 0..file.len() {
        let mut t = shown(&file[..end]);
        match t.play(0..5, Instant::now()) {
            Some(_) => moving += 1,
            None => still += !t.graphics().is_empty() as usize,
        }
        if !t.graphics().is_empty() {
            assert_eq!(dots(&t), "rr", "{end}");
        }
    }
    assert!(still > 10 && moving > 10, "{still} {moving}");
}

#[test]
fn a_damaged_file_harms_nothing() {
    let dots_of = [1, 1, 2, 3, 3, 2, 1, 1, 1];
    let file = gif(3, 3, &[
        Frame { at: [0, 0, 3, 3], dots: &dots_of, ..DOT },
        Frame { at: [1, 0, 2, 2], dots: &dots_of[..4], after: 3, clear: Some(1), ..DOT },
        Frame { at: [0, 1, 3, 2], dots: &dots_of[..6], after: 2, ..DOT },
    ]);
    let mut chance = 1u32;
    let mut next = |most: usize| {
        chance = chance.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (chance >> 8) as usize % most
    };
    let mut moved = 0;
    for _ in 0..5000 {
        let mut file = file.clone();
        for _ in 0..1 + next(4) {
            let at = next(file.len());
            file[at] = next(256) as u8;
        }
        let mut t = terminal();
        t.set_picture_memory(1 << 20);
        show(&mut t, &file);
        let mut now = Instant::now();
        for _ in 0..7 {
            let Some(due) = t.play(0..5, now) else { break };
            assert!(due > now);
            (now, moved) = (due, moved + 1);
        }
    }
    assert!(moved > 1000, "{moved}");
}

#[test]
fn rows_that_come_in_four_passes_find_their_places() {
    let order = [0, 8, 4, 2, 6, 1, 3, 5, 7];
    let rows: Vec<u8> = order.iter().map(|row| row % 4).collect();
    let mut file = head(1, 9);
    file.extend([&[b','][..], &shorts(&[0, 0, 1, 9]), &[0x40], &packed(&rows), b";"].concat());
    assert_eq!(dots(&shown(&file)), "krgbkrgbk");
}

#[test]
fn films_go_when_others_need_the_room_and_leave_nothing() {
    let dots_of = vec![1; 10_000];
    let frames: Vec<_> = (0..4).map(|n| Frame { at: [0, 0, 100, 100], dots: &dots_of, gap: n + 5, ..DOT }).collect();
    let file = gif(100, 100, &frames);
    let mut t = terminal();
    t.set_picture_memory(300_000);
    for n in 0..20 {
        show(&mut t, &file);
        t.advance(b"\r\n");
        let now = Instant::now();
        let first = t.grid().number(0);
        assert!(t.play(first..first + 5, now).is_some(), "{n}");
        assert!(t.pictures(0..t.grid().numbers().end).len() <= 4);
    }
    // Nothing of kitty's reaches into one, as its pixels are made anew with each frame.
    let id = t.pictures(0..t.grid().numbers().end)[0].0.image;
    t.advance(format!("\x1b_Ga=f,i={id},s=1,v=1;AAAAAA==\x1b\\").as_bytes());
    assert!(String::from_utf8(t.take_replies()).unwrap().contains("EINVAL"));
}
