//! Small things that programs rely on: what they put aside, ask for and are told.

use ori_vt::Terminal;
use ori_vt::cell::{Cell, Color, Flags, Pen, Underline};
use ori_vt::grid::Size;
use ori_vt::input::{Key, KeyEvent, Mods, Named, key};
use ori_vt::mode::Mode;
use ori_vt::terminal::{CursorShape, FEATURES};

const SIZE: Size = Size { rows: 4, columns: 10 };

fn after(bytes: &str) -> Terminal {
    let mut t = Terminal::new(SIZE, 20);
    t.advance(bytes.as_bytes());
    t
}

fn replies(t: &mut Terminal, bytes: &str) -> String {
    t.take_replies();
    t.advance(bytes.as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

fn handed_over(t: &mut Terminal) -> Terminal {
    let mut next = Terminal::new(SIZE, 20);
    next.go_on(&t.again(20));
    next
}

fn rows(t: &Terminal) -> Vec<String> {
    t.grid().numbers().map(|n| t.grid().line(n).unwrap().text(0..usize::MAX)).collect()
}

/// The looks that a letter gets now: its colours, its flags and the colour of its underline.
fn letter(t: &mut Terminal) -> (Pen, Color) {
    t.advance(b"\r\x1b[Kx");
    let row = t.grid().row(t.cursor().row);
    let Cell { fg, bg, flags, .. } = row.cells()[0];
    (Pen { fg, bg, flags, ..Pen::default() }, row.extra(0).map_or(Color::DEFAULT, |e| e.underline_color))
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02X}")).collect()
}

/// What XTGETTCAP says of a name: nothing, or what it stands for.
fn capability(t: &mut Terminal, name: &str) -> Option<String> {
    let reply = replies(t, &format!("\x1bP+q{}\x1b\\", hex(name)));
    if reply == format!("\x1bP0+r{}\x1b\\", hex(name)) {
        return None;
    }
    let value = reply.strip_prefix(&format!("\x1bP1+r{}", hex(name))).and_then(|r| r.strip_suffix("\x1b\\")).unwrap_or_else(|| panic!("{reply:?}"));
    let value = value.strip_prefix('=').unwrap_or("");
    Some((0..value.len()).step_by(2).map(|i| u8::from_str_radix(&value[i..i + 2], 16).unwrap() as char).collect())
}

const MANY: &str = "\x1b[1;2;3;4:3;5;7;8;9;53;31;44;58:5:6m";
const OTHERS: &str = "\x1b[0;21;32;45;58:5:7m";

#[test]
fn attributes_are_put_aside_and_given_back() {
    for (push, pop) in [("\x1b[#{", "\x1b[#}"), ("\x1b[#p", "\x1b[#q")] {
        let mut t = after(&format!("{MANY}{push}"));
        let was = letter(&mut t);
        t.advance(OTHERS.as_bytes());
        assert_ne!(letter(&mut t), was);
        t.advance(pop.as_bytes());
        assert_eq!(letter(&mut t), was);
        // Nothing is left to give back.
        t.advance(format!("{OTHERS}{pop}").as_bytes());
        assert_ne!(letter(&mut t), was);
    }
}

#[test]
fn only_the_attributes_that_were_named_are_given_back() {
    let flags = [(1, Flags::BOLD), (2, Flags::FAINT), (3, Flags::ITALIC), (5, Flags::BLINK), (7, Flags::REVERSE), (8, Flags::HIDDEN), (9, Flags::STRIKE)];
    for (number, flag) in flags {
        let mut t = after(&format!("{MANY}\x1b[{number}#{{\x1b[m\x1b[#}}"));
        let cell = letter(&mut t).0;
        assert_eq!((cell.fg, cell.bg, cell.flags), (Color::DEFAULT, Color::DEFAULT, flag), "{number}");
    }
    for number in [4, 21] {
        let (cell, color) = letter(&mut after(&format!("{MANY}\x1b[{number}#{{\x1b[m\x1b[#}}")));
        assert_eq!((cell.flags.underline(), cell.fg, color), (Underline::Curly, Color::DEFAULT, Color::DEFAULT), "{number}");
    }
    let colors = |numbers: &str| {
        let cell = letter(&mut after(&format!("{MANY}\x1b[{numbers}#{{{OTHERS}\x1b[#}}"))).0;
        (cell.fg, cell.bg, cell.flags.has(Flags::BOLD))
    };
    let (red, green, blue, magenta) = (Color::indexed(1), Color::indexed(2), Color::indexed(4), Color::indexed(5));
    assert_eq!([colors("30"), colors("31"), colors("1;31"), colors("99")], [(red, magenta, false), (green, blue, false), (green, blue, true), (green, magenta, false)]);
}

#[test]
fn ten_sets_of_attributes_are_kept_and_the_outer_ones_stay() {
    let mut t = after("");
    (0..300).for_each(|n| t.advance(format!("\x1b[38:5:{}m\x1b[#{{", n % 256).as_bytes()));
    let mut next = handed_over(&mut t);
    for t in [&mut t, &mut next] {
        t.advance(b"\x1b[m");
        // Those beyond the tenth give nothing back. No more than 255 of them are counted.
        for _ in 0..255 {
            t.advance(b"\x1b[#}");
            assert_eq!(letter(t).0.fg, Color::DEFAULT);
        }
        for n in (0..10).rev() {
            t.advance(b"\x1b[#}");
            assert_eq!(letter(t).0.fg, Color::indexed(n));
        }
    }
    // A link is no attribute.
    let mut t = after("\x1b]8;;http://a\x07\x1b[#{\x1b]8;;\x07\x1b[#}x");
    assert!(t.grid().row(0).extra(0).is_none());
    let mut next = handed_over(&mut after(&format!("{MANY}\x1b[1;30#{{\x1b[m")));
    next.advance(b"\x1b[#}");
    t.advance(b"\x1b[1;31m");
    assert_eq!(letter(&mut next).0, letter(&mut t).0);
}

#[test]
fn bold_and_faint_end_apart() {
    let flags = |more: &str| letter(&mut after(&format!("\x1b[1;2;3m{more}"))).0.flags;
    assert_eq!(flags("\x1b[221m"), Flags::FAINT.with(Flags::ITALIC));
    assert_eq!(flags("\x1b[222m"), Flags::BOLD.with(Flags::ITALIC));
    assert_eq!(flags("\x1b[22m"), Flags::ITALIC);
}

#[test]
fn colours_come_in_all_ways_of_t416() {
    let color = |spec: &str| {
        let (cell, line) = letter(&mut after(&format!("\x1b[31;42;4;58:5:3m\x1b[38:{spec};48:{spec};58:{spec}m")));
        (cell.fg, cell.bg, line)
    };
    let all = |r, g, b| (Color::rgb(r, g, b), Color::rgb(r, g, b), Color::rgb(r, g, b));
    let same = (Color::indexed(1), Color::indexed(2), Color::indexed(3));
    for (spec, wanted) in [
        ("3::0:255:55", all(255, 0, 200)),
        ("3:0:255:55", all(255, 0, 200)),
        ("4::0:255:55:0", all(255, 0, 200)),
        ("4:0:255:55:0", all(255, 0, 200)),
        ("4::0:0:0:255", all(0, 0, 0)),
        ("4::0:255:0:155", all(100, 0, 100)),
        ("6::1:2:3:4", all(1, 2, 3)),
        ("6:1:2:3:4", all(1, 2, 3)),
        // With a tolerance and the space that is measured in.
        ("2:0:1:2:3::9:1", all(1, 2, 3)),
        ("3:0:254:253:252::9:1", all(1, 2, 3)),
        ("4:0:254:253:252:0:9:1", all(1, 2, 3)),
        ("1", (Color::DEFAULT, Color::DEFAULT, Color::DEFAULT)),
        ("0", (Color::DEFAULT, same.1, same.2)),
        ("3::256:0:0", same),
        ("6::1:2", same),
        ("3", same),
        ("7:1:2:3", same),
    ] {
        assert_eq!(color(spec), wanted, "{spec}");
    }
}

#[test]
fn each_underline_has_its_number() {
    use Underline::*;
    for (n, wanted) in [None, Single, Double, Curly, Dotted, Dashed].into_iter().enumerate() {
        assert_eq!(letter(&mut after(&format!("\x1b[4m\x1b[4:{n}m"))).0.flags.underline(), wanted);
    }
}

#[test]
fn cells_that_become_free_take_the_background_of_now() {
    for (what, at) in [
        ("\x1b[2J", (0, 0)),
        ("\x1b[K", (1, 9)),
        ("\x1b[1K", (1, 0)),
        ("\x1b[3X", (1, 2)),
        ("\x1b[2@", (1, 1)),
        ("\x1b[2P", (1, 9)),
        ("\x1b[L", (1, 0)),
        ("\x1b[M", (3, 0)),
        ("\x1b[S", (3, 0)),
        ("\x1b[T", (0, 0)),
        ("\x1b[ @", (0, 9)),
        ("\x1b[ A", (0, 0)),
        ("\x1b[H\x1bM", (0, 0)),
        ("\x1b[4H\n", (3, 0)),
    ] {
        let t = after(&format!("{}\x1b[2;2H\x1b[44;1m{what}", "abcdefghij".repeat(4)));
        let cell = t.grid().row(at.0).cells()[at.1];
        assert_eq!((cell.ch, cell.fg, cell.bg, cell.flags), (Cell::default().ch, Color::DEFAULT, Color::indexed(4), Flags(0)), "{what:?}");
    }
}

#[test]
fn every_style_of_the_cursor_has_its_number() {
    use CursorShape::*;
    let style = |t: &Terminal| (t.cursor_shape(), t.mode(Mode::CursorBlink));
    for (number, wanted) in [(1, (Block, true)), (2, (Block, false)), (3, (Underline, true)), (4, (Underline, false)), (5, (Bar, true)), (6, (Bar, false))] {
        let mut t = after(&format!("\x1b[{number} q"));
        assert_eq!(style(&t), wanted);
        assert_eq!(replies(&mut t, "\x1bP$q q\x1b\\"), format!("\x1bP1$r{number} q\x1b\\"));
    }
    // As it was before any program.
    for back in ["\x1b[0 q", "\x1b[ q", "\x1b[7 q"] {
        assert_eq!(style(&after(&format!("\x1b[5 q{back}"))), style(&after("")), "{back:?}");
    }
    assert_eq!(style(&after("\x1b[5 q\x1b[8 q")), (Bar, true));
}

#[test]
fn the_options_of_keys_are_told_as_they_are() {
    let mut t = after("");
    let told = |t: &mut Terminal, last: &str| replies(t, &(0..=8).map(|n| format!("\x1b[{}{n}{}", &last[..1], &last[1..])).collect::<String>()).replace("\x1b[>", " ");
    assert_eq!(told(&mut t, "?m"), " 0;0m 1;2m 2;2m 3;0m 4;0m 6;0m 7;0m");
    assert_eq!(told(&mut t, ">g"), " 0f 1f 2f 3f 4f 6f 7f");
    t.advance(b"\x1b[>4;2m\x1b[>4;1f\x1b[>1;0m\x1b[>1;1f");
    assert_eq!(told(&mut t, "?m"), " 0;0m 1;2m 2;2m 3;0m 4;2m 6;0m 7;0m");
    assert_eq!(told(&mut t, ">g"), " 0f 1f 2f 3f 4;1f 6f 7f");
    // Function keys are what is meant without a number, and are as they are.
    for (off, level) in [("\x1b[>n", 2), ("\x1b[>1n", 2), ("\x1b[>4n", 0), ("\x1b[>m", 0), ("\x1b[>4m", 0)] {
        t.advance(format!("\x1b[>4;2:1m{off}").as_bytes());
        assert_eq!(t.modify_other_keys().level, level, "{off:?}");
        assert!(level == 2 || off.ends_with('n') || t.modify_other_keys().except == Mods(0));
    }
    t.advance(b"\x1b[>4;1f\x1b[>f");
    assert!(!t.modify_other_keys().short);
}

#[test]
fn the_place_in_the_stack_of_titles_and_the_margins_are_told() {
    let mut t = after("\x1b[22t\x1b[22t\x1b[23t\x1b[22t");
    assert_eq!(replies(&mut t, "\x1b[#S"), "\x1b[2;16#S");
    // A return goes to the left margin, and stays so.
    assert_eq!(replies(&mut t, "\x1b[?e\x1b[>0e\x1b[>2;4e\x1b[?e"), "\x1b[>0;1e".repeat(2));
    t.advance(b"\x1b[?69h\x1b[3;8s\x1b[1;6H\r");
    assert_eq!(t.cursor().column, 2);
}

#[test]
fn what_programs_look_up_is_there_under_its_name() {
    let mut t = after("");
    for (name, value) in [
        ("TN", "xterm-256color"),
        ("name", "xterm-256color"),
        ("Co", "256"),
        ("colors", "256"),
        ("RGB", "8/8/8"),
        ("Tc", ""),
        ("XF", ""),
        ("Smulx", "\x1b[4:%p1%dm"),
        ("Smol", "\x1b[53m"),
        ("Ss", "\x1b[%p1%d q"),
        ("Se", "\x1b[2 q"),
        ("Cs", "\x1b]12;%p1%s\x07"),
        ("Cr", "\x1b]112\x07"),
        ("Ms", "\x1b]52;%p1%s;%p2%s\x07"),
        ("BE", "\x1b[?2004h"),
        ("BD", "\x1b[?2004l"),
        ("PS", "\x1b[200~"),
        ("PE", "\x1b[201~"),
        ("kxIN", "\x1b[I"),
        ("kxOUT", "\x1b[O"),
        ("E3", "\x1b[3J"),
        ("tsl", "\x1b]2;"),
        ("fsl", "\x07"),
        ("dsl", "\x1b]2;\x07"),
        ("kitty-query-name", "ori-term"),
        ("kitty-query-version", env!("CARGO_PKG_VERSION")),
        ("kitty-query-os_name", std::env::consts::OS),
    ] {
        assert_eq!(capability(&mut t, name).as_deref(), Some(value), "{name}");
    }
    assert!(capability(&mut t, "Setulc").unwrap().starts_with("\x1b[58:2::"));
    assert!(capability(&mut t, "Sync").unwrap().starts_with("\x1b[?2026"));
    assert!(["Linux", "Darwin", "Windows"].contains(&&*capability(&mut t, "query-os-name").unwrap()));
    // A name has to be whole, and what only a window knows is not made up.
    for name in ["TN name", "T", "", "kitty-query-font_size", "kitty-query-dpi_x"] {
        assert!(name.is_empty() || capability(&mut t, name).is_none(), "{name}");
    }
    t.advance(b"\x1b]10;#010203\x07\x1b]11;#fffefd\x07");
    assert_eq!([capability(&mut t, "kitty-query-foreground"), capability(&mut t, "kitty-query-background")], [Some("#010203".into()), Some("#fffefd".into())]);
}

#[test]
fn the_keys_that_are_looked_up_are_those_that_are_sent() {
    use Named::*;
    let mut t = after("\x1b[?1h");
    for (names, named, mods) in [
        ("kcuu1 ku", Up, 0),
        ("kcud1 kd", Down, 0),
        ("kcuf1 kr", Right, 0),
        ("kcub1 kl", Left, 0),
        ("khome kh", Home, 0),
        ("kend @7", End, 0),
        ("kf1 k1", F1, 0),
        ("kf2 k2", F2, 0),
        ("kf3 k3", F3, 0),
        ("kf4 k4", F4, 0),
        ("kf5 k5", F5, 0),
        ("kf6 k6", F6, 0),
        ("kf7 k7", F7, 0),
        ("kf8 k8", F8, 0),
        ("kf9 k9", F9, 0),
        ("kf10 k;", F10, 0),
        ("kf11 F1", F11, 0),
        ("kf12 F2", F12, 0),
        ("kich1 kI", Insert, 0),
        ("kdch1 kD", Delete, 0),
        ("kpp kP", PageUp, 0),
        ("knp kN", PageDown, 0),
        ("kbs kb", Backspace, 0),
        ("kcbt kB", Tab, 1),
        ("kri", Up, 1),
        ("kind", Down, 1),
        ("kRIT %i", Right, 1),
        ("kLFT #4", Left, 1),
        ("kHOM #2", Home, 1),
        ("kEND *7", End, 1),
        ("kIC #3", Insert, 1),
        ("kDC *4", Delete, 1),
    ] {
        let sent = String::from_utf8(key(&t, &KeyEvent::new(Key::Named(named), Mods(mods)))).unwrap();
        for name in names.split(' ') {
            assert_eq!(capability(&mut t, name).as_ref(), Some(&sent), "{name}");
        }
    }
}

#[test]
fn answers_about_names_are_bounded_and_carry_only_digits() {
    let mut t = after("");
    let name = hex(&"x".repeat(128));
    assert_eq!(replies(&mut t, &format!("\x1bP+q{name}\x1b\\")), format!("\x1bP0+r{name}\x1b\\"));
    assert_eq!(replies(&mut t, &format!("\x1bP+q{name}78\x1b\\")), "");
    assert_eq!(replies(&mut t, &format!("\x1bP+q{}\x1b\\", "78;".repeat(1000))).matches("\x1bP0+r78").count(), 64);
    // There are no resources of xterm.
    assert_eq!(replies(&mut t, &format!("\x1bP+Q{};7;zz;0a\x1b\\", hex("font"))), format!("\x1bP0+R{}\x1b\\\x1bP0+R0a\x1b\\", hex("font")));
    assert_eq!(replies(&mut t, &format!("\x1bP+Q{}\x1b\\", "78;".repeat(1000))).matches("\x1bP0+R78").count(), 64);
}

#[test]
fn features_are_told_in_the_letters_of_iterm2() {
    let mut t = after("");
    assert_eq!(replies(&mut t, "\x1b]1337;Capabilities\x07"), format!("\x1b]1337;Capabilities={FEATURES}\x1b\\"));
    assert!(FEATURES.bytes().all(|b| b.is_ascii_alphanumeric()));
    let has = |code: &str| FEATURES.match_indices(code).any(|(at, _)| !FEATURES[at + code.len()..].starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()));
    for code in ["T3", "Cw", "Lr", "M", "Sc7", "U", "Ts3", "B", "F", "Gs", "Go", "Sy", "H", "No", "Sx", "P", &format!("Uw{}", unicode_width::UNICODE_VERSION.0)] {
        assert!(has(code), "{code}");
    }
    assert!(!has("Aw"));
}

#[test]
fn rows_come_back_from_the_scrollback() {
    let filled = "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7";
    let mut t = after(&format!("{filled}\x1b[2;2H\x1b[2+T"));
    assert_eq!((rows(&t).join(","), t.grid().scrollback()), ("1,2,3,4,5".into(), 1));
    assert_eq!((t.cursor().row, t.cursor().column), (1, 1));
    // Blank ones follow once there are no more.
    t.advance(b"\x1b[2+T");
    assert_eq!((rows(&t).join(","), t.grid().scrollback()), (",1,2,3".into(), 0));
    assert_eq!(rows(&after(&format!("{filled}\x1b[65535+T"))).join(","), ",,,");
    // What is below a region stays, and so does the scrollback for one that begins lower.
    assert_eq!(rows(&after(&format!("{filled}\x1b[1;3r\x1b[2+T"))).join(","), "1,2,3,4,7");
    assert_eq!(rows(&after(&format!("{filled}\x1b[2;4r\x1b[1+T"))).join(","), "1,2,3,4,,5,6");
    assert_eq!(rows(&after(&format!("{filled}\x1b[?1049h\x1b[2+T\x1b[?1049l"))).join(","), "1,2,3,4,5,6,7");
    // A line that was cut by the edge of the screen is whole again.
    let t = after("0123456789abc\r\nx\r\ny\r\nz\x1b[+T");
    assert!(t.grid().row(0).wrapped);
    assert_eq!(rows(&t).join(","), "0123456789,abc,x,y");
    // Lines that still wait for a new width come too.
    let mut t = Terminal::new(SIZE, 5000);
    (0..4000).for_each(|n| t.advance(format!("{n}\r\n").as_bytes()));
    t.resize(Size { rows: 4, columns: 12 }, (1, 1));
    t.advance(b"\x1b[3997+T");
    assert_eq!(rows(&t).join(","), "0,1,2,3");
}

#[test]
fn pictures_come_back_with_their_rows() {
    // One that belongs to its cells, and one that lies over them.
    for picture in ["\x1bPq#1~\x1b\\", "\x1b_Ga=T,f=24,s=1,v=1,C=1;AAAA\x1b\\"] {
        come_back(picture);
    }
}

fn come_back(picture: &str) {
    let mut t = Terminal::new(SIZE, 20);
    t.resize(SIZE, (10, 20));
    let top = |t: &Terminal| {
        let first = t.grid().number(0);
        // They come in the order they are drawn in, which is not that of the rows.
        let mut tops: Vec<_> = t.graphics().visible(first..first + 4).iter().map(|(p, _)| p.top() - first as i64).collect();
        tops.sort();
        tops
    };
    t.advance(format!("{picture}\r\n2\r\n3\r\n4").as_bytes());
    assert_eq!(top(&t), [0]);
    t.advance(b"\r\n5\r\n6");
    assert_eq!(top(&t), []);
    t.advance(b"\x1b[2+T");
    assert_eq!(top(&t), [0]);
    // One below the region stays where it is, and one that is pushed out is gone.
    t.advance(format!("\x1b[4H\n\x1b[1;3H{picture}\x1b[3;3H{picture}\x1b[4;3H{picture}\x1b[1;3r\x1b[+T").as_bytes());
    assert_eq!(top(&t), [0, 1, 3]);
}

#[test]
fn all_modes_are_saved_at_once_and_nothing_else_happens() {
    let mut t = after("\x1b[4h\x1b[?1h\x1b[?6h\x1b[?25l\x1b[?1002h\x1b[?2004h\x1b[?2048h\x1b[?s");
    let was: Vec<_> = Mode::ALL.iter().map(|m| t.mode(m.0)).collect();
    let mut next = handed_over(&mut t);
    for t in [&mut t, &mut next] {
        t.advance(b"\x1b[4l\x1b[?1l\x1b[?6l\x1b[?25h\x1b[?1003h\x1b[?2004l\x1b[?2048l\x1b[?1049h\x1b[2;3Hab");
        assert_eq!(replies(t, "\x1b[?r"), "");
        assert_eq!(Mode::ALL.iter().map(|m| t.mode(m.0)).collect::<Vec<_>>(), was);
        assert!(t.is_alternate());
        assert_eq!((t.cursor().row, t.cursor().column), (1, 4));
    }
}

#[test]
fn a_link_takes_a_name_and_an_address_of_a_usual_length() {
    let link = |id: usize, uri: usize| {
        let t = after(&format!("\x1b]8;id={};http://{}\x1b\\x", "i".repeat(id), "u".repeat(uri - 7)));
        let row = t.grid().row(0);
        row.extra(0).and_then(|e| e.link.as_ref()).map(|l| (l.id.len(), l.uri.len()))
    };
    assert_eq!([link(250, 2083), link(251, 2083), link(3, 2084)], [Some((250, 2083)), Some((0, 2083)), None]);
    // One with a control character in it leads nowhere.
    for bad in ["http://a\u{9b}b", "http://a\u{85}"] {
        assert!(after(&format!("\x1b]8;;{bad}\x07x")).grid().row(0).extra(0).is_none());
    }
}

#[test]
fn the_other_side_is_told_to_wait_and_nobody_waits_here() {
    let mut t = after("a\x13b\x11c");
    assert_eq!(rows(&t)[0], "abc");
    assert!(t.take_replies().is_empty());
    let press = |c| key(&t, &KeyEvent::new(Key::Char(c), Mods::CTRL));
    assert_eq!([press('q'), press('s')], [b"\x11", b"\x13"]);
}

#[test]
fn a_number_with_two_meanings_has_the_usual_one() {
    use ori_vt::Event;
    let events = |bytes: &str| after(bytes).take_events();
    // The first is a command to a PC for one terminal, the next an icon's name for DEC's.
    assert_eq!(events("\x1b]0;__rc:calc\x07"), [Event::Title("__rc:calc".into())]);
    assert!(!events("\x1b]2L;icon\x1b\\").iter().any(|e| matches!(e, Event::Title(_))));
    assert_eq!(events("\x1b]2;L;title\x07"), [Event::Title("L;title".into())]);
    assert_eq!(replies(&mut after("\x1b]10;#010203\x07"), "\x1b]10;?\x07"), "\x1b]10;rgb:0101/0202/0303\x07");
    assert_eq!(after("\x1b]22;help\x07").pointer_shape(), Some("help"));
}

#[test]
fn the_pointer_has_every_shape_of_css() {
    const NAMES: &str = "alias cell copy crosshair default e-resize ew-resize grab grabbing help move n-resize ne-resize nesw-resize no-drop not-allowed ns-resize nw-resize nwse-resize pointer progress s-resize se-resize sw-resize text vertical-text w-resize wait zoom-in zoom-out";
    for name in NAMES.split(' ') {
        assert_eq!(after(&format!("\x1b]22;{name}\x07")).pointer_shape(), Some(name));
    }
}
