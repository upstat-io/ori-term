use super::*;
use crate::cell::{Color, Flags, Underline};
use crate::palette::Slot;

fn term(rows: usize, columns: usize) -> Terminal {
    Terminal::new(Size { rows, columns }, 100)
}

fn run(rows: usize, columns: usize, input: &str) -> Terminal {
    let mut t = term(rows, columns);
    t.advance(input.as_bytes());
    t
}

fn screen(t: &Terminal) -> Vec<String> {
    (0..t.grid().size().rows).map(|r| t.grid().row(r).text(0..usize::MAX)).collect()
}

fn at(t: &Terminal) -> (usize, usize) {
    (t.cursor().row, t.cursor().column)
}

fn replies(input: &str) -> String {
    let mut t = run(5, 10, input);
    String::from_utf8(t.take_replies()).unwrap()
}

#[test]
fn wrapping_is_deferred_until_the_next_character() {
    let mut t = run(3, 4, "abcd");
    assert_eq!(at(&t), (0, 3));
    t.advance(b"\r\nx");
    assert_eq!(screen(&t), ["abcd", "x", ""]);
    let t = run(3, 4, "abcdef");
    assert_eq!(screen(&t), ["abcd", "ef", ""]);
    assert!(t.grid().row(0).wrapped);
    assert_eq!(screen(&run(3, 4, "\x1b[?7labcdef")), ["abcf", "", ""]);
}

#[test]
fn wide_characters_wrap_whole() {
    let t = run(3, 5, "abcd\u{4e2d}x");
    assert_eq!(screen(&t), ["abcd", "\u{4e2d}x", ""]);
    assert!(t.grid().row(0).cells()[4].flags.has(Flags::WRAP_SPACER));
}

#[test]
fn clusters_share_a_cell() {
    let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
    let bearded = "\u{1f9d4}\u{1f3ff}\u{200d}\u{2642}\u{fe0f}";
    let cloudy = "\u{1f636}\u{200d}\u{1f32b}\u{fe0f}";
    for (text, width) in [("e\u{301}", 1), (family, 2), (bearded, 2), (cloudy, 2), ("\u{1f1eb}\u{1f1f7}", 2), ("\u{2764}\u{fe0f}", 2), ("\u{1f44d}\u{1f3fd}", 2)] {
        let t = run(2, 10, &format!("{text}|"));
        assert_eq!(screen(&t)[0], format!("{text}|"));
        assert_eq!(at(&t), (0, width + 1), "{text}");
    }
    // A cursor movement ends the cluster.
    let t = run(2, 10, "\u{1f1eb}\x1b[C\x1b[D\u{1f1f7}");
    assert_eq!(t.grid().row(0).cells()[1].ch, '\u{1f1f7}');
}

#[test]
fn characters_take_the_columns_programs_count() {
    // A soft hyphen, a sign around a number, a Khmer sign, a circled number.
    for (text, width) in [("a\u{ad}", 2), ("\u{605}", 1), ("\u{17d8}", 1), ("\u{3248}", 2)] {
        assert_eq!(at(&run(2, 10, text)), (0, width), "{text:?}");
    }
    // A vowel sign and a tone mark: in the cell of a letter, and in their own after a blank.
    for (letter, mark, alone) in [("\u{b95}", "\u{bbe}", 1), ("\u{ac00}", "\u{302e}", 2)] {
        assert_eq!(at(&run(2, 10, &format!("{letter}{mark}"))), at(&run(2, 10, letter)));
        assert_eq!(at(&run(2, 10, &format!(" {mark}"))), (0, 1 + alone));
        assert_eq!(at(&run(2, 10, mark)), (0, alone));
    }
}

#[test]
fn scroll_region_and_origin_mode() {
    let t = run(4, 4, "a\r\nb\r\nc\r\nd\x1b[2;3r\x1b[3;1H\n");
    assert_eq!(screen(&t), ["a", "c", "", "d"]);
    let t = run(4, 4, "\x1b[2;3r\x1b[?6hx\x1b[9;1Hy");
    assert_eq!(screen(&t), ["", "x", "y", ""]);
}

#[test]
fn side_margins_bound_wrapping_and_scrolling() {
    let t = run(3, 6, "\x1b[?69h\x1b[2;4s\x1b[1;2Habcdefghijkl");
    assert_eq!(screen(&t), [" def", " ghi", " jkl"]);
    assert_eq!(t.grid().scrollback(), 0);
}

#[test]
fn insert_and_delete() {
    assert_eq!(screen(&run(1, 6, "abcdef\x1b[1;2H\x1b[2@"))[0], "a  bcd");
    assert_eq!(screen(&run(1, 6, "abcdef\x1b[1;2H\x1b[2P"))[0], "adef");
    assert_eq!(screen(&run(1, 6, "abc\x1b[1;1H\x1b[4hx"))[0], "xabc");
    assert_eq!(screen(&run(3, 2, "a\r\nb\r\nc\x1b[2;1H\x1b[L")), ["a", "", "b"]);
    let t = run(3, 2, "a\r\nb\r\nc\x1b[1;1H\x1b[M");
    assert_eq!((screen(&t), t.grid().scrollback()), (vec!["b".to_string(), "c".into(), String::new()], 0));
}

#[test]
fn erasing_uses_the_background_and_spares_protected_cells() {
    let t = run(2, 4, "abcd\x1b[41m\x1b[1;2H\x1b[K");
    assert_eq!(screen(&t)[0], "a");
    assert_eq!(t.grid().row(0).cells()[3].bg, Color::indexed(1));
    let t = run(1, 4, "a\x1b[1\"qb\x1b[0\"qc\x1b[?2K");
    assert_eq!(screen(&t)[0], " b");
}

#[test]
fn sgr_in_both_syntaxes() {
    let t = run(1, 9, "\x1b[1;4:3;38;2;1;2;3;48:5:7;58:2::9:8:7mx\x1b[22;24;39;49;59my\x1b[91;104mz");
    let row = t.grid().row(0);
    let x = row.cells()[0];
    assert!(x.flags.has(Flags::BOLD));
    assert_eq!(x.flags.underline(), Underline::Curly);
    assert_eq!((x.fg, x.bg), (Color::rgb(1, 2, 3), Color::indexed(7)));
    assert_eq!(row.extra(0).unwrap().underline_color, Color::rgb(9, 8, 7));
    assert_eq!((row.cells()[1].fg, row.cells()[1].flags), (Color::DEFAULT, Flags(0)));
    assert_eq!((row.cells()[2].fg, row.cells()[2].bg), (Color::indexed(9), Color::indexed(12)));
}

#[test]
fn alternate_screen_restores_the_primary_one() {
    let mut t = run(2, 4, "ab\x1b[?1049h\x1b[Hzz");
    assert_eq!(screen(&t), ["zz", ""]);
    t.advance(b"\x1b[?1049lc");
    assert_eq!(screen(&t), ["abc", ""]);
}

#[test]
fn line_drawing_tabs_and_repeat() {
    assert_eq!(screen(&run(1, 9, "\x1b(0lqk\x1b(Bq"))[0], "┌─┐q");
    assert_eq!(at(&run(1, 20, "a\tb\t")), (0, 16));
    assert_eq!(at(&run(1, 20, "\x1b[3g\x1b[1;5H\x1bH\r\t")), (0, 4));
    assert_eq!(screen(&run(1, 9, "ab\x1b[3b"))[0], "abbbb");
}

#[test]
fn reports() {
    assert_eq!(replies("ab\x1b[6n"), "\x1b[1;3R");
    assert_eq!(replies("\x1b[?2026$p\x1b[?2004h\x1b[?2004$p\x1b[?9999$p"), "\x1b[?2026;2$y\x1b[?2004;1$y\x1b[?9999;0$y");
    assert_eq!(replies("\x1b[1;4:3;31m\x1bP$qm\x1b\\"), "\x1bP1$r0;1;4:3;38:5:1m\x1b\\");
    assert_eq!(replies("\x1b[5 q\x1bP$q q\x1b\\"), "\x1bP1$r5 q\x1b\\");
    assert_eq!(replies("\x1bP+q436f;zz\x1b\\"), "\x1bP1+r436f=323536\x1b\\");
    assert_eq!(replies("\x1b[>1u\x1b[=4;2u\x1b[?u\x1b[<u\x1b[?u"), "\x1b[?5u\x1b[?0u");
    assert_eq!(replies("\x1b]11;#102030\x07\x1b]11;?\x07"), "\x1b]11;rgb:1010/2020/3030\x07");
    assert_eq!(replies("\x1b[?996n"), "\x1b[?997;1n");
}

#[test]
fn colours_reset_to_the_theme() {
    let mut t = run(1, 4, "\x1b]4;1;#010203;2;rgb:4/5/6\x1b\\");
    assert_eq!(t.palette().get(Slot::Indexed(1)), Some([1, 2, 3]));
    t.advance(b"\x1b]104;1\x1b\\");
    assert_eq!(t.palette().get(Slot::Indexed(1)), Palette::default().get(Slot::Indexed(1)));
    assert_eq!(t.palette().get(Slot::Indexed(2)), Some([0x44, 0x55, 0x66]));
}

#[test]
fn events_that_nobody_takes_stay_few_and_small() {
    let mut t = Terminal::new(Size { rows: 2, columns: 10 }, 0);
    t.advance(&b"\x07".repeat(100_000));
    assert_eq!(t.take_events().len(), 4096);
    let large = format!("\x1b]52;c;{}\x07", "QUFB".repeat(1 << 20));
    (0..20).for_each(|_| t.advance(large.as_bytes()));
    t.advance(b"\x1b]2;last\x07");
    let events = t.take_events();
    assert!((2..8).contains(&events.len()));
    assert_eq!(events.last(), Some(&Event::Title("last".into())));
}

#[test]
fn events_reach_the_owner() {
    let mut t = run(3, 20, "\x07\x1b]2;hi\x07\x1b]52;c;aGk\x07\x1b]9;4;1;50\x07\x1b]777;notify;T;B;C\x07\x1b]31337;x\x07");
    assert_eq!(
        t.take_events(),
        [
            Event::Bell(None),
            Event::Title("hi".into()),
            Event::ClipboardWrite { selection: "c".into(), data: b"hi".into() },
            Event::Progress(Some(Progress { state: ProgressState::Normal, percent: 50 })),
            Event::Notify(Box::new(Notice::new("T", "B;C"))),
            Event::Unhandled { kind: Sequence::Osc, data: b"31337;x".into() },
        ]
    );
}

#[test]
fn what_is_meant_for_others_is_neither_printed_nor_announced() {
    let mut t = run(2, 20, "\x1bkvim\x1b\\$ \x1bkzsh\x07x\x1b]9;12\x07\x1b]9;5\x1b\\\x1b]777;notify;warp://cli-agent;{}\x07");
    assert_eq!(t.take_events(), ["vim", "zsh"].map(|title| Event::Title(title.into())));
    assert_eq!(t.cursor().column, 3);
    t.advance(b"\x1b]9;progress;red;40\x07\x1b]9;progress;off\x07\x1b]9;13 tests failed\x07");
    assert_eq!(
        t.take_events(),
        [
            Event::Progress(Some(Progress { state: ProgressState::Error, percent: 40 })),
            Event::Progress(None),
            Event::Notify(Box::new(Notice::new("", "13 tests failed"))),
        ]
    );
}

/// Each case is a published hole in another terminal; see SECURITY.md.
#[test]
fn hostile_strings_cannot_reach_a_shell_or_grow_without_bound() {
    let mut t = run(2, 9, "\x1b]7;file:///a\u{9b}31m\u{85}b\x07\x1b]2;x\u{9d}y\x07\x1b]52;c$(id);?\x07\x1b]52;;?\x07");
    assert_eq!(
        t.take_events(),
        [
            Event::Directory("file:///a31mb".into()),
            Event::Title("xy".into()),
            Event::ClipboardRead { selection: "c".into(), bell: true },
        ]
    );
    let long = "a".repeat(1 << 20);
    let mut t = run(2, 9, &format!("\x1b]2;{long}\x07\x1b]8;;http://{long}\x07x"));
    assert!(t.title().len() <= 8 << 10);
    assert!(t.grid().row(0).extra(0).is_none());
    // Queries must never repeat program-chosen text.
    t.advance(b"\x1b[21t\x1b[20t\x05\x1bP$qrm -rf\x1b\\\x1bP+qzz;rm\x1b\\");
    assert_eq!(t.take_replies(), b"\x1bP0$r\x1b\\");
}

#[test]
fn hyperlinks_attach_to_cells_and_survive_sgr_reset() {
    let t = run(1, 9, "\x1b]8;id=a;https://x.y/;z\x1b\\l\x1b[0mm\x1b]8;;\x1b\\n");
    let link = |c| t.grid().row(0).extra(c).and_then(|e| e.link.as_ref()).map(|l| l.uri.as_str());
    assert_eq!([link(0), link(1), link(2)], [Some("https://x.y/;z"), Some("https://x.y/;z"), None]);
}

#[test]
fn command_marks_survive_a_reflow() {
    let mut t = run(6, 20, "\x1b]133;A\x07$ \x1b]133;B\x07false\r\n\x1b]133;C\x07out\r\n\x1b]133;D;1\x07");
    t.resize(Size { rows: 6, columns: 4 }, (8, 16));
    let marks: Vec<_> = (0..4).map(|r| (t.grid().row(r).mark, t.grid().row(r).exit)).collect();
    assert_eq!(marks, [(Mark::Prompt, Some(1)), (Mark::None, None), (Mark::Output, None), (Mark::None, None)]);
}

#[test]
fn a_prompt_drawn_anew_tells_no_end_of_what_is_run_there() {
    let prompt = "\r\x1b]133;D;0\x07\x1b]133;A;redraw=last\x07$ \x1b]133;B\x07";
    let mut t = run(6, 20, &format!("{prompt}{prompt}{prompt}sleep 9\r\n\x1b]133;C\x07"));
    assert_eq!((t.grid().row(0).mark, t.grid().row(0).exit), (Mark::Prompt, None));
    t.advance(b"out\r\n\x1b]133;D;3\x07\x1b]133;A\x07$ ");
    assert_eq!((t.grid().row(0).exit, t.grid().row(2).mark, t.grid().row(2).exit), (Some(3), Mark::Prompt, None));
}

#[test]
fn reset_restores_defaults_and_keeps_the_size() {
    let t = run(3, 7, "a\r\nb\r\nc\r\nd\x1b[?1049h\x1b[?25l\x1b[2;3r\x1b[31mx\x1bc");
    assert_eq!(screen(&t), ["", "", ""]);
    assert_eq!((t.grid().size(), t.grid().scrollback(), t.is_alternate()), (Size { rows: 3, columns: 7 }, 0, false));
    assert!(t.mode(Mode::CursorVisible));
}

/// No byte stream may panic or leave the cursor off the screen.
#[test]
fn random_input_holds_the_invariants() {
    const PIECES: &[&str] = &[
        "\x1b[", "\x1b]", "\x1bP", "\x1b_", "\x1b\\", "\x07", "\x1b", ";", ":", "?", ">", "$", "'", " ", "\"", "!", "0", "1", "2", "3", "7", "9",
        "69", "1049", "99999", "h", "l", "m", "r", "s", "u", "H", "J", "K", "L", "M", "P", "@", "S", "T", "X", "b", "v", "x", "z", "{", "}", "~",
        "\x1b_Ga=T,i=1,s=1,v=1,r=3;AAAAAA==\x1b\\", "\x1b_Ga=p,i=1,p=1,c=9\x1b\\", "\x1b_Ga=d,d=C\x1b\\",
        "\r", "\n", "\t", "\x08", "abc", "\u{4e2d}", "\u{1f468}", "\u{200d}", "\u{fe0f}", "\u{301}", "#8", "6", "c", "A", "D",
    ];
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for _ in 0..300 {
        let mut t = Terminal::new(Size { rows: 1 + next(6), columns: 2 + next(12) }, next(20));
        for step in 0..400 {
            t.advance(PIECES[next(PIECES.len())].as_bytes());
            if step % 50 == 49 {
                t.resize(Size { rows: 1 + next(6), columns: 1 + next(12) }, (8, 16));
            }
            let (size, cursor) = (t.grid().size(), t.cursor());
            assert!(cursor.row < size.rows && cursor.column < size.columns);
            assert!((0..size.rows).all(|r| t.grid().row(r).len() == size.columns));
            // A picture is held only as long as some row it is in.
            let rows = t.grid().numbers();
            assert_eq!(t.graphics().tops().len(), t.graphics().visible(rows).len());
        }
    }
}

#[test]
fn an_accent_on_an_empty_cell_goes_with_its_row() {
    let mut t = Terminal::new(Size { rows: 3, columns: 10 }, 0);
    // The row scrolls away and comes back as the last one, where something else has a link.
    t.advance("\x1b[1;7H\u{301}\x1b[3;1H\n\x1b]8;;http://a\x07a\x1b]8;;\x07".as_bytes());
    let row = t.grid().row(2);
    assert!(row.extra(0).is_some_and(|e| e.link.is_some()));
    assert!((1..10).all(|c| row.extra(c).is_none()));
}

#[test]
fn only_what_is_written_first_begins_where_the_cursor_was_sent() {
    let hebrew = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
    // Text that comes along that place later was not sent there, however its bytes arrive.
    for (input, placed) in [(format!("{hebrew} \x1b[1;8Habc"), Some(7)), (format!("{hebrew} \x1b[1;8H\r{hebrew} abcdef"), None)] {
        for size in [1, 11, input.len()] {
            let mut t = term(2, 20);
            input.as_bytes().chunks(size).for_each(|part| t.advance(part));
            let row = t.grid().row(0);
            assert_eq!((0..20).find(|&c| row.extra(c).is_some_and(|e| e.placed)), placed, "{input:?} by {size}");
        }
    }
}

/// What a screen shows, with `_` for the second column of a letter.
fn columns_of(t: &Terminal) -> Vec<String> {
    let grid = t.grid();
    let line = |n| {
        let row = grid.line(n).unwrap();
        let cell = |c: usize| if row.piece(c).start != c { "_".to_owned() } else { row.extra(c).and_then(|e| e.cluster.as_deref()).map_or(row.cells()[c].ch.to_string(), str::to_owned) };
        (0..row.len()).map(cell).collect::<String>().trim_end().to_owned()
    };
    grid.numbers().map(line).collect()
}

#[test]
fn each_letter_is_as_wide_for_who_takes_over() {
    let size = Size { rows: 3, columns: 6 };
    let sessions = [
        // No room for the second column, and no way to the next row.
        "\x1b[?7l123456\u{fe0f}",
        // Joined while that was asked for, and left as wide as it was when it was not.
        "\u{1f44d}\u{1f3fd}\x1b[?2027l\r\n9\u{fe0f}x\u{1f44d}\u{fe0e}",
        // One that ends a row and one that begins the next.
        "1234\u{1f1e9}\x1b[m\u{1f1ea}",
        // An accent where a wide letter had no room, and such a cell that moved.
        "12345\u{4e2d}\x1b[1;6H\x1b[1;7H\u{301}",
        "12345\u{4e2d}\x1b[1;1H\x1b[2P\x1b[1;6Hx",
        // A cursor that waits at a margin that is gone.
        "\x1b[?69h\x1b[1;3sabc\x1b[?69l",
    ];
    for session in sessions {
        let mut t = Terminal::new(size, 50);
        t.advance(session.as_bytes());
        let mut next = Terminal::new(size, 50);
        next.go_on(&t.again(50));
        assert_eq!((columns_of(&next), next.cursor()), (columns_of(&t), t.cursor()), "{session:?}");
        t.advance(b"z");
        next.advance(b"z");
        assert_eq!((columns_of(&next), next.cursor()), (columns_of(&t), t.cursor()), "{session:?}");
    }
}

#[test]
fn sessions_of_any_letters_go_on_elsewhere() {
    const PARTS: &[&str] = &[
        "a", "word ", "0123456789", "\u{4e2d}\u{6587}", "\u{250c}\u{2500}", "\u{2606}", "\u{24c2}", "\u{fe0f}", "\u{fe0e}", "\u{301}", "\u{200d}", "\u{1f44d}\u{1f3fd}", "\u{1f1e9}", "\u{5d0}\u{5d1}", "\r\n", "\r\n", "\r", "\t", "\x08", "\x1b[2;3H", "\x1b[4;9H",
        "\x1b[A", "\x1b[31m", "\x1b[m", "\x1b[K", "\x1b[J", "\x1b[L", "\x1b[2@", "\x1b[2P", "\x1b[4h", "\x1b[4l", "\x1b[?7l", "\x1b[?7h", "\x1b[?2027l", "\x1b[?2027h", "\x1b[3b", "\x1b(0qx\x1b(B", "\x1b[2;4r", "\x1b[r", "\x1b]66;s=2;ab\x07", "\x1b7", "\x1b8", "\x1b[?1049h",
        "\x1b[?1049l",
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut pick = |most: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 9) as usize % most
    };
    for _ in 0..4000 {
        let size = Size { rows: 1 + pick(6), columns: 2 + pick(20) };
        let parts: Vec<&str> = (0..pick(30)).map(|_| PARTS[pick(PARTS.len())]).collect();
        let mut t = Terminal::new(size, 50);
        t.advance(parts.concat().as_bytes());
        let mut next = Terminal::new(size, 50);
        next.go_on(&t.again(50));
        assert_eq!((columns_of(&next), next.cursor()), (columns_of(&t), t.cursor()), "{size:?} {parts:?}");
    }
}
