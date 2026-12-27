//! What each mode does, what is said of it, and that it survives being handed over.

use ori_vt::cell::Color;
use ori_vt::grid::Size;
use ori_vt::mode::{Mode, Space};
use ori_vt::terminal::Wish;
use ori_vt::{Event, Terminal};

const SIZE: Size = Size { rows: 3, columns: 8 };

fn after(bytes: &str) -> Terminal {
    let mut t = Terminal::new(SIZE, 10);
    t.advance(bytes.as_bytes());
    t
}

fn replies(t: &mut Terminal, bytes: &str) -> String {
    t.take_replies();
    t.advance(bytes.as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

/// What DECRQM says of a mode.
fn state(t: &mut Terminal, space: Space, number: u16) -> u8 {
    let mark = if space == Space::Dec { "?" } else { "" };
    let reply = replies(t, &format!("\x1b[{mark}{number}$p"));
    let state = reply.strip_prefix(&format!("\x1b[{mark}{number};")).and_then(|r| r.strip_suffix("$y"));
    state.unwrap_or_else(|| panic!("{reply:?} for {number}")).parse().unwrap()
}

fn screen(t: &Terminal) -> Vec<String> {
    (0..SIZE.rows).map(|r| t.grid().row(r).text(0..usize::MAX)).collect()
}

fn ground(t: &Terminal, row: usize) -> Color {
    t.grid().row(row).cells()[SIZE.columns - 1].bg
}

fn handed_over(t: &mut Terminal) -> Terminal {
    let mut next = Terminal::new(SIZE, 10);
    next.go_on(&t.again(10));
    next
}

#[test]
fn every_mode_is_set_reset_and_told() {
    for &(mode, space, number, first) in Mode::ALL {
        // It needs leave from another.
        let mut t = after("\x1b[?40h");
        let mark = if space == Space::Dec { "?" } else { "" };
        if mode != Mode::AllowColumns132 {
            assert_eq!(state(&mut t, space, number), if first { 1 } else { 2 }, "{mode:?} at first");
        }
        for (last, told) in [('h', 1), ('l', 2)] {
            t.advance(format!("\x1b[{mark}{number}{last}").as_bytes());
            assert_eq!((t.mode(mode), state(&mut t, space, number)), (told == 1, told), "{mode:?}");
        }
        t.advance(b"\x1bc");
        assert_eq!(t.mode(mode), first, "{mode:?} after a full reset");
    }
}

#[test]
fn modes_that_never_change_say_so_and_do_not() {
    let on = [(Space::Ansi, vec![6, 12, 21, 22]), (Space::Dec, vec![2, 60, 61, 1011, 1020, 1022, 1035, 1036, 1039])];
    let off = [
        (Space::Ansi, vec![1, 2, 3, 7, 9, 10, 11, 13, 14, 18]),
        (Space::Dec, vec![4, 10, 13, 14, 30, 34, 35, 36, 38, 41, 44, 46, 49, 50, 57, 59, 68, 73, 81, 90, 96, 98, 111, 112, 114, 115, 116]),
        (Space::Dec, vec![1010, 1014, 1021, 1023, 1034, 1043, 1050, 1051, 1052, 1053, 1060, 1061]),
    ];
    for (told, sets) in [(3, &on[..]), (4, &off[..])] {
        for (space, numbers) in sets {
            for &number in numbers {
                let mut t = after("ab\r\nc");
                let mark = if *space == Space::Dec { "?" } else { "" };
                for last in ["h", "l"] {
                    assert_eq!(replies(&mut t, &format!("\x1b[{mark}{number}{last}")), "");
                    assert_eq!(state(&mut t, *space, number), told, "{number}");
                }
                assert!(!t.has_events());
                assert_eq!((screen(&t), t.cursor().column), (vec!["ab".into(), "c".into(), String::new()], 1), "{number}");
            }
        }
    }
}

#[test]
fn a_number_is_changeable_or_fixed_but_not_both() {
    for space in [Space::Ansi, Space::Dec] {
        assert!((0..=u16::MAX).all(|n| Mode::find(space, n).is_none() || Mode::fixed(space, n).is_none()));
    }
}

/// What is said of the fixed ones that the core itself decides.
#[test]
fn fixed_modes_are_as_they_say() {
    // Text goes on after insertion, erasing takes protected characters, zero is one, styles add up.
    assert_eq!(screen(&after("abc\x1b[H\x1b[@x"))[0], "xabc");
    assert_eq!(screen(&after("a\x1b[1\"qb\x1b[2K"))[0], "");
    assert_eq!(after("\x1b[2;2H\x1b[0C").cursor().column, 2);
    assert_eq!(replies(&mut after("\x1b[1m\x1b[3m"), "\x1bP$qm\x1b\\"), "\x1bP1$r0;1;3m\x1b\\");
    // Emoji are wide, and what is unclear or private is not.
    assert_eq!(["😀", "§", "\u{e000}"].map(|c| after(c).cursor().column), [2, 1, 1]);
}

#[test]
fn modes_of_others_are_unknown_and_harmless() {
    let numbers = [
        200, 201, 437, 1012, 1155, 1337, 2028, 2029, 2030, 2032, 2034, 2508, 2509, 2510, 2521, 5151, 5152, 5523, 7400, 7401, 7402, 7403, 7700, 7727,
        7787, 7796, 8200, 8400, 8441, 8461, 8800, 8801, 8840, 19997, 77000, 77031, 77096, 737_769_u32,
    ];
    for number in numbers {
        let mut t = after("ab\r\nc");
        assert_eq!(replies(&mut t, &format!("\x1b[?{number}h\x1b[?{number}s\x1b[?{number}l\x1b[?{number}r")), "");
        assert_eq!((screen(&t), t.has_events()), (vec!["ab".into(), "c".into(), String::new()], false), "{number}");
        if let Ok(number) = u16::try_from(number) {
            assert_eq!(state(&mut t, Space::Dec, number), 0);
        }
    }
}

#[test]
fn a_change_of_width_can_leave_the_text() {
    let wide = |t: &mut Terminal| t.take_events().iter().any(|e| matches!(e, Event::Wish(Wish::Cells(s)) if s.columns == 132));
    let mut t = after("ab\x1b[2;3r\x1b[?40h\x1b[?3h");
    assert!(screen(&t)[0].is_empty() && wide(&mut t));
    let mut t = after("ab\x1b[2;3r\x1b[?40;95h\x1b[?3h");
    assert_eq!((screen(&t)[0].as_str(), t.cursor().row, t.cursor().column), ("ab", 0, 0));
    assert!(wide(&mut t));
    // The margins went all the same.
    assert_eq!(replies(&mut t, "\x1bP$qr\x1b\\"), "\x1bP1$r1;3r\x1b\\");
}

#[test]
fn erased_cells_can_take_the_usual_ground() {
    let usual = Color::default();
    let ways = ["\x1b[2J", "\x1b[K", "\x1b[8X", "\x1b[9P", "\x1b[9@", "\x1b[L", "\x1b[3M", "\x1b[S", "\x1b[T", "\x1b[$z", "\x1b[9'}", "\x1b[22J", "\x1b[3;1H\n\n\n"];
    for way in ways {
        let last = if way == "\x1b[S" || way == "\x1b[22J" { SIZE.rows - 1 } else { 0 };
        let last = if way.ends_with('\n') { SIZE.rows - 1 } else { last };
        assert_ne!(ground(&after(&format!("x\x1b[H\x1b[41m{way}")), last), usual, "{way:?}");
        assert_eq!(ground(&after(&format!("x\x1b[H\x1b[?117h\x1b[41m{way}")), last), usual, "{way:?}");
        assert_ne!(ground(&after(&format!("x\x1b[H\x1b[?117h\x1b[?117l\x1b[41m{way}")), last), usual, "{way:?}");
    }
}

#[test]
fn the_alternate_screen_can_be_refused() {
    for number in [47, 1047, 1049] {
        let mut t = after(&format!("ab\x1b[?1046l\x1b[?{number}hc"));
        assert!(!t.is_alternate() && screen(&t)[0] == "abc", "{number}");
        t.advance(format!("\x1b[?1046h\x1b[?{number}h").as_bytes());
        assert!(t.is_alternate());
        // Who is there when it is refused comes back.
        t.advance(b"\x1b[?1046l");
        assert!(!t.is_alternate() && screen(&t)[0] == "abc");
    }
}

#[test]
fn the_alternate_screen_is_cleared_on_leaving_too() {
    for number in [1047, 1049] {
        let t = after(&format!("\x1b[?{number}hALT\x1b[?{number}l\x1b[?47h"));
        assert!(t.is_alternate() && screen(&t).iter().all(String::is_empty), "{number}");
    }
}

#[test]
fn each_mode_has_one_saved_value() {
    // Saved twice, only the last counts, however often it is restored.
    let mut t = after("\x1b[?1h\x1b[?1s\x1b[?1l\x1b[?1s\x1b[?1h\x1b[?1r");
    assert!(!t.mode(Mode::CursorKeys));
    t.advance(b"\x1b[?1h\x1b[?1r");
    assert!(!t.mode(Mode::CursorKeys));
}

#[test]
fn which_screen_is_on_show_can_be_saved() {
    for number in [47, 1047, 1049] {
        let mut t = after(&format!("ab\x1b[?{number}s\x1b[?{number}h\x1b[?{number}r"));
        assert!(!t.is_alternate() && screen(&t)[0] == "ab", "{number}");
        t.advance(format!("\x1b[?{number}h\x1b[?{number}s\x1b[?{number}l").as_bytes());
        for t in [&mut handed_over(&mut t), &mut t] {
            t.advance(format!("\x1b[?{number}r").as_bytes());
            assert!(t.is_alternate(), "{number}");
        }
    }
}

/// Each number with whether it clears the other screen, and whether it brings the cursor back.
#[test]
fn numbers_that_switch_screens_are_set_told_saved_and_restored_alike() {
    for (number, clears, brings_back) in [(47, false, false), (1047, true, false), (1049, true, true)] {
        let mut t = after("ab\x1b[2;3H");
        let does = |t: &mut Terminal, what: &str| {
            t.advance(format!("\x1b[?{number}{what}").as_bytes());
            let told = [47, 1047, 1049].map(|n| state(t, Space::Dec, n));
            assert_eq!(told, [if t.is_alternate() { 1 } else { 2 }; 3], "{number}{what}");
            t.is_alternate()
        };
        assert!(!does(&mut t, "s") && does(&mut t, "h"));
        t.advance(b"X\x1b[3;5H");
        // One that is there already is not gone to again, and its cursor not saved.
        assert!(does(&mut t, "h") && screen(&t)[1] == "  X");
        assert!(!does(&mut t, "r") && screen(&t)[0] == "ab", "{number}");
        let place = (t.cursor().row, t.cursor().column);
        assert_eq!(place, if brings_back { (1, 2) } else { (2, 4) }, "{number}");
        t.advance(b"\x1b[H");
        assert!(!does(&mut t, "l") && (t.cursor().row, t.cursor().column) == (0, 0), "{number}");
        t.advance(b"\x1b[?47h");
        assert_eq!(screen(&t)[1].is_empty(), clears, "{number}");
        assert!(does(&mut t, "s") && !does(&mut t, "l") && does(&mut t, "r"));
        // Where nothing is to be restored nothing is touched, on the status line neither.
        let page = screen(&after(&format!("e\x1b[?{number}r\u{301}")))[0].clone();
        let t = after(&format!("\x1b[2$~\x1b[1$}}e\x1b[?{number}r\u{301}"));
        assert_eq!(t.status_line().unwrap().row(0).text(0..usize::MAX), page, "{number}");
    }
}

/// Neither is one of the modes that are saved.
#[test]
fn the_cursor_and_what_the_view_follows_are_set_and_told_but_not_saved() {
    let mut t = after("\x1b[2;3H\x1b[?1048h\x1b[?1048s\x1b[H\x1b[?1048r");
    assert_eq!((t.cursor().row, t.cursor().column), (0, 0));
    t.advance(b"\x1b[?1046l\x1b[?1048l");
    assert_eq!((t.cursor().row, t.cursor().column), (1, 2));
    let mut t = after("");
    for (sent, told) in [("", 1), ("\x1b[?64l", 2), ("\x1b[?64s\x1b[?64h", 1), ("\x1b[?64r", 1)] {
        t.advance(sent.as_bytes());
        assert_eq!(state(&mut t, Space::Dec, 64), told, "{sent:?}");
    }
    // The same numbers without a mark are others.
    assert!([47, 64, 1047, 1048, 1049].iter().all(|n| state(&mut t, Space::Ansi, *n) == 0));
}

#[test]
fn whether_the_cursor_was_saved_is_told() {
    let mut t = after("");
    assert_eq!(state(&mut t, Space::Dec, 1048), 2);
    t.advance(b"\x1b[?1048h");
    assert_eq!(state(&mut t, Space::Dec, 1048), 1);
}

#[test]
fn all_modes_and_what_was_saved_of_them_are_handed_over() {
    let private = || Mode::ALL.iter().filter(|m| m.1 == Space::Dec && m.0 != Mode::Columns132);
    let flip = |on: bool| if on { 'l' } else { 'h' };
    let set: String = private().map(|m| format!("\x1b[?{}{}", m.2, flip(m.3))).collect();
    // Each is saved while it is on, though some then go off for the next.
    let saved: String = private().map(|m| format!("\x1b[?{0}{1}\x1b[?{0}s", m.2, flip(m.3))).collect();
    let restored: String = private().map(|m| format!("\x1b[?{}r", m.2)).collect();
    for setup in [set, saved] {
        let mut t = after(&setup);
        let mut next = handed_over(&mut t);
        let mut most = 0;
        for more in ["", &restored] {
            t.advance(more.as_bytes());
            next.advance(more.as_bytes());
            assert!(Mode::ALL.iter().all(|m| t.mode(m.0) == next.mode(m.0)));
            most = most.max(private().filter(|m| t.mode(m.0) != m.3).count());
        }
        assert!(most > 25, "{most}");
    }
}

#[test]
fn a_soft_reset_leaves_the_text_and_puts_the_rest_right() {
    let mut t = after("ab\x1b7\x1b[?1;6;66h\x1b[?25;7l\x1b[4h\x1b[2;3r\x1b)0\x0e\x1b[1;41m\x1b[1\"q\x1b[!p");
    assert_eq!(screen(&t)[0], "ab");
    assert!(t.mode(Mode::CursorVisible) && t.mode(Mode::AutoWrap));
    assert!([Mode::Insert, Mode::Origin, Mode::CursorKeys, Mode::KeypadApplication].iter().all(|m| !t.mode(*m)));
    assert_eq!(replies(&mut t, "\x1bP$qr\x1b\\\x1bP$qm\x1b\\\x1bP$q\"q\x1b\\"), "\x1bP1$r1;3r\x1b\\\x1bP1$r0m\x1b\\\x1bP1$r0\"q\x1b\\");
    // The saved cursor is at home, and letters are letters again.
    t.advance(b"\x1b8q");
    assert_eq!(screen(&t)[0], "qb");
}

#[test]
fn a_full_stack_of_titles_forgets_the_oldest() {
    let mut t = after("");
    (0..20).for_each(|n| t.advance(format!("\x1b]2;{n}\x07\x1b[22t").as_bytes()));
    t.advance(b"\x1b]2;now\x07");
    let back: Vec<String> = (0..18).map(|_| { t.advance(b"\x1b[23t"); t.title().to_string() }).collect();
    let wanted: Vec<String> = (4..20).rev().chain([4, 4]).map(|n| n.to_string()).collect();
    assert_eq!(back, wanted);
}

#[test]
fn a_cursor_that_waits_at_a_margin_wraps_even_if_the_margin_is_gone() {
    for goes in ["", "\x1b[?69l", "\x1b7\x1b[2;6s\x1b8", "\x1b7\x1b[?69l\x1b8", "\x1b7\x1b[1;8s\x1b8\x1b[?6h\x1b8"] {
        let mut t = after(&format!("\x1b[?69h\x1b[1;3sabc{goes}"));
        let mut next = Terminal::new(SIZE, 10);
        next.go_on(&t.again(10));
        for t in [&mut t, &mut next] {
            t.advance(b"d");
            let rows = [0, 1].map(|r| t.grid().row(r).text(0..8).trim().to_string());
            assert_eq!(rows, ["abc", "d"], "{goes:?}");
        }
    }
}

#[test]
fn the_bell_and_the_way_of_sums_are_handed_over() {
    let sum = |t: &mut Terminal| {
        t.give_sums(true);
        replies(t, "\x1b[1;1;1;1;1;8*y")
    };
    let bell = |t: &mut Terminal| {
        t.take_events();
        t.advance(b"\x07");
        format!("{:?}", t.take_events())
    };
    let usual = (sum(&mut after("\x1b[1mabc")), bell(&mut after("")));
    for (asked, differs) in [("\x1b[1#y", (true, false)), ("\x1b[1 t", (false, true)), ("\x1b[3 t\x1b[10;20]", (false, true)), ("\x1b[10;1]\x1b[11;70]\x1b[3#y", (true, true)), ("\x1b[10;0]", (false, true))] {
        let mut t = after(&format!("\x1b[1mabc{asked}"));
        let mut next = Terminal::new(SIZE, 10);
        next.go_on(&t.again(10));
        let is = (sum(&mut t), bell(&mut t));
        assert_eq!((sum(&mut next), bell(&mut next)), is, "{asked:?}");
        assert_eq!((is.0 != usual.0, is.1 != usual.1), differs, "{asked:?}");
    }
}

#[test]
fn what_a_program_wants_of_the_mouse_is_kept_and_handed_over() {
    for (bytes, shift, pointer) in [
        ("", false, None),
        ("\x1b[>1s", true, None),
        ("\x1b[>1s\x1b[>2s\x1b[>3s", true, None),
        ("\x1b[>1s\x1b[>0s", false, None),
        ("\x1b[>1s\x1b[>s", false, None),
        ("\x1b[>0p", false, Some(0)),
        ("\x1b[>3p\x1b[>4p", false, Some(3)),
        ("\x1b[>2p\x1b[>p", false, None),
        ("\x1b[>1s\x1b[>2p\x1b[!p", true, Some(2)),
        ("\x1b[>1s\x1b[>2p\x1bc", false, None),
    ] {
        let mut t = after(bytes);
        let mut next = Terminal::new(SIZE, 10);
        next.go_on(&t.again(10));
        let mut alike = Terminal::new(SIZE, 10);
        alike.go_on(&t.manner());
        for t in [&t, &next, &alike] {
            assert_eq!((t.wants_shift(), t.hides_pointer()), (shift, pointer), "{bytes:?}");
        }
        assert_eq!(t.manner_key() != after("").manner_key(), shift || pointer.is_some(), "{bytes:?}");
    }
}
