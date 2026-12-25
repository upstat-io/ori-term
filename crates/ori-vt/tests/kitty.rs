//! What programs do with frames by the kitty protocol, in the sequences they send.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ori_vt::Terminal;
use ori_vt::grid::Size;

const CELL: (u16, u16) = (2, 3);
const CLEAR: [u8; 4] = [0; 4];
const INK: [u8; 4] = [9, 8, 7, 255];

fn term() -> Terminal {
    let size = Size { rows: 10, columns: 20 };
    let mut t = Terminal::new(size, 50);
    t.resize(size, CELL);
    t
}

fn send(t: &mut Terminal, keys: &str, data: &[u8]) -> String {
    t.advance(format!("\x1b_G{keys};{}\x1b\\", STANDARD.encode(data)).as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

/// The pixels on show of the only picture.
fn seen(t: &Terminal) -> Vec<[u8; 4]> {
    let first = t.grid().number(0);
    let all = t.graphics().visible(first..first + 10);
    assert_eq!(all.len(), 1);
    all[0].1.frame().pixels.as_chunks::<4>().0.to_vec()
}

/// A picture of 5 by 4 pixels, which fills no whole number of cells, as notcurses sends it.
fn film(t: &mut Terminal, pixels: &[[u8; 4]]) {
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(pixels.as_flattened(), 2);
    assert_eq!(send(t, "f=32,s=5,v=4,i=3,p=1,a=t,q=2,o=z", &packed), "");
    t.advance(b"\x1b[2;2H\x1b_Ga=p,i=3,p=1,q=2,C=1\x1b\\");
}

fn wipe(t: &mut Terminal, column: u32, row: u32) {
    assert_eq!(send(t, &format!("a=f,x={},y={},s=2,v=3,i=3,X=1,r=2,c=1,q=2", column * 2, row * 3), &[0; 24]), "");
    t.advance(b"\x1b_Ga=a,i=3,c=2,q=2\x1b\\");
}

/// The picture with some of its cells clear.
fn without(cells: &[(usize, usize)]) -> Vec<[u8; 4]> {
    (0..20).map(|i| if cells.contains(&(i % 5 / 2, i / 5 / 3)) { CLEAR } else { INK }).collect()
}

#[test]
fn cells_of_a_picture_are_wiped_to_its_very_edge_and_brought_back() {
    let mut t = term();
    film(&mut t, &[INK; 20]);
    wipe(&mut t, 0, 0);
    wipe(&mut t, 2, 1);
    assert_eq!(seen(&t), without(&[(0, 0), (2, 1)]));
    // By sending the pixels again, as far as the picture goes.
    send(&mut t, "a=f,x=4,y=3,s=1,v=1,i=3,X=1,c=1,r=2,q=2", &INK);
    assert_eq!(seen(&t), without(&[(0, 0)]));
    // By copying them from the first frame.
    t.advance(b"\x1b_Ga=c,x=0,y=0,X=0,Y=0,w=2,h=3,i=3,r=1,c=2,q=2;\x1b\\");
    assert_eq!(seen(&t), [INK; 20]);
}

#[test]
fn a_picture_sent_with_a_hole_is_mended_in_its_only_frame() {
    let mut t = term();
    film(&mut t, &without(&[(1, 0)]));
    // It names a second frame that there is not, which matters only to a new one.
    send(&mut t, "a=f,x=2,y=0,s=2,v=3,i=3,X=1,c=2,r=1,q=2", &INK.repeat(6));
    assert_eq!(seen(&t), [INK; 20]);
}

#[test]
fn half_clear_pixels_are_restored_as_they_were() {
    let mut t = term();
    let pixels: Vec<_> = (0..20).map(|i| [i * 9, 200, 3, i * 12]).collect();
    film(&mut t, &pixels);
    for (column, row) in [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)] {
        wipe(&mut t, column, row);
    }
    assert_eq!(seen(&t), [CLEAR; 20]);
    t.advance(b"\x1b_Ga=c,i=3,r=1,c=2,C=1,q=2\x1b\\");
    assert_eq!(seen(&t), pixels);
}

#[test]
fn data_larger_than_the_picture_is_refused_and_a_number_too_high_means_a_new_frame() {
    let mut t = term();
    film(&mut t, &[INK; 20]);
    assert!(send(&mut t, "a=f,i=3,s=6,v=1", &[0; 24]).contains("EINVAL"));
    assert!(send(&mut t, "a=f,i=3,s=1,v=1,c=2", &INK).contains("ENOENT"));
    assert!(send(&mut t, "a=f,i=3,s=1,v=1,r=9,x=4294967295,Y=16909060", &INK).ends_with("OK\x1b\\"));
    t.advance(b"\x1b_Ga=a,i=3,c=2\x1b\\");
    assert_eq!(seen(&t), [[1, 2, 3, 4]; 20]);
}

/// Text of base64 for so many clear pixels, padded as notcurses pads it.
fn clear_text(pixels: usize) -> String {
    "AAAAAAAAAAAAAAAA".repeat(pixels / 3) + ["", "AAAAAA==", "AAAAAAAAAAA="][pixels % 3]
}

/// Every byte as notcurses writes it, which puts a wipe into one sequence however long it
/// is, and a cell that is brought back into parts of 768 pixels.
#[test]
fn the_bytes_of_notcurses_give_the_right_pixels_with_cells_of_any_size() {
    for (width, height) in [(7u32, 15u32), (10, 20), (9, 19), (24, 48), (41, 83)] {
        let size = Size { rows: 10, columns: 20 };
        let mut t = Terminal::new(size, 0);
        t.resize(size, (width as u16, height as u16));
        // Three cells and a bit by two cells and a bit.
        let (wide, high) = (width * 3 + 2, height * 2 + 3);
        let pixels: Vec<[u8; 4]> = (0..wide * high).map(|i| [i as u8, (i >> 8) as u8, 77, if i % 5 == 0 { 0 } else { (i * 3) as u8 }]).collect();
        let packed = STANDARD.encode(miniz_oxide::deflate::compress_to_vec_zlib(pixels.as_flattened(), 2));
        let parts: Vec<_> = packed.as_bytes().chunks(4096).map(|p| std::str::from_utf8(p).unwrap()).collect();
        let more = if parts.len() > 1 { ",m=1" } else { "" };
        let mut bytes = format!("\x1b_Gf=32,s={wide},v={high},i=12,p=1,a=t,q=2,o=z{more};{}\x1b\\", parts[0]);
        for (n, part) in parts.iter().enumerate().skip(1) {
            bytes += &format!("\x1b_Gm={};{part}\x1b\\", (n + 1 < parts.len()) as u8);
        }
        bytes += "\x1b[3;3H\x1b_Ga=p,i=12,p=1,q=2,C=1\x1b\\";
        t.advance(bytes.as_bytes());
        assert_eq!(seen(&t), pixels, "{width}x{height}");

        let cells: Vec<_> = (0..3).flat_map(|row| (0..4).map(move |column| (column, row))).collect();
        let mut expected = pixels.clone();
        let within = |i: u32, (column, row): (u32, u32)| (i % wide / width, i / wide / height) == (column, row);
        for &cell in &cells {
            let (x, y) = (cell.0 * width, cell.1 * height);
            let wipe = format!("\x1b_Ga=f,x={x},y={y},s={width},v={height},i=12,X=1,r=2,c=1,q=2;{}\x1b\\\x1b_Ga=a,i=12,c=2,q=2\x1b\\", clear_text((width * height) as usize));
            t.advance(wipe.as_bytes());
            (0..wide * high).filter(|i| within(*i, cell)).for_each(|i| expected[i as usize] = CLEAR);
            assert_eq!(seen(&t), expected, "{cell:?} wiped at {width}x{height}");
        }
        for &cell in &cells {
            let (x, y) = (cell.0 * width, cell.1 * height);
            let (s, v) = (width.min(wide - x), height.min(high - y));
            let own: Vec<_> = (0..wide * high).filter(|i| within(*i, cell)).map(|i| pixels[i as usize]).collect();
            let parts: Vec<_> = own.chunks(768).map(|p| STANDARD.encode(p.as_flattened())).collect();
            let first = if parts.len() > 1 { "m=1" } else { "q=2" };
            let mut bytes = format!("\x1b_Ga=f,x={x},y={y},s={s},v={v},i=12,X=1,c=1,r=2,{first};{}\x1b\\", parts[0]);
            for (n, part) in parts.iter().enumerate().skip(1) {
                bytes += &if n + 1 < parts.len() { format!("\x1b_Gm=1;{part}\x1b\\") } else { format!("\x1b_Gq=2,m=0;{part}\x1b\\") };
            }
            t.advance(bytes.as_bytes());
            (0..wide * high).filter(|i| within(*i, cell)).for_each(|i| expected[i as usize] = pixels[i as usize]);
            assert_eq!(seen(&t), expected, "{cell:?} brought back at {width}x{height}");
        }
        assert!(t.take_replies().is_empty());
    }
}
