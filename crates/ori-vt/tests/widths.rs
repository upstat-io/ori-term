//! Characters that Unicode calls ambiguous in width, with one column and with two.

use ori_vt::Terminal;
use ori_vt::grid::Size;

const SIZE: Size = Size { rows: 5, columns: 10 };

fn screen(wide: bool, bytes: &str) -> Terminal {
    let mut t = Terminal::new(SIZE, 100);
    t.set_ambiguous_wide(wide);
    t.advance(bytes.as_bytes());
    t
}

/// The rows, with `_` for the second column of a letter.
fn rows(t: &Terminal) -> Vec<String> {
    let grid = t.grid();
    let line = |n| {
        let row = grid.line(n).unwrap();
        let cells = row.cells().iter().enumerate();
        let text: String = cells.map(|(c, cell)| if row.piece(c).start != c { "_".into() } else { row.extra(c).and_then(|e| e.cluster.as_deref()).map_or(cell.ch.to_string(), str::to_owned) }).collect();
        format!("{}{}", text.trim_end(), if row.wrapped { ">" } else { "" })
    };
    grid.numbers().map(line).collect()
}

fn asked(t: &mut Terminal) -> String {
    t.take_replies();
    t.advance(b"\x1b[6n");
    String::from_utf8(t.take_replies()).unwrap()
}

#[test]
fn a_program_that_asks_learns_how_wide_they_are() {
    for c in "\u{2606}\u{2460}\u{3b1}\u{250c}\u{44f}\u{201c}\u{2026}\u{d7}".chars() {
        assert_eq!(asked(&mut screen(false, &c.to_string())), "\x1b[1;2R", "{c}");
        assert_eq!(asked(&mut screen(true, &c.to_string())), "\x1b[1;3R", "{c}");
    }
    // What has a width of its own keeps it, as the signs of prompts do in the private area.
    for (c, columns) in [("a", 1), ("\u{e4}", 1), ("\u{e0b0}", 1), ("\u{f0001}", 1), ("\u{4e2d}", 2), ("\u{1f44d}", 2), ("e\u{301}", 1), ("\u{3b1}\u{301}", 2)] {
        assert_eq!(asked(&mut screen(true, c)), format!("\x1b[1;{}R", columns + 1), "{c}");
    }
}

#[test]
fn runs_and_letters_are_counted_alike() {
    let text = "a\u{3b1}b\u{2500}\u{2500}\u{4e2d}\u{2606}x\u{301}\u{44f}\u{e0b0}";
    assert_eq!(rows(&screen(false, text))[..2], ["a\u{3b1}b\u{2500}\u{2500}\u{4e2d}_\u{2606}x\u{301}\u{44f}>", "\u{e0b0}"]);
    assert_eq!(rows(&screen(true, text))[..2], ["a\u{3b1}_b\u{2500}_\u{2500}_\u{4e2d}_>", "\u{2606}_x\u{301}\u{44f}_\u{e0b0}"]);
    let mut parts = screen(true, "");
    text.chars().for_each(|c| parts.advance(c.to_string().as_bytes()));
    assert_eq!(rows(&parts), rows(&screen(true, text)));
}

#[test]
fn at_the_edge_they_go_to_the_next_row_whole() {
    let t = screen(true, "123456789\u{250c}\u{2500}");
    assert_eq!(rows(&t)[..2], ["123456789>", "\u{250c}_\u{2500}_"]);
    let mut wider = screen(true, "123456789\u{250c}\u{2500}");
    wider.resize(Size { columns: 14, ..SIZE }, (8, 16));
    assert_eq!(rows(&wider)[0], "123456789\u{250c}_\u{2500}_");
    let t = screen(true, "\x1b[?7l123456789\u{250c}");
    assert_eq!(rows(&t)[0], "123456789");
}

#[test]
fn a_letter_is_repeated_as_wide_as_it_is() {
    assert_eq!(rows(&screen(true, "\u{2500}\x1b[2b"))[0], "\u{2500}_\u{2500}_\u{2500}_");
    assert_eq!(rows(&screen(false, "\u{2500}\x1b[2b"))[0], "\u{2500}\u{2500}\u{2500}");
}

#[test]
fn letters_of_a_set_take_one_column_as_whoever_asks_for_it_counts() {
    let frame = "\x1b(0lqk\x1b(B";
    assert_eq!(rows(&screen(true, frame)), rows(&screen(false, frame)));
    assert_eq!(rows(&screen(true, "\x1b(0q\x1b[2b\x1b(B\u{2500}\x1b[b"))[0], "\u{2500}\u{2500}\u{2500}\u{2500}_\u{2500}_");
    // An accent that comes to one does not make it wider.
    assert_eq!(rows(&screen(true, "\x1b(0q\x1b(B\u{301}x"))[0], "\u{2500}\u{301}x");
}

#[test]
fn a_rectangle_is_filled_with_what_takes_one_column() {
    let fill = "\x1b[9472;1;1;2;3$x";
    assert_eq!(rows(&screen(false, fill))[..2], ["\u{2500}\u{2500}\u{2500}"; 2]);
    assert_eq!(rows(&screen(true, fill))[..2], [""; 2]);
}

#[test]
fn a_selector_makes_none_of_them_narrow() {
    assert_eq!(asked(&mut screen(true, "\u{24c2}\u{fe0e}")), "\x1b[1;3R");
    assert_eq!(asked(&mut screen(true, "\u{24c2}\u{fe0f}")), "\x1b[1;3R");
    assert_eq!(asked(&mut screen(false, "\u{24c2}\u{fe0f}")), "\x1b[1;3R");
}

#[test]
fn text_of_another_size_counts_the_same() {
    assert_eq!(asked(&mut screen(true, "\x1b]66;s=2;\u{3b1}\x07")), "\x1b[1;5R");
    assert_eq!(asked(&mut screen(false, "\x1b]66;s=2;\u{3b1}\x07")), "\x1b[1;3R");
    assert_eq!(asked(&mut screen(true, "\x1b]66;w=1;\u{3b1}\x07")), "\x1b[1;2R");
}

#[test]
fn what_stands_there_keeps_its_columns_when_the_choice_changes() {
    let mut t = screen(false, "\u{3b1}\u{2500}");
    t.set_ambiguous_wide(true);
    t.advance("\u{3b1}\u{301}\r\n\u{2500}".as_bytes());
    assert_eq!(rows(&t)[..2], ["\u{3b1}\u{2500}\u{3b1}\u{301}_", "\u{2500}_"]);
    t.advance(b"\x1bc");
    assert!(t.ambiguous_wide());
}

#[test]
fn whoever_takes_over_counts_alike_and_has_each_as_wide_as_it_was() {
    let (mut narrow, mut wide) = (screen(false, ""), screen(true, ""));
    assert_ne!(narrow.manner_key(), wide.manner_key());
    for (first, then) in [(false, true), (true, false), (true, true)] {
        for (text, more) in [("\u{3b1}\u{2606}x", "\u{2500}"), ("\u{3b1}\x1b7\r\n\u{24c2}\u{fe0f}\u{24c2}", "\u{301}"), ("12345678\u{2500}", "\x1b8\u{2606}"), ("123456789\u{2500}", "\u{301}\u{2606}"), ("\x1b(0qqq", "q\x1b(B\u{2500}")] {
            let mut t = screen(first, text);
            t.set_ambiguous_wide(then);
            t.advance(text.as_bytes());
            for own in [false, true] {
                let mut next = screen(own, "");
                next.go_on(&t.again(100));
                let mut last = screen(!own, "");
                last.go_on(&t.manner());
                assert_eq!((next.ambiguous_wide(), last.ambiguous_wide()), (then, then));
                assert_eq!((rows(&next), next.cursor()), (rows(&t), t.cursor()), "{first} {then} {text:?}");
                let mut t = { let mut same = screen(first, text); same.set_ambiguous_wide(then); same.advance(text.as_bytes()); same };
                t.advance(more.as_bytes());
                next.advance(more.as_bytes());
                assert_eq!((rows(&next), next.cursor()), (rows(&t), t.cursor()), "{first} {then} {text:?} {more:?}");
            }
            let mut later = screen(then, "");
            later.print_again(&t.written(100));
            assert_eq!(later.ambiguous_wide(), then);
            assert_eq!(rows(&later).join("\n").trim_end(), rows(&t).join("\n").trim_end(), "{first} {then} {text:?}");
        }
    }
}

#[test]
fn where_tables_differ_the_one_of_the_c_library_counts() {
    // Half a flag, a skin tone and a soft hyphen by themselves.
    for (text, columns) in [("\u{1f1e6}", 1), ("\u{1f1e6}\u{1f1e7}", 2), ("\u{1f3ff}", 2), ("a\u{ad}b", 3), ("\u{b94}\u{1b06}\u{1b08}\u{1b0a}\u{1b0c}", 5), ("\u{1b0e}\u{1b12}\u{11383}\u{1138e}\u{11391}", 5)] {
        assert_eq!(asked(&mut screen(false, text)), format!("\x1b[1;{}R", columns + 1), "{text:?}");
    }
    // Spacing marks join until two columns are full, and go on in cells of their own.
    let t = screen(false, "\u{e01}\u{e33}\u{e33}x");
    assert_eq!(rows(&t)[0], "\u{e01}\u{e33}_\u{e33}x");
    for (letter, mark) in [("\u{e81}", "\u{eb3}"), ("\u{ff76}", "\u{ff9e}"), ("\u{ff8a}", "\u{ff9f}")] {
        assert_eq!(rows(&screen(false, &format!("{letter}{mark}x")))[0], format!("{letter}{mark}_x"));
    }
}

#[test]
fn a_program_can_ask_how_letters_are_counted_and_change_it() {
    let family = "\u{1f468}\u{200d}\u{1f469}";
    let mut t = screen(false, family);
    assert_eq!(asked(&mut t), "\x1b[1;3R");
    for (sets, told, column) in [("\x1b[?2027l", 2, 5), ("\x1b[?2027h", 1, 3)] {
        t.advance(format!("{sets}\x1b[2J\x1b[H\x1b[?2027$p").as_bytes());
        assert_eq!(t.take_replies(), format!("\x1b[?2027;{told}$y").as_bytes());
        t.advance(family.as_bytes());
        assert_eq!(asked(&mut t), format!("\x1b[1;{column}R"));
    }
}

#[test]
fn a_width_that_a_program_gave_stays() {
    for more in ["\u{fe0f}", "\u{fe0e}", "\u{301}"] {
        for (text, column) in [("\x1b]66;w=1;\u{2764}\x07", 2), ("\x1b]66;w=2;\u{1f600}\x07", 3), ("\x1b]66;w=3;a\x07", 4)] {
            assert_eq!(asked(&mut screen(false, &format!("{text}{more}"))), format!("\x1b[1;{column}R"), "{text:?} {more:?}");
        }
    }
    // A mark that would widen the letter has a cell of its own.
    assert_eq!(rows(&screen(false, "\x1b]66;w=1;\u{e01}\x07\u{e33}"))[0], "\u{e01}\u{e33}");
    assert_eq!(rows(&screen(false, "\u{e01}\u{e33}"))[0], "\u{e01}\u{e33}_");
}

#[test]
fn a_letter_joins_the_one_before_it_only_where_nothing_came_between() {
    assert_eq!(rows(&screen(false, "\u{1f1e6}\u{1f1e7}"))[0], "\u{1f1e6}\u{1f1e7}_");
    assert_eq!(rows(&screen(false, "\u{1f1e6}\x1b[1;2H\u{1f1e7}"))[0], "\u{1f1e6}\u{1f1e7}");
    // What has no width goes to the letter on the left all the same, but not to the row above.
    assert_eq!(rows(&screen(false, "e\x1b[1;2H\u{301}"))[0], "e\u{301}");
    let t = screen(false, "0123456789a\x08\u{301}");
    assert_eq!(rows(&t)[..2], ["0123456789>", "a"]);
    assert_eq!(rows(&screen(false, "\u{301}\0\u{200d}x"))[0], "x");
}

#[test]
fn numbers_that_are_no_characters_leave_nothing() {
    let all = ('\0'..=char::MAX).filter(|c| matches!(c, '\u{fdd0}'..='\u{fdef}') || *c as u32 % 0x10000 >= 0xfffe);
    let text: String = all.flat_map(|c| ['a', c]).collect();
    let mut t = Terminal::new(Size { rows: 1, columns: 100 }, 0);
    t.advance(text.as_bytes());
    assert_eq!((rows(&t), asked(&mut t).as_str()), (vec!["a".repeat(66)], "\x1b[1;67R"));
    assert_eq!(rows(&screen(true, "\u{fffd}\u{ffff}\u{fdcf}\u{fdf0}"))[0], "\u{fffd}_\u{fdcf}\u{fdf0}");
    assert_eq!(rows(&screen(false, "\x1b[65535;1;1;2;3$x"))[0], "");
}

#[test]
fn no_program_is_heard_that_says_how_wide_they_are() {
    for said in ["9110;2", "1337;UnicodeVersion=8", "1337;UnicodeVersion=9", "1337;UnicodeVersion=push x", "1337;UnicodeVersion=pop x"] {
        let mut t = screen(false, &format!("\x1b]{said}\x07\u{3b1}"));
        assert!(!t.ambiguous_wide());
        assert_eq!(asked(&mut t), "\x1b[1;2R");
        t.advance("\u{1f600}".as_bytes());
        assert_eq!(asked(&mut t), "\x1b[1;4R", "{said}");
    }
}

/// Sessions of any kind, in which the choice changes now and then.
#[test]
fn sessions_go_on_elsewhere_and_come_in_any_pieces() {
    const PARTS: &[&str] = &[
        "a", "word ", "0123456789", "\u{4e2d}\u{6587}", "\u{3b1}\u{3b2}", "\u{250c}\u{2500}\u{2510}", "\u{2606}", "\u{2460}x", "\u{24c2}", "\u{fe0f}", "\u{fe0e}", "\u{301}", "\u{200d}", "\u{1f44d}\u{1f3fd}", "\u{5d0}\u{5d1}", "\r\n", "\r\n", "\r", "\t", "\x08", "\x1b[2;3H",
        "\x1b[4;9H", "\x1b[A", "\x1b[31m", "\x1b[m", "\x1b[K", "\x1b[J", "\x1b[L", "\x1b[2@", "\x1b[2P", "\x1b[4h", "\x1b[4l", "\x1b[?7l", "\x1b[?7h", "\x1b[?2027l", "\x1b[?2027h", "\x1b#6", "\x1b#5", "\x1b[3b", "\x1b(0qx\x1b(B", "\x1b[2;4r", "\x1b[r", "\x1b]66;s=2;\u{3b1}b\x07", "\x1b7", "\x1b8", "\x1b[?1049h", "\x1b[?1049l",
        "\x1b[9674;1;1;2;3$x", "wide", "narrow",
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut pick = |most: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 9) as usize % most
    };
    let feed = |t: &mut Terminal, part: &str, whole: bool| match part {
        "wide" | "narrow" => t.set_ambiguous_wide(part == "wide"),
        _ if whole => t.advance(part.as_bytes()),
        _ => part.as_bytes().iter().for_each(|b| t.advance(&[*b])),
    };
    for _ in 0..4000 {
        let size = Size { rows: 1 + pick(6), columns: 2 + pick(20) };
        let parts: Vec<&str> = (0..pick(30)).map(|_| PARTS[pick(PARTS.len())]).collect();
        let [mut whole, mut cut, mut next] = [true, true, false].map(|wide| {
            let mut t = Terminal::new(size, 50);
            t.set_ambiguous_wide(wide);
            t
        });
        for part in &parts {
            feed(&mut whole, part, true);
            feed(&mut cut, part, false);
        }
        assert_eq!((rows(&cut), cut.cursor()), (rows(&whole), whole.cursor()), "{size:?} {parts:?}");
        next.go_on(&whole.again(50));
        // Whether a row goes on is not told where it does not show.
        let rows = |t: &Terminal| rows(t).iter().map(|r| r.trim_end_matches('>').trim_end().to_owned()).collect::<Vec<_>>();
        assert_eq!((rows(&next), next.cursor(), next.ambiguous_wide()), (rows(&whole), whole.cursor(), whole.ambiguous_wide()), "{size:?} {parts:?}");
    }
}
