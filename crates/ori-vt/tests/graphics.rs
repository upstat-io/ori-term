//! Pictures by the kitty protocol, from bytes to what a renderer is given.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ori_vt::Terminal;
use ori_vt::graphics::{Area, MOST_HELD};
use ori_vt::grid::Size;

const CELL: (u16, u16) = (10, 20);

fn term() -> Terminal {
    let mut t = Terminal::new(Size { rows: 10, columns: 20 }, 50);
    t.resize(Size { rows: 10, columns: 20 }, CELL);
    t
}

fn send(t: &mut Terminal, keys: &str, data: &[u8]) -> String {
    t.advance(format!("\x1b_G{keys};{}\x1b\\", STANDARD.encode(data)).as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

/// Row, column and pixels of what is on the screen.
fn shown(t: &Terminal) -> Vec<(i64, usize, Area, Vec<u8>)> {
    let first = t.grid().number(0);
    let rows = first..first + t.grid().size().rows as u64;
    t.graphics().visible(rows).iter().map(|(p, i)| (p.top() - first as i64, p.column, p.area(CELL), i.frame().pixels.to_vec())).collect()
}

fn pixels(count: usize, color: [u8; 4]) -> Vec<u8> {
    color.repeat(count)
}

#[test]
fn a_query_is_answered_and_keeps_nothing() {
    let mut t = term();
    assert_eq!(send(&mut t, "i=31,s=1,v=1,a=q,t=d,f=24", &[0, 0, 0]), "\x1b_Gi=31;OK\x1b\\");
    assert!(t.graphics().image(31).is_none());
    assert!(send(&mut t, "i=1,a=q", &[]).starts_with("\x1b_Gi=1;E"));
}

#[test]
fn a_picture_in_parts_is_shown_at_the_cursor() {
    let mut t = term();
    let data = pixels(30 * 40, [1, 2, 3, 200]);
    t.advance(b"\x1b[3;5H");
    assert_eq!(send(&mut t, "a=T,i=7,p=2,f=32,s=30,v=40,m=1,C=1", &data[..3000]), "");
    assert_eq!(send(&mut t, "m=0", &data[3000..]), "\x1b_Gi=7,p=2;OK\x1b\\");
    assert_eq!(shown(&t), [(2, 4, Area { x: 0, y: 0, width: 30, height: 40 }, data)]);
    assert_eq!((t.cursor().row, t.cursor().column), (2, 4));
}

#[test]
fn the_cursor_goes_past_a_picture_and_scrolls_with_it() {
    let mut t = term();
    let data = pixels(30 * 60, [9; 4]);
    t.advance(b"\x1b[2;1H");
    send(&mut t, "a=T,i=1,s=30,v=60", &data);
    assert_eq!((t.cursor().row, t.cursor().column), (3, 3));
    t.advance(b"\x1b[10;1H");
    send(&mut t, "a=p,i=1", &[]);
    assert_eq!((t.cursor().row, t.cursor().column), (9, 3));
    assert_eq!(shown(&t).iter().map(|s| s.0).collect::<Vec<_>>(), [-1, 7]);
}

#[test]
fn a_picture_in_the_last_row_ends_with_the_screen_with_a_scrollback_or_not() {
    for screen in ["", "\x1b[?1049h"] {
        let mut t = term();
        t.advance(format!("{screen}\x1b[10;1H").as_bytes());
        send(&mut t, "a=T,i=1,s=10,v=60", &pixels(600, [9; 4]));
        let last = t.grid().number(0) as i64 + t.cursor().row as i64;
        assert_eq!(shown(&t)[0].0 + 2, last - t.grid().number(0) as i64, "{screen:?}");
    }
}

#[test]
fn a_picture_taller_than_its_region_is_not_seen_above_it() {
    let mut t = term();
    t.advance(b"\x1b[?1049h\x1b[3;5r\x1b[5;1H");
    send(&mut t, "a=T,i=1,s=10,v=100", &pixels(1000, [9; 4]));
    let first = t.grid().number(0);
    let seen = t.graphics().visible(first..first + 10)[0].0.shown();
    assert_eq!(seen, first as i64 + 2..first as i64 + 5);
}

#[test]
fn quiet_keys_silence_the_answers_even_on_the_last_part_only() {
    let mut t = term();
    assert_eq!(send(&mut t, "a=t,i=1,s=1,v=1,q=1", &[0; 4]), "");
    assert_eq!(send(&mut t, "a=t,i=1,s=1,v=1,q=1", &[0; 3]), "\x1b_Gi=1;ENODATA:too little data\x1b\\");
    assert_eq!(send(&mut t, "a=t,i=1,s=1,v=1,q=2", &[0; 3]), "");
    send(&mut t, "a=t,i=1,s=1,v=2,m=1", &[0; 4]);
    assert_eq!(send(&mut t, "q=2,m=0", &[0; 4]), "");
    assert!(t.graphics().image(1).is_some());
}

#[test]
fn a_number_is_answered_with_a_new_id_and_means_the_newest() {
    let mut t = term();
    let first = send(&mut t, "a=t,I=5,s=1,v=1", &[1; 4]);
    let second = send(&mut t, "a=t,I=5,s=1,v=1", &[2; 4]);
    assert!(first != second && second.ends_with(",I=5;OK\x1b\\"));
    send(&mut t, "a=p,I=5", &[]);
    assert_eq!(shown(&t)[0].3, [2; 4]);
    assert_eq!(send(&mut t, "a=t,i=1,I=5,s=1,v=1", &[1; 4]), "\x1b_Gi=1,I=5;EINVAL:not valid\x1b\\");
}

#[test]
fn compressed_data_and_files_are_read() {
    let mut t = term();
    let data = pixels(8, [5, 6, 7, 8]);
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(&data, 6);
    send(&mut t, "a=T,i=1,s=4,v=2,o=z,C=1", &packed);
    assert_eq!(shown(&t)[0].3, data);
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, 2, 1);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().unwrap().write_image_data(&[1, 2, 3, 4, 5, 6]).unwrap();
    assert_eq!(send(&mut t, "a=t,i=2,f=100", &file), "\x1b_Gi=2;OK\x1b\\");
    assert_eq!(**t.graphics().image(2).unwrap().frame().pixels, [1, 2, 3, 255, 4, 5, 6, 255]);
    assert_eq!(send(&mut t, "a=t,i=2,f=100", &file[..40]), "\x1b_Gi=2;EINVAL:not valid\x1b\\");
}

#[test]
fn pixels_of_a_film_never_come_through_in_its_next_picture() {
    let mut t = term();
    let packed = |data: &[u8]| miniz_oxide::deflate::compress_to_vec_zlib(data, 6);
    for value in 1..=5 {
        let data = [value; 32];
        send(&mut t, "a=T,i=1,s=4,v=2,C=1,q=2", &data);
        assert_eq!(shown(&t)[0].3, data);
        send(&mut t, "a=T,i=1,s=4,v=2,o=z,C=1,q=2", &packed(&[value + 100; 32]));
        assert_eq!(shown(&t)[0].3, [value + 100; 32]);
        for (keys, data) in [("a=T,i=1,s=4,v=2", vec![9; 31]), ("a=T,i=1,s=4,v=2,o=z", packed(&[9; 31]))] {
            assert_eq!(send(&mut t, keys, &data), "\x1b_Gi=1;ENODATA:too little data\x1b\\");
            assert_eq!(shown(&t)[0].3, [value + 100; 32]);
        }
    }
}

#[test]
fn what_expands_beyond_its_size_is_refused() {
    let mut t = term();
    let bomb = miniz_oxide::deflate::compress_to_vec_zlib(&vec![0; 50 << 20], 9);
    assert_eq!(send(&mut t, "a=t,i=1,s=10,v=10,o=z", &bomb[..500]), "\x1b_Gi=1;EINVAL:not valid\x1b\\");
    assert_eq!(send(&mut t, "a=t,i=1,s=10,v=10,o=z", &bomb), "\x1b_Gi=1;EFBIG:too large\x1b\\");
    let mut file = Vec::new();
    // A header that promises far more than follows.
    png::Encoder::new(&mut file, 100_000, 100_000).write_header().unwrap();
    assert_eq!(send(&mut t, "a=t,i=1,f=100", &file), "\x1b_Gi=1;EINVAL:not valid\x1b\\");
}

#[test]
fn sizes_and_unfinished_data_are_bounded() {
    let mut t = term();
    for size in ["s=4294967295,v=4294967295", "s=10001,v=1", "s=10000,v=10000", "s=65536,v=65536"] {
        assert_eq!(send(&mut t, &format!("a=t,i=1,{size}"), &[0; 4]), "\x1b_Gi=1;EFBIG:too large\x1b\\", "{size}");
    }
    send(&mut t, "a=t,i=1,s=10,v=10,m=1", &[0; 400]);
    send(&mut t, "m=1", &[0; 4000]);
    assert_eq!(send(&mut t, "m=0", &[]), "\x1b_Gi=1;EFBIG:too large\x1b\\");
    for id in 1..100 {
        send(&mut t, &format!("a=t,i={id},s=1000,v=1000,q=2"), &vec![0; 4_000_000]);
    }
    assert!((1..100).filter(|id| t.graphics().image(*id).is_some()).count() * 4_000_000 <= MOST_HELD);
}

#[test]
fn a_picture_left_unfinished_does_not_swallow_the_next() {
    let mut t = term();
    send(&mut t, "a=t,i=1,s=10,v=10,m=1", &[0; 40]);
    assert_eq!(send(&mut t, "a=t,i=2,s=1,v=1", &[0; 4]), "\x1b_Gi=2;OK\x1b\\");
    send(&mut t, "a=t,i=3,s=1,v=2,m=1", &[0; 4]);
    send(&mut t, "a=d", &[]);
    send(&mut t, "m=0", &[0; 4]);
    assert!(t.graphics().image(3).is_none());
}

#[test]
fn files_and_memory_are_never_read_and_answers_repeat_no_text() {
    let mut t = term();
    for medium in ["f", "t", "s"] {
        let reply = send(&mut t, &format!("a=t,i=1,t={medium},s=1,v=1"), b"/etc/passwd");
        assert_eq!(reply, "\x1b_Gi=1;EINVAL:not supported\x1b\\");
    }
    assert_eq!(send(&mut t, "a=t,i=1,x=rm -rf,s=1", b"\nls\n"), "");
}

#[test]
fn pictures_scroll_with_the_text_and_leave_with_it() {
    let mut t = term();
    send(&mut t, "a=T,i=1,s=10,v=40,C=1", &pixels(400, [1; 4]));
    t.advance(b"\x1b[10;1H\n\n\n");
    assert_eq!(shown(&t), []);
    assert_eq!(t.graphics().visible(0..2).len(), 1);
    t.advance("\n".repeat(60).as_bytes());
    assert_eq!(t.graphics().visible(0..u32::MAX as u64).len(), 0);
}

#[test]
fn a_status_line_keeps_its_picture_while_the_rows_above_scroll() {
    let mut t = term();
    t.advance(b"\x1b[10;3H");
    send(&mut t, "a=T,i=1,s=10,v=20,C=1", &pixels(200, [1; 4]));
    t.advance(b"\x1b[1;9r\x1b[9;1H\n\n\n");
    assert_eq!(shown(&t)[0].0, 9);
    t.advance(b"\x1b[1;1H\x1b[2M");
    assert_eq!(shown(&t)[0].0, 9);
    t.advance(b"\x1b[r\x1b[1;1H\x1b[2M");
    assert_eq!(shown(&t)[0].0, 7);
}

#[test]
fn a_new_width_leaves_a_picture_beside_its_text() {
    let mut t = term();
    t.advance(b"0123456789abcdefghi\r\nhere:");
    send(&mut t, "a=T,i=1,s=10,v=20,C=1", &pixels(200, [1; 4]));
    t.resize(Size { rows: 10, columns: 7 }, CELL);
    assert_eq!((shown(&t)[0].0, t.grid().row(3).text(0..9)), (3, "here:".into()));
    t.resize(Size { rows: 10, columns: 40 }, CELL);
    assert_eq!((shown(&t)[0].0, t.grid().row(1).text(0..9)), (1, "here:".into()));
}

#[test]
fn clearing_the_screen_clears_pictures_and_erasing_text_does_not() {
    let mut t = term();
    let put = |t: &mut Terminal| send(t, "a=T,i=1,s=10,v=20,C=1", &pixels(200, [1; 4]));
    put(&mut t);
    t.advance(b"\x1b[K\x1b[J");
    assert_eq!(shown(&t).len(), 1);
    t.advance(b"\x1b[2J");
    assert_eq!(shown(&t), []);
    put(&mut t);
    t.advance(b"\x1b[?1049h");
    assert_eq!(shown(&t), []);
    put(&mut t);
    t.advance(b"\x1b[?1049l");
    assert_eq!(shown(&t).len(), 1);
    t.advance(b"\x1b[?1049h");
    assert_eq!(shown(&t), []);
    t.advance(b"\x1bc");
    assert_eq!((shown(&t), t.graphics().image(1).is_none()), (vec![], true));
}

#[test]
fn deleting_finds_pictures_by_place_layer_and_name() {
    let names = |t: &Terminal| shown(t).iter().map(|s| s.3[0]).collect::<Vec<_>>();
    for (keys, left) in [
        ("d=a", vec![]),
        ("d=i,i=1", vec![2, 3]),
        ("d=i,i=1,p=9", vec![1, 2, 3]),
        ("d=p,x=5,y=5", vec![1, 3]),
        ("d=q,x=5,y=5,z=7", vec![1, 2, 3]),
        ("d=x,x=1", vec![2, 3]),
        ("d=y,y=6", vec![1, 3]),
        ("d=z,z=3", vec![1, 2]),
        ("d=r,x=2,y=3", vec![1]),
        ("d=c", vec![1, 2]),
    ] {
        let mut t = term();
        for (id, at, z) in [(1u8, "1;1", 1), (2, "5;5", 2), (3, "9;9", 3)] {
            t.advance(format!("\x1b[{at}H").as_bytes());
            send(&mut t, &format!("a=T,i={id},p=1,s=10,v=40,C=1,z={z}"), &pixels(400, [id; 4]));
        }
        send(&mut t, &format!("a=d,{keys}"), &[]);
        assert_eq!(names(&t), left, "{keys}");
        assert!(t.graphics().image(1).is_some());
        send(&mut t, "a=d,d=I,i=1", &[]);
        assert!(t.graphics().image(1).is_none());
    }
}

#[test]
fn frames_are_edited_shown_and_copied() {
    let mut t = term();
    send(&mut t, "a=T,i=1,p=1,s=2,v=1,C=1", &pixels(2, [1, 1, 1, 255]));
    send(&mut t, "a=f,i=1,x=1,s=1,v=1,X=1,r=2,c=1", &[2, 2, 2, 255]);
    assert_eq!(shown(&t)[0].3, pixels(2, [1, 1, 1, 255]));
    send(&mut t, "a=a,i=1,c=2", &[]);
    assert_eq!(shown(&t)[0].3, [1, 1, 1, 255, 2, 2, 2, 255]);
    send(&mut t, "a=c,i=1,r=1,c=2,w=1,h=1,X=0,x=1,C=1", &[]);
    assert_eq!(shown(&t)[0].3, pixels(2, [1, 1, 1, 255]));
    assert!(send(&mut t, "a=c,i=1,r=1,c=9", &[]).contains("ENOENT"));
    assert!(send(&mut t, "a=c,i=1,r=1,c=2,w=2,h=1,X=1", &[]).contains("EINVAL"));
}

#[test]
fn pictures_too_tall_or_wide_for_the_screen_harm_nothing() {
    let mut t = term();
    send(&mut t, "a=t,i=1,s=1,v=1", &[1; 4]);
    send(&mut t, "a=p,i=1,c=4294967295,r=4294967295,X=4294967295,Y=4294967295,z=-2147483648", &[]);
    assert!(t.cursor().row < 10 && t.cursor().column < 20);
    send(&mut t, "a=p,i=1,x=4294967295,y=4294967295,w=4294967295,h=4294967295", &[]);
    assert!(shown(&t).iter().all(|s| s.2.width <= 10_000 && s.2.height <= 10_000));
}

#[test]
fn a_part_is_shown_at_an_offset_and_no_more_than_there_is() {
    let mut t = term();
    send(&mut t, "a=t,i=1,s=30,v=40", &pixels(1200, [1; 4]));
    let mut source = |keys: &str| {
        send(&mut t, &format!("a=p,i=1,p=1,C=1,q=2,{keys}"), &[]);
        let all = t.pictures(0..10);
        (all[0].0.source, all[0].0.area(CELL), all[0].0.across().len(), all[0].0.shown().end)
    };
    let area = |x, y, width, height| Area { x, y, width, height };
    assert_eq!(source("x=5,y=6,w=7,h=8"), (area(5, 6, 7, 8), area(0, 0, 7, 8), 1, 1));
    assert_eq!(source("x=25,w=99"), (area(25, 0, 5, 40), area(0, 0, 5, 40), 1, 2));
    // The offset pushes it into one more column and row.
    assert_eq!(source("X=3,Y=4"), (area(0, 0, 30, 40), area(3, 4, 30, 40), 4, 3));
    assert_eq!(source("X=99,Y=99"), (area(0, 0, 30, 40), area(9, 19, 30, 40), 4, 3));
}

#[test]
fn the_cursor_goes_to_the_next_line_only_past_the_edge() {
    for (at, expected) in [("1;1", (1, 3)), ("1;17", (1, 19)), ("1;18", (2, 0)), ("10;18", (9, 0))] {
        let mut t = term();
        t.advance(format!("\x1b[{at}H").as_bytes());
        send(&mut t, "a=T,i=1,s=30,v=40", &pixels(1200, [1; 4]));
        assert_eq!((t.cursor().row, t.cursor().column), expected, "{at}");
        t.advance(format!("\x1b[{at}H").as_bytes());
        let before = t.cursor();
        send(&mut t, "a=p,i=1,C=1", &[]);
        assert_eq!(t.cursor(), before);
    }
}

#[test]
fn a_placement_is_replaced_by_its_name_and_all_go_with_new_data() {
    let mut t = term();
    send(&mut t, "a=T,i=1,p=1,s=10,v=20,C=1", &pixels(200, [1; 4]));
    t.advance(b"\x1b[5;5H");
    send(&mut t, "a=p,i=1,p=1,C=1", &[]);
    assert_eq!(shown(&t).iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(), [(4, 4)]);
    send(&mut t, "a=p,i=1,p=2,C=1", &[]);
    send(&mut t, "a=p,i=1,C=1", &[]);
    send(&mut t, "a=p,i=1,C=1", &[]);
    assert_eq!(shown(&t).len(), 4);
    send(&mut t, "a=t,i=1,s=1,v=1", &[2; 4]);
    assert_eq!((shown(&t).len(), t.graphics().image(1).unwrap().width), (0, 1));
}

#[test]
fn capitals_free_what_nothing_shows_any_longer() {
    for (what, frees) in [
        ("a", true), ("c", true), ("p,x=1,y=1", true), ("q,x=1,y=1,z=5", true), ("x,x=1", true), ("y,y=1", true), ("z,z=5", true),
        ("i,i=1", true), ("i,i=1,p=1", true), ("n,I=7", true), ("n,I=7,p=1", true), ("r,x=1,y=9", true),
        ("q,x=1,y=1,z=6", false), ("p,x=9,y=9", false), ("i,i=1,p=2", false), ("i,i=2", false), ("n,I=8", false), ("r,x=2,y=9", false),
    ] {
        for capital in [false, true] {
            let mut t = term();
            let id = if what.starts_with('n') { "I=7" } else { "i=1" };
            send(&mut t, &format!("a=T,{id},p=1,z=5,s=10,v=20,C=1"), &pixels(200, [1; 4]));
            let kept = t.pictures(0..10)[0].0.image;
            let keys = if capital { what[..1].to_uppercase() + &what[1..] } else { what.into() };
            assert_eq!(send(&mut t, &format!("a=d,d={keys}"), &[]), "");
            assert_eq!((shown(&t).is_empty(), t.graphics().image(kept).is_none()), (frees, frees && capital), "{keys}");
        }
    }
    // One that is shown elsewhere too stays.
    let mut t = term();
    send(&mut t, "a=T,i=1,s=10,v=20,C=1", &pixels(200, [1; 4]));
    t.advance(b"\x1b[5;5H");
    send(&mut t, "a=p,i=1,C=1", &[]);
    send(&mut t, "a=d,d=C", &[]);
    assert_eq!((shown(&t).len(), t.graphics().image(1).is_some()), (1, true));
}

#[test]
fn a_number_deletes_the_newest_with_it() {
    let mut t = term();
    for value in [1, 2] {
        send(&mut t, "a=T,I=5,s=10,v=20,C=1", &pixels(200, [value; 4]));
    }
    send(&mut t, "a=d,d=N,I=5", &[]);
    assert_eq!(shown(&t).iter().map(|s| s.3[0]).collect::<Vec<_>>(), [1]);
}

#[test]
fn colours_with_numbers_change_with_the_terminal() {
    let mut t = term();
    let now = std::time::Instant::now();
    t.advance(b"\x1b]4;3;#010203\x07\x1b]10;#0a0b0c\x07\x1b]11;#141516\x07\x1b]12;#1e1f20\x07\x1b]17;#282930\x07\x1b]19;#323334\x07");
    assert_eq!(send(&mut t, "a=T,i=1,f=8,s=4,v=2,C=1", &[3, 248, 249, 250, 251, 252, 253, 255]), "\x1b_Gi=1;OK\x1b\\");
    let colors = |t: &Terminal| shown(t)[0].3.chunks(4).map(|p| (p[0], p[3])).collect::<Vec<_>>();
    assert_eq!(colors(&t), [(1, 255), (20, 255), (10, 255), (40, 255), (50, 255), (30, 255), (20, 255), (10, 255)]);
    t.advance(b"\x1b]4;3;#090909\x07");
    t.play(0..10, now);
    assert_eq!(colors(&t)[0], (9, 255));
    assert_eq!(send(&mut t, "a=T,i=2,f=16,s=1,v=2,C=1,q=1", &[3, 0, 3, 200]), "");
    assert_eq!(**t.graphics().image(2).unwrap().frame().pixels, [9, 9, 9, 0, 9, 9, 9, 200]);
    // Neither moves.
    for keys in ["a=f,i=1,s=1,v=1", "a=f,i=1,s=2,v=2,f=8", "a=c,i=1,r=1,c=1,w=1,h=1,x=1"] {
        let reply = send(&mut t, keys, &[1; 4]);
        assert!(reply.contains("EINVAL"), "{keys} {reply:?}");
    }
    assert!(send(&mut t, "a=t,i=3,f=16,s=2,v=2", &[1; 7]).contains("ENODATA"));
}

#[test]
fn a_feature_is_asked_for_and_only_what_is_known_is_told() {
    let mut t = term();
    for (asked, told) in [
        ("e=T,U=1,C=1", ",e=T,C=1,U=1"),
        ("e=t,f=100,o=z", ",e=t,o=z,f=100"),
        ("e=t,f=99,o=x,s=10,v=99999", ",e=t,s=10"),
        ("e=f,f=8,z=-1,X=1,Y=7", ",e=f,z=-1,X=1,Y=7"),
        ("e=p,P=1,Q=2,H=-3,V=4,C=2", ",e=p,P=1,Q=2,H=-3,V=4"),
        ("e=a,s=3,v=2", ",e=a,s=3,v=2"),
        ("e=a,s=9", ",e=a"),
        ("e=d,d=R,x=1", ",e=d,d=R,x=1"),
        ("e=k,x=1", ""),
        ("e=r", ""),
    ] {
        assert_eq!(send(&mut t, &format!("a=q,i=31,{asked}"), &[]), format!("\x1b_Gi=31{told};OK\x1b\\"), "{asked}");
    }
    // A transfer that has begun goes on after it.
    send(&mut t, "a=t,i=1,s=1,v=2,m=1", &[0; 4]);
    assert_eq!(send(&mut t, "a=q,i=31,e=c", &[]), "\x1b_Gi=31,e=c;OK\x1b\\");
    assert_eq!(send(&mut t, "m=0", &[0; 4]), "\x1b_Gi=1;OK\x1b\\");
}

#[test]
fn pictures_are_read_back_by_nobody() {
    let mut t = term();
    send(&mut t, "a=t,i=1,s=1,v=1", &[1; 4]);
    let refused = |t: &mut Terminal, keys: &str, token: &[u8]| {
        let reply = send(t, &format!("a=r,{keys}"), token);
        let (named, why) = reply.split_once(';').unwrap();
        assert_eq!(named, format!("\x1b_G{keys}"));
        why.to_string()
    };
    // Without a token, with a guess, and with what a terminal could have given before.
    let long = [7; 5000];
    for token in [&b""[..], b"x", b"0123456789abcdef", &long] {
        // It is the same whether there is such a picture or not.
        for keys in ["i=1", "i=2", "I=3"] {
            assert_eq!(refused(&mut t, keys, token), "EPERM:not allowed\x1b\\", "{keys}");
        }
    }
    // What claims to give a token is heard from nobody.
    t.advance(b"\x1b_Ga=r;MDEyMzQ1Njc4OWFiY2RlZg==\x1b\\");
    assert!(t.take_replies().is_empty());
    assert!(refused(&mut t, "i=1", b"0123456789abcdef").starts_with("EPERM"));
    // Nor is it said to be known.
    assert_eq!(send(&mut t, "a=q,i=31,e=r", &[]), "\x1b_Gi=31;OK\x1b\\");
}

#[test]
fn a_part_of_which_nothing_came_before_is_told_once() {
    let mut t = term();
    assert_eq!(send(&mut t, "i=1,m=0", &[0; 4]), "\x1b_Gi=1;EILSEQ:nothing came before it\x1b\\");
    assert_eq!(send(&mut t, "i=1,m=1", &[0; 4]), "");
    assert_eq!(send(&mut t, "m=1", &[0; 4]), "");
    assert_eq!(send(&mut t, "m=0", &[0; 4]), "\x1b_Gi=1;EILSEQ:nothing came before it\x1b\\");
    assert_eq!(send(&mut t, "m=0", &[0; 4]), "");
    // The next one that is whole is not touched by it.
    send(&mut t, "m=1", &[0; 4]);
    assert_eq!(send(&mut t, "a=t,i=2,s=1,v=1", &[1; 4]), "\x1b_Gi=2;OK\x1b\\");
}

#[test]
fn the_memory_for_pictures_is_what_somebody_set() {
    let mut t = term();
    let shown = |t: &Terminal| (1..=4).filter(|id| t.graphics().image(*id).is_some()).collect::<Vec<_>>();
    let add = |t: &mut Terminal, id: u32| send(t, &format!("a=t,i={id},s=50,v=50"), &[1; 10_000]);
    (1..=3).for_each(|id| assert!(add(&mut t, id).contains("OK")));
    t.set_picture_memory(25_000);
    assert_eq!(shown(&t), [2, 3]);
    add(&mut t, 4);
    assert_eq!(shown(&t), [3, 4]);
    // It holds for one alone, however it comes, before there is room for its pixels.
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, 100, 100);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header().unwrap().write_image_data(&[0; 40_000]).unwrap();
    assert!(send(&mut t, "a=t,i=1,s=100,v=100", &[]).contains("EFBIG"));
    assert!(send(&mut t, "a=t,i=1,f=100", &file).contains("EFBIG"));
    // On the other screen, on other pages and after a reset too.
    for way in ["\x1b[?1049h", "\x1b[?1049l\x1b[2 P", "\x1bc"] {
        t.advance(way.as_bytes());
        t.take_replies();
        (1..=3).for_each(|id| assert!(add(&mut t, id).contains("OK")));
        assert_eq!(shown(&t), [2, 3], "{way:?}");
    }
    t.set_picture_memory(0);
    assert!(add(&mut t, 4).contains("EFBIG") && shown(&t).is_empty());
    t.set_picture_memory(MOST_HELD);
    assert!(add(&mut t, 4).contains("OK"));
}

/// Which of the first hundred pictures there are on the screen that shows.
fn there(t: &Terminal) -> Vec<u32> {
    (1..100).filter(|id| t.graphics().image(*id).is_some()).collect()
}

#[test]
fn the_memory_for_pictures_is_one_for_all_screens() {
    let mut t = term();
    // Six of them fit.
    t.set_picture_memory(6 * 11_100);
    let mut id = 0;
    for page in 1..=6 {
        t.advance(format!("\x1b[{page} P").as_bytes());
        for _ in 0..3 {
            id += 1;
            assert!(send(&mut t, &format!("a=T,i={id},s=50,v=50,C=1"), &[1; 10_000]).contains("OK"));
        }
        assert_eq!(there(&t), [id - 2, id - 1, id]);
    }
    t.advance(b"\x1b[?1049h");
    for _ in 0..4 {
        id += 1;
        assert!(send(&mut t, &format!("a=T,i={id},s=50,v=50,C=1"), &[1; 10_000]).contains("OK"));
    }
    assert_eq!(there(&t), [19, 20, 21, 22]);
    // The oldest that are out of sight went, whatever page they were on.
    t.advance(b"\x1b[?1049l");
    let mut left = Vec::new();
    for page in 1..=6 {
        t.advance(format!("\x1b[{page} P").as_bytes());
        left.extend(there(&t));
    }
    assert_eq!(left, [17, 18]);
    // With nothing out of sight the oldest of the screen itself does.
    t.advance(b"\x1b[?1049h");
    for id in 23..=29 {
        send(&mut t, &format!("a=T,i={id},s=50,v=50,C=1"), &[1; 10_000]);
    }
    assert_eq!(there(&t), [24, 25, 26, 27, 28, 29]);
}

#[test]
fn what_shows_never_goes_for_what_does_not() {
    let mut t = term();
    t.set_picture_memory(6 * 11_100);
    (1..=4).for_each(|id| assert!(send(&mut t, &format!("a=T,i={id},s=50,v=50,C=1"), &[1; 10_000]).contains("OK")));
    // The view stays where it is while another page is written to.
    t.advance(b"\x1b[?64l\x1b[3 P");
    (11..=20).for_each(|id| assert!(send(&mut t, &format!("a=T,i={id},s=50,v=50,C=1"), &[1; 10_000]).contains("OK")));
    assert_eq!(there(&t), [1, 2, 3, 4]);
    // One for which there would be no room even with nothing else out of sight is refused,
    // and nothing goes for it.
    assert!(send(&mut t, "a=T,i=21,s=100,v=70,C=1", &[1; 28_000]).contains("ENOSPC"));
    assert!(send(&mut t, "a=p,i=20,C=1", &[]).contains("OK") && send(&mut t, "a=p,i=19,C=1", &[]).contains("OK"));
    assert_eq!(there(&t), [1, 2, 3, 4]);
    // With less memory those out of sight go first, too.
    t.set_picture_memory(3 * 11_100);
    assert_eq!(there(&t), [2, 3, 4]);
    assert!(send(&mut t, "a=p,i=20,C=1", &[]).contains("ENOENT"));
}

#[test]
fn frames_of_a_film_out_of_sight_make_room_among_themselves() {
    let mut t = term();
    t.set_picture_memory(6 * 11_100);
    (1..=3).for_each(|id| assert!(send(&mut t, &format!("a=T,i={id},s=50,v=50,C=1"), &[1; 10_000]).contains("OK")));
    t.advance(b"\x1b[?64l\x1b[3 P");
    (11..=12).for_each(|id| assert!(send(&mut t, &format!("a=t,i={id},s=50,v=50"), &[1; 10_000]).contains("OK")));
    let frame = |t: &mut Terminal| send(t, "a=f,i=11,s=50,v=50", &[1; 10_000]);
    assert!(frame(&mut t).contains("OK") && frame(&mut t).contains("OK"));
    assert!(frame(&mut t).contains("ENOSPC"));
    assert!(send(&mut t, "a=p,i=12", &[]).contains("ENOENT") && send(&mut t, "a=p,i=11,C=1", &[]).contains("OK"));
    assert_eq!(there(&t), [1, 2, 3]);
}

#[test]
fn one_that_is_soon_needed_no_longer_goes_first() {
    let mut t = term();
    let data = vec![0; 4_000_000];
    send(&mut t, "a=t,i=1,s=1000,v=1000,q=2", &data);
    send(&mut t, "a=T,i=2,s=1000,v=1000,q=2,N=1,C=1", &data);
    for id in 3..=MOST_HELD as u32 / 4_000_000 + 1 {
        send(&mut t, &format!("a=t,i={id},s=1000,v=1000,q=2"), &data);
    }
    assert_eq!([1, 2, 3].map(|id| t.graphics().image(id).is_some()), [true, false, true]);
}

#[test]
fn a_size_is_needed_and_a_command_without_a_picture_is_told() {
    let mut t = term();
    for keys in ["a=t,i=1", "a=t,i=1,s=1", "a=t,i=1,v=1", "a=t,i=1,s=1,v=1,f=7", "a=t,i=1,s=1,v=1,o=q"] {
        assert!(send(&mut t, keys, &[0; 4]).contains("EINVAL"), "{keys}");
    }
    for keys in ["a=p,i=9", "a=p,I=9", "a=f,i=9,s=1,v=1", "a=a,i=9,s=3", "a=c,i=9,r=1,c=1"] {
        assert!(send(&mut t, keys, &[0; 4]).contains("ENOENT"), "{keys}");
    }
    // Who gave no id hears nothing.
    assert_eq!(send(&mut t, "a=t,s=1,v=1", &[0; 3]) + &send(&mut t, "a=p", &[]) + &send(&mut t, "m=0", &[0; 4]), "");
}

#[test]
fn three_bytes_make_a_pixel_and_numbers_end_at_their_limit() {
    let mut t = term();
    send(&mut t, "a=t,i=4294967295,p=4294967295,f=24,s=2,v=1", &[1, 2, 3, 4, 5, 6]);
    assert_eq!(**t.graphics().image(u32::MAX).unwrap().frame().pixels, [1, 2, 3, 255, 4, 5, 6, 255]);
    assert_eq!(send(&mut t, "a=p,i=4294967295,p=4294967295,z=-2147483648", &[]), "\x1b_Gi=4294967295,p=4294967295;OK\x1b\\");
    assert_eq!((t.pictures(0..10)[0].0.id, t.pictures(0..10)[0].0.z), (u32::MAX, i32::MIN));
}
