//! Pictures that come as whole files, as iTerm2 takes them.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ori_vt::Terminal;
use ori_vt::graphics::Area;
use ori_vt::grid::Size;

/// 16 by 8 pixels of one colour, written at once and in ever finer passes.
const JPEG: [&str; 2] = [
    "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAA0JCgsKCA0LCgsODg0PEyAVExISEyccHhcgLikxMC4pLSwzOko+MzZGNywtQFdBRkxOUlNSMj5aYVpQYEpRUk//2wBDAQ4ODhMREyYVFSZPNS01T09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT0//wAARCAAIABADAREAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAX/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFgEBAQEAAAAAAAAAAAAAAAAAAAUG/8QAFBEBAAAAAAAAAAAAAAAAAAAAAP/aAAwDAQACEQMRAD8AmIzVAP/Z",
    "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAA0JCgsKCA0LCgsODg0PEyAVExISEyccHhcgLikxMC4pLSwzOko+MzZGNywtQFdBRkxOUlNSMj5aYVpQYEpRUk//2wBDAQ4ODhMREyYVFSZPNS01T09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT0//wgARCAAIABADAREAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAT/xAAWAQEBAQAAAAAAAAAAAAAAAAAABAX/2gAMAwEAAhADEAAAAZYtUf/EABQQAQAAAAAAAAAAAAAAAAAAABD/2gAIAQEAAQUCP//EABQRAQAAAAAAAAAAAAAAAAAAABD/2gAIAQMBAT8BP//EABQRAQAAAAAAAAAAAAAAAAAAABD/2gAIAQIBAT8BP//EABQQAQAAAAAAAAAAAAAAAAAAABD/2gAIAQEABj8CP//EABQQAQAAAAAAAAAAAAAAAAAAABD/2gAIAQEAAT8hP//aAAwDAQACAAMAAAAQ2//EABQRAQAAAAAAAAAAAAAAAAAAABD/2gAIAQMBAT8QP//EABQRAQAAAAAAAAAAAAAAAAAAABD/2gAIAQIBAT8QP//EABQQAQAAAAAAAAAAAAAAAAAAABD/2gAIAQEAAT8QP//Z",
];

/// Cells of 10 by 20 pixels.
fn sized(rows: usize, columns: usize) -> Terminal {
    let mut t = Terminal::new(Size { rows, columns }, 100);
    t.resize(Size { rows, columns }, (10, 20));
    t
}

fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header().unwrap().write_image_data(&color.repeat((width * height) as usize)).unwrap();
    file
}

/// The kind that is not compressed, in strips of three rows.
fn tiff(width: u32, height: u32, color: &[u8], little: bool) -> Vec<u8> {
    let short = |n: u32| if little { (n as u16).to_le_bytes() } else { (n as u16).to_be_bytes() };
    let long = |n: u32| if little { n.to_le_bytes() } else { n.to_be_bytes() };
    let line = width * color.len() as u32;
    let strips = height.div_ceil(3);
    let (pixels, lists) = (8, 8 + line * height);
    let directory = lists + 8 + strips * 4;
    let mut file = [if little { b"II" } else { b"MM" }, &short(42)[..], &long(directory)].concat();
    file.extend(color.repeat((width * height) as usize));
    (0..4).for_each(|_| file.extend(short(8)));
    (0..strips).for_each(|n| file.extend(long(pixels + n * 3 * line)));
    let starts = if strips == 1 { pixels } else { lists + 8 };
    let entries = [(256, 4, 1, width), (257, 4, 1, height), (258, 3, color.len() as u32, lists), (273, 4, strips, starts), (277, 3, 1, color.len() as u32), (278, 4, 1, 3)];
    file.extend(short(entries.len() as u32));
    for (tag, kind, count, value) in entries {
        file.extend([&short(tag)[..], &short(kind), &long(count)].concat());
        if kind == 3 && count == 1 { file.extend([short(value), [0; 2]].concat()) } else { file.extend(long(value)) }
    }
    file
}

/// The kind of Windows, without its own colours: each is bits of a pixel.
fn bmp(width: i32, height: i32, depth: u16, masks: &[u32], rows: &[u8]) -> Vec<u8> {
    let start = 54 + masks.len() * 4;
    let mut file = [&b"BM"[..], &[0; 8], &(start as u32).to_le_bytes(), &40u32.to_le_bytes(), &width.to_le_bytes(), &height.to_le_bytes(), &1u16.to_le_bytes(), &depth.to_le_bytes()].concat();
    let packing = match masks.len() { 3 => 3u32, 4 => 6, _ => 0 };
    file.extend(packing.to_le_bytes());
    file.resize(54, 0);
    masks.iter().for_each(|m| file.extend(m.to_le_bytes()));
    file.extend(rows);
    file
}

fn whole(told: &str, file: &[u8]) -> String {
    format!("\x1b]1337;File={told}:{}\x07", STANDARD.encode(file))
}

/// Its first row and column, its place in pixels from there, the rows and columns it is
/// seen in, and its first pixel.
type Seen = (i64, usize, Area, std::ops::Range<i64>, std::ops::Range<usize>, [u8; 4]);

fn seen(t: &Terminal) -> Vec<Seen> {
    let first = t.grid().number(0);
    let rows = first..first + t.grid().size().rows as u64;
    let first = first as i64;
    let each = t.graphics().visible(rows).into_iter();
    each.map(|(p, i)| (p.top() - first, p.column, p.area((10, 20)), p.shown().start - first..p.shown().end - first, p.across(), i.frame().pixels[..4].try_into().unwrap())).collect()
}

fn cursor(t: &Terminal) -> (usize, usize) {
    (t.cursor().row, t.cursor().column)
}

#[test]
fn files_of_each_kind_are_shown_however_they_come() {
    let red = [255, 0, 0, 255];
    let jpegs = JPEG.map(|j| STANDARD.decode(j).unwrap());
    let files = [
        (png(16, 8, red), red),
        (tiff(16, 8, &red, true), red),
        (tiff(16, 8, &red, false), red),
        (tiff(16, 3, &red[..3], true), red),
        (bmp(16, 8, 24, &[], &[0, 0, 255].repeat(128)), red),
        (jpegs[0].clone(), [200, 60, 20, 255]),
        (jpegs[1].clone(), [200, 60, 20, 255]),
    ];
    for (n, (file, color)) in files.iter().enumerate() {
        let text = STANDARD.encode(file);
        let named = format!("\x1b]1337;File=name=YQ==;size={};inline=1:{text}\x1b\\", file.len());
        let ways = [whole("inline=1", file), named, whole("inline=1", file).replace("=\x07", "\x07").replace("=\x07", "\x07")];
        // Parts need not end where three bytes do.
        let parts = [1, 7, 200, 4000].map(|length| {
            let parts: String = text.as_bytes().chunks(length).map(|c| format!("\x1b]1337;FilePart={}\x07", std::str::from_utf8(c).unwrap())).collect();
            format!("\x1b]1337;MultipartFile=inline=1\x07{parts}\x1b]1337;FileEnd\x07")
        });
        for way in ways.iter().chain(&parts) {
            let mut t = sized(5, 20);
            t.advance(format!("{way}\r\nnext").as_bytes());
            let all = seen(&t);
            assert_eq!(all.len(), 1, "file {n}: {:.60}", way);
            assert!(all[0].5.iter().zip(color).all(|(a, b)| a.abs_diff(*b) < 6), "file {n}: {:?}", all[0].5);
            assert_eq!((t.grid().row(0).text(0..20).trim(), &t.grid().row(1).text(0..4)[..]), ("", "next"));
        }
    }
}

#[test]
fn strips_of_a_file_are_taken_from_where_it_says() {
    let mut file = tiff(2, 8, &[255, 0, 0, 255], true);
    // The last of three strips holds two rows of two pixels.
    file[8 + 6 * 8..8 + 8 * 8].fill(7);
    let mut t = sized(5, 20);
    t.advance(whole("inline=1", &file).as_bytes());
    let rows = t.graphics().visible(0..5)[0].1.frame().pixels.chunks(8).map(|row| row[0]).collect::<Vec<_>>();
    assert_eq!(rows, [255, 255, 255, 255, 255, 255, 7, 7]);
}

/// The pixels of a file of two by two.
fn pixels(file: &[u8]) -> Vec<[u8; 4]> {
    let mut t = sized(5, 20);
    t.advance(whole("inline=1", file).as_bytes());
    let all = t.graphics().visible(0..5);
    all.first().map_or(Vec::new(), |(_, i)| i.frame().pixels.as_chunks::<4>().0.to_vec())
}

#[test]
fn bmp_files_of_every_depth_are_the_right_way_up() {
    let [red, green, blue, white] = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255; 4]];
    let all = [red, green, blue, white];
    // The lowest row comes first, unless the height is less than none.
    let short = |up: [u16; 4]| up.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<_>>();
    let long = |up: [u32; 4]| up.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<_>>();
    let three = [255, 0, 0, 255, 255, 255, 0, 0, 0, 0, 255, 0, 255, 0, 0, 0];
    assert_eq!(pixels(&bmp(2, 2, 24, &[], &three)), all);
    assert_eq!(pixels(&bmp(2, -2, 24, &[], &three)), [blue, white, red, green]);
    assert_eq!(pixels(&bmp(2, 2, 16, &[], &short([31, 0x7fff, 31 << 10, 31 << 5]))), all);
    assert_eq!(pixels(&bmp(2, 2, 16, &[0xf800, 0x7e0, 0x1f], &short([31, 0xffff, 31 << 11, 63 << 5]))), all);
    assert_eq!(pixels(&bmp(2, 2, 32, &[], &long([0xff, 0xff_ffff, 0xff_0000, 0xff00]))), all);
    let masks = [0xff, 0xff00, 0xff_0000, 0xff00_0000];
    assert_eq!(pixels(&bmp(2, 2, 32, &masks, &long([0x80ff_0000, u32::MAX, 0xff00_00ff, 0xff00_ff00]))), [red, green, [0, 0, 255, 128], white]);
    // One that names an opacity and never sets it.
    assert_eq!(pixels(&bmp(2, 2, 32, &masks, &long([0xff_0000, 0xff_ffff, 0xff, 0xff00]))), all);
    // Colours by number, of which the last is not in the file's list.
    for (depth, rows) in [(1, [0x40, 0, 0, 0, 0x80, 0, 0, 0]), (4, [0x01, 0, 0, 0, 0x10, 0, 0, 0]), (8, [0, 1, 0, 0, 1, 0, 0, 0])] {
        let mut file = bmp(2, 2, depth, &[], &[]);
        file.extend([0, 0, 255, 0, 255, 0, 0, 0]);
        file.extend(vec![0; ((1 << depth) - 2) * 4]);
        let start = file.len() as u32;
        file[10..14].copy_from_slice(&start.to_le_bytes());
        file.extend(rows);
        assert_eq!(pixels(&file), [blue, red, red, blue], "{depth}");
    }
}

#[test]
fn bmp_files_that_say_what_cannot_be_are_refused() {
    let good = bmp(2, 2, 24, &[], &[7; 16]);
    assert_eq!(pixels(&good).len(), 4);
    for (at, value) in [
        (10, u32::MAX), (10, 55), (14, 0), (14, 39), (18, 0), (18, u32::MAX), (18, 10_001), (18, i32::MIN as u32),
        (22, 0), (22, 3), (22, i32::MIN as u32), (22, i32::MAX as u32),
        // A depth that there is not, and rows that are packed by their lengths.
        (28, 0), (28, 2), (28, 64), (30, 1), (30, 2), (30, 4), (30, u32::MAX),
    ] {
        let mut file = good.clone();
        let bytes = value.to_le_bytes();
        let length = if at == 28 { 2 } else { 4 };
        file[at..at + length].copy_from_slice(&bytes[..length]);
        assert!(pixels(&file).is_empty(), "{value} at {at}");
    }
    (0..good.len()).for_each(|end| assert!(pixels(&good[..end]).is_empty(), "{end}"));
}

#[test]
fn a_picture_stands_at_the_side_that_is_named_and_not_on_text() {
    let file = png(40, 40, [9, 9, 9, 255]);
    for (text, side, column, after) in [
        ("", "left", 0, 4),
        ("", "center", 8, 12),
        ("", "right", 16, 19),
        ("", "top", 0, 4),
        ("ab", "center", 8, 12),
        ("ab", "left", 2, 6),
        ("abcdefghij", "center", 10, 14),
        ("abcdefghijklmnopqr", "right", 18, 19),
    ] {
        let mut t = sized(5, 20);
        t.advance(format!("{text}{}", whole(&format!("inline=1;align={side}"), &file)).as_bytes());
        assert_eq!((seen(&t)[0].1, cursor(&t).1, t.grid().row(0).text(0..text.len())), (column, after, text.into()), "{text} {side}");
        let mut t = sized(5, 20);
        t.advance(format!("{text}{}", whole(&format!("inline=1;doNotMoveCursor=1;align={side}"), &file)).as_bytes());
        assert_eq!((seen(&t)[0].1, cursor(&t)), (column, (0, text.len())), "{text} {side}");
    }
    // One as wide as the screen has no side.
    let mut t = sized(5, 20);
    t.advance(whole("inline=1;align=right;width=100%", &file).as_bytes());
    assert_eq!(seen(&t)[0].1, 0);
}

#[test]
fn its_size_is_what_was_asked_for() {
    // A screen of 200 by 200 pixels, the cursor in the fifth column.
    let cases = [
        ("", (40, 20), 4..8, 1),
        ("width=auto;height=auto", (40, 20), 4..8, 1),
        ("width=8", (80, 40), 4..12, 2),
        ("height=3", (120, 60), 4..16, 3),
        ("width=25px", (25, 13), 4..7, 1),
        ("width=50%", (100, 50), 4..14, 3),
        ("height=50%", (160, 80), 4..20, 5),
        ("width=8;height=4", (80, 40), 4..12, 2),
        ("width=8;height=4;preserveAspectRatio=0", (80, 80), 4..12, 4),
        ("width=8;height=1", (40, 20), 4..8, 1),
        // More than is left of the line.
        ("width=100", (160, 80), 4..20, 4),
        ("width=4000000000px", (160, 80), 4..20, 4),
        ("width=99999999999999;height=-3", (40, 20), 4..8, 1),
        ("width=0;height=em", (40, 20), 4..8, 1),
    ];
    for (told, size, across, _) in cases {
        let mut t = sized(10, 20);
        t.advance(format!("abcd{}", whole(&format!("inline=1;{told}"), &png(40, 20, [9, 9, 9, 255]))).as_bytes());
        let all = seen(&t);
        assert_eq!((all[0].1, (all[0].2.width, all[0].2.height), all[0].4.clone()), (4, size, across), "{told}");
    }
}

#[test]
fn the_room_that_was_asked_for_is_taken_also_by_a_picture_of_another_shape() {
    let mut t = sized(10, 20);
    t.advance(whole("inline=1;width=8;height=4", &png(40, 20, [9, 9, 9, 255])).as_bytes());
    assert_eq!(cursor(&t), (3, 8));
    let mut t = sized(10, 20);
    t.advance(b"old\r\nold\r\nold\r\nold\r\nold\x1b[H");
    t.advance(whole("inline=1;width=2;height=4", &png(40, 20, [9, 9, 9, 255])).as_bytes());
    let texts: Vec<_> = (0..5).map(|r| t.grid().row(r).text(0..3)).collect();
    assert_eq!(texts, ["  d", "  d", "  d", "  d", "old"]);
}

#[test]
fn only_as_much_scrolls_as_it_needs_and_nothing_if_the_cursor_stays() {
    let file = png(40, 40, [9, 9, 9, 255]);
    let mut t = sized(5, 20);
    t.advance(format!("\x1b[4;1H{}", whole("inline=1", &file)).as_bytes());
    assert_eq!((t.grid().scrollback(), cursor(&t), seen(&t)[0].0), (0, (4, 4), 3));
    let mut t = sized(5, 20);
    t.advance(format!("\x1b[5;1H{}", whole("inline=1", &file)).as_bytes());
    assert_eq!((t.grid().scrollback(), cursor(&t), seen(&t)[0].0), (1, (4, 4), 3));
    let mut t = sized(5, 20);
    t.advance(format!("\x1b[5;3H{}", whole("inline=1;doNotMoveCursor=1", &file)).as_bytes());
    assert_eq!((t.grid().scrollback(), cursor(&t), seen(&t)[0].3.clone()), (0, (4, 2), 4..5));
}

#[test]
fn text_after_a_picture_stands_beside_it() {
    let mut t = sized(5, 20);
    t.advance(format!("ab{}cd\r\nnext", whole("inline=1", &png(40, 40, [9, 9, 9, 255]))).as_bytes());
    assert_eq!((t.grid().row(1).text(0..20).trim_end(), t.grid().row(2).text(0..20).trim_end()), ("      cd", "next"));
    assert_eq!(seen(&t)[0].3, 0..2);
}

#[test]
fn text_takes_the_place_of_the_cells_it_is_written_in() {
    let mut t = sized(5, 20);
    t.advance(whole("inline=1", &png(40, 40, [9, 9, 9, 255])).as_bytes());
    t.advance(b"\x1b[1;1Habcd");
    let all = seen(&t);
    assert_eq!((all.len(), all[0].3.clone()), (1, 1..2));
    t.advance(b"\x1b[2J");
    assert!(seen(&t).is_empty() && t.graphics().is_empty());
}

#[test]
fn what_cannot_be_shown_leaves_nothing_and_the_next_line_is_right() {
    let file = png(40, 40, [9, 9, 9, 255]);
    let text = STANDARD.encode(&file);
    let refused = [
        whole("", &file),
        whole("inline=0;name=YQ==", &file),
        whole("inline=1", &file[..file.len() / 2]),
        whole("inline=1", b"GIF89a and so on"),
        whole("inline=1", b""),
        format!("\x1b]1337;File=inline=1:{text}!\x07"),
        format!("\x1b]1337;File=inline=1;{text}\x07"),
        format!("\x1b]1337;FilePart={text}\x07\x1b]1337;FileEnd\x07"),
        format!("\x1b]1337;MultipartFile=inline=0\x07\x1b]1337;FilePart={text}\x07\x1b]1337;FileEnd\x07"),
        // Broken off, by CAN and by another that begins.
        format!("\x1b]1337;File=inline=1:{text}\x18"),
        format!("\x1b]1337;MultipartFile=inline=1\x07\x1b]1337;FilePart={text}\x07\x1b]1337;File=inline=0:\x07\x1b]1337;FileEnd\x07"),
    ];
    for way in refused {
        let mut t = sized(5, 20);
        t.advance(format!("{way}line").as_bytes());
        assert!(seen(&t).is_empty() && t.graphics().is_empty(), "{:.60}", way);
        assert_eq!((t.grid().row(0).text(0..20).trim(), cursor(&t)), ("line", (0, 4)), "{:.60}", way);
        assert!(t.take_replies().is_empty());
    }
}

#[test]
fn files_are_read_while_others_can_look_at_the_terminal() {
    let mut t = sized(5, 20);
    let sent = format!("{}after", whole("inline=1", &png(40, 40, [9, 9, 9, 255])));
    let taken = t.advance_some(sent.as_bytes());
    assert_eq!(&sent[taken..], "after");
    assert!(seen(&t).is_empty());
    let done = t.take_work().unwrap().run();
    // It may have become another in the meantime.
    t.resize(Size { rows: 1, columns: 3 }, (30, 7));
    t.finish(done);
    assert!(t.take_work().is_none());
    assert_eq!(seen(&t).len(), 1);
    // The same holds for those of kitty.
    let sent = format!("\x1b_Ga=T,f=100,i=5;{}\x1b\\", STANDARD.encode(png(4, 4, [1; 4])));
    assert_eq!(t.advance_some(sent.as_bytes()), sent.len());
    assert!(t.take_replies().is_empty());
    let done = t.take_work().unwrap().run();
    t.finish(done);
    assert_eq!(t.take_replies(), b"\x1b_Gi=5;OK\x1b\\");
}

#[test]
fn damaged_files_and_tiny_screens_harm_nothing() {
    let red = [255, 0, 0, 255];
    let mut files: Vec<_> = JPEG.iter().map(|j| STANDARD.decode(j).unwrap()).collect();
    files.extend([png(16, 8, red), tiff(16, 8, &red, true), tiff(16, 8, &red[..3], false), bmp(16, 8, 24, &[], &[1; 384]), bmp(16, 8, 16, &[0xf800, 0x7e0, 0x1f], &[1; 256])]);
    let mut t = sized(1, 1);
    let mut chance = 1u32;
    for file in &files {
        for _ in 0..300 {
            let mut file = file.clone();
            for _ in 0..3 {
                chance = chance.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (chance >> 8) as usize % file.len();
                file[at] = (chance >> 24) as u8;
            }
            file.truncate(file.len() - (chance >> 12) as usize % 5);
            t.advance(whole("inline=1", &file).as_bytes());
        }
    }
    t.advance(whole("inline=1;width=4;height=9;preserveAspectRatio=0", &files[2]).as_bytes());
    assert_eq!(seen(&t).len(), 1);
}
