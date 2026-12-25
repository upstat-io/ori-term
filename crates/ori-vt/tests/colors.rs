//! Colours that programs set, ask for, take back and save.

use ori_vt::cell::{Color, ColorKind};
use ori_vt::grid::Size;
use ori_vt::palette::{Palette, Slot, Style};
use ori_vt::{Event, Terminal};

fn run(input: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 3, columns: 20 }, 10);
    t.advance(input.as_bytes());
    t
}

fn told(input: &str) -> String {
    String::from_utf8(run(input).take_replies()).unwrap()
}

/// What is asked is answered with what was set, and with the first colour again once that
/// is taken back.
#[test]
fn each_colour_with_a_number_is_set_asked_and_reset() {
    for (number, slot) in Slot::NUMBERED {
        let ask = format!("\x1b]{number};?\x07");
        let first = told(&ask);
        assert!(first.starts_with(&format!("\x1b]{number};rgb:")), "{number}: {first:?}");
        let set = format!("\x1b]{number};#102030\x07");
        assert_eq!(told(&format!("{set}{ask}")), format!("\x1b]{number};rgb:1010/2020/3030\x07"));
        assert_eq!(run(&set).palette().get(slot), Some([0x10, 0x20, 0x30]));
        assert_eq!(told(&format!("{set}\x1b]{}\x07{ask}", number + 100)), first);
    }
}

#[test]
fn further_values_go_to_the_colours_that_follow() {
    let t = run("\x1b]10;red;#00ff00;rgbi:0/0/1\x1b\\");
    assert_eq!([Slot::Foreground, Slot::Background, Slot::Cursor].map(|s| t.palette().get(s)), [Some([255, 0, 0]), Some([0, 255, 0]), Some([0, 0, 255])]);
    assert_eq!(told("\x1b]18;red;blue;green\x1b\\\x1b]18;?;?;?\x1b\\"), "\x1b]18;rgb:ffff/0000/0000\x1b\\\x1b]19;rgb:0000/0000/ffff\x1b\\");
}

#[test]
fn colours_are_written_in_every_way_and_told_in_one() {
    for spec in ["#ff8000", "rgb:ff/80/00", "rgb:FFFF/8080/0", "dark orange", "rgba:ff/8c/00/80", "rgba(255, 140, 0, 0.5)"] {
        let green = if spec.contains("80/00") && spec.starts_with("rgb:") || spec.contains("8080") || spec.starts_with('#') { "8080" } else { "8c8c" };
        assert_eq!(told(&format!("\x1b]11;{spec}\x07\x1b]11;?\x07")), format!("\x1b]11;rgb:ffff/{green}/0000\x07"), "{spec}");
    }
    let before = told("\x1b]11;?\x07");
    assert_eq!(told("\x1b]11;no such colour\x07\x1b]11;?\x07"), before);
}

#[test]
fn styles_have_colours_that_can_be_turned_off() {
    let mut t = run("\x1b]5;0;red;4;blue\x07\x1b]4;257;#00ff00\x07");
    let styles = |t: &Terminal| Style::ALL.map(|s| t.palette().style(s));
    assert_eq!(styles(&t), [Some([255, 0, 0]), Some([0, 255, 0]), None, None, Some([0, 0, 255])]);
    t.advance(b"\x1b]6;0;0\x07\x1b]106;4;0\x07");
    assert_eq!(styles(&t), [None, Some([0, 255, 0]), None, None, None]);
    t.advance(b"\x1b]6;0;1\x07\x1b]5;0;?\x07\x1b]4;256;?\x07\x1b]105;1\x07");
    assert_eq!(styles(&t), [Some([255, 0, 0]), None, None, None, None]);
    assert_eq!(t.take_replies(), b"\x1b]5;0;rgb:ffff/0000/0000\x07\x1b]4;256;rgb:ffff/0000/0000\x07");
    t.advance(b"\x1b]106;4;1\x07\x1b]104;260\x07\x1b]105\x07\x1b]5;5;red\x07");
    assert_eq!(styles(&t), [None; 5]);
}

#[test]
fn the_tab_takes_its_colour_in_three_parts() {
    let mut t = run("\x1b]6;1;bg;red;brightness;255\x07\x1b]6;1;bg;green;brightness;128\x07\x1b]6;1;bg;blue;brightness;7\x07");
    assert_eq!(t.palette().tab(), Some([255, 128, 7]));
    t.advance(b"\x1b]6;1;bg;red;brightness;256\x07\x1b]6;1;bg;pink;brightness;1\x07\x1b]30001\x07\x1b]30101\x07");
    assert_eq!(t.palette().tab(), Some([255, 128, 7]));
    t.take_events();
    t.advance(b"\x1b]6;1;bg;*;default\x07");
    assert_eq!((t.palette().tab(), t.take_events()), (None, vec![Event::PaletteChanged]));
    // Neither is it the colour of underlined text, which has the same number.
    assert!(t.palette().is_style_used(Style::Underline));
}

#[test]
fn a_file_under_the_number_of_the_tab_is_no_colour() {
    let mut t = run("\x1b]6;file://here/a;b\x07");
    assert!(matches!(&t.take_events()[..], [Event::Unhandled { data, .. }] if data == b"6;file://here/a;b"));
    assert_eq!(*t.palette(), Palette::default());
}

#[test]
fn the_usual_colours_are_asked_for_below_zero() {
    let ask = "\x1b]4;-1;?;-2;?\x1b\\";
    assert_eq!(told(&format!("\x1b]10;#010203;#040506\x07{ask}")), "\x1b]4;-1;rgb:0101/0202/0303\x1b\\\x1b]4;-2;rgb:0404/0505/0606\x1b\\");
    assert_eq!(told(&format!("\x1b]4;-1;red;-2;red\x07{ask}")), told(ask));
}

#[test]
fn a_colour_is_set_without_spaces() {
    let t = run("\x1b]P1010203\x07\x1b]PF040506\x07\x1b]Pg111111\x07\x1b]Ph222222\x07\x1b]Pi333333\x07\x1b]Pj444444\x07\x1b]Pk555555\x07\x1b]Pl666666\x07\x1b]Pm777777\x07ok");
    let slots = [Slot::Indexed(1), Slot::Indexed(15), Slot::Foreground, Slot::Background, Slot::Style(Style::Bold), Slot::SelectionBackground, Slot::SelectionForeground, Slot::Cursor, Slot::CursorText];
    let wanted = [[1, 2, 3], [4, 5, 6], [0x11; 3], [0x22; 3], [0x33; 3], [0x44; 3], [0x55; 3], [0x66; 3], [0x77; 3]];
    assert_eq!(slots.map(|s| t.palette().get(s)), wanted.map(Some));
    assert_eq!(t.grid().row(0).text(0..9), "ok");
    for no in ["P1", "P10102", "P101020304", "Pn010203", "P1+10203"] {
        assert_eq!(*run(&format!("\x1b]{no}\x07")).palette(), Palette::default(), "{no}");
    }
}

#[test]
fn colours_by_their_names_are_set_reset_and_told() {
    let mut t = run("\x1b]21;foreground=red;background=#102030;7=rgb:1/2/3;cursor_text=rgbi:0/1/0;visual_bell=blue\x1b\\");
    t.advance(b"\x1b]21;foreground=?;background=?;7=?;cursor_text=?;visual_bell=?\x1b\\");
    assert_eq!(t.take_replies(), b"\x1b]21;foreground=rgb:ff/00/00;background=rgb:10/20/30;7=rgb:11/22/33;cursor_text=rgb:00/ff/00;visual_bell=rgb:00/00/ff\x1b\\");
    // One reset, one wrong, one asked: each field stands for itself.
    t.advance(b"\x1b]21;foreground;7=nothing;background=?;visual_bell\x07");
    assert_eq!(t.take_replies(), b"\x1b]21;background=rgb:10/20/30\x07");
    assert_eq!(t.palette().get(Slot::Foreground), Palette::default().get(Slot::Foreground));
    assert_eq!((t.palette().get(Slot::Indexed(7)), t.palette().get(Slot::VisualBell)), (Some([0x11, 0x22, 0x33]), None));
}

#[test]
fn a_colour_without_a_value_follows_what_is_there() {
    let mut t = run("\x1b]21;selection_background=red;cursor=red\x1b\\\x1b]21;selection_background=;cursor=;3=;foreground=\x1b\\");
    assert!([Slot::SelectionBackground, Slot::Cursor].iter().all(|&s| t.palette().is_dynamic(s)));
    let same = |slot| t.palette().get(slot) == Palette::default().get(slot);
    assert!(same(Slot::Indexed(3)) && same(Slot::Foreground));
    t.advance(b"\x1b]21;selection_background=?;cursor=?\x1b\\");
    assert_eq!(t.take_replies(), b"\x1b]21;selection_background=;cursor=\x1b\\");
}

#[test]
fn a_background_lets_through_what_its_opacity_says() {
    let mut t = run("\x1b]21;transparent_background_color1=#ff0000@0.2;transparent_background_color7=blue\x07");
    let clear = |t: &Terminal, n| t.palette().tint(Slot::Clear(n)).map(|c| (c.rgb, c.opacity));
    assert_eq!([1, 2, 7].map(|n| clear(&t, n)), [Some(([255, 0, 0], 51)), None, Some(([0, 0, 255], 255))]);
    t.advance(b"\x1b]21;transparent_background_color1=?;transparent_background_color2=?;transparent_background_color7=?\x07");
    assert_eq!(t.take_replies(), b"\x1b]21;transparent_background_color1=rgb:ff/00/00@0.200;transparent_background_color2=;transparent_background_color7=rgb:00/00/ff\x07");
}

#[test]
fn an_unknown_name_comes_back_in_letters_that_do_nothing() {
    assert_eq!(told("\x1b]21;nosuch=?;what=red;256=?\x07"), "\x1b]21;unknown=bm9zdWNo;unknown=MjU2\x07");
    let answer = told("\x1b]21;a b\u{9b}c$(id)=?\x07");
    let body = answer.strip_prefix("\x1b]21;unknown=").and_then(|a| a.strip_suffix('\x07')).unwrap();
    assert!(body.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b)), "{answer:?}");
    assert_eq!(told(&format!("\x1b]21;{}=?\x07", "x".repeat(5000))), "");
}

#[test]
fn what_only_the_theme_decides_is_told_and_not_set() {
    const KEYS: [&str; 7] = ["url_color", "scrollbar_handle_color", "scrollbar_track_color", "active_tab_foreground", "active_tab_background", "inactive_tab_foreground", "inactive_tab_background"];
    const SLOTS: [Slot; 7] = [Slot::Link, Slot::ScrollbarHandle, Slot::ScrollbarTrack, Slot::ActiveTabText, Slot::ActiveTabBack, Slot::TabText, Slot::TabBack];
    let mut t = run("");
    for (i, (key, slot)) in KEYS.into_iter().zip(SLOTS).enumerate() {
        t.palette_mut().set_theme(slot, [i as u8; 3]);
        t.advance(format!("\x1b]21;{key}=red\x07\x1b]21;{key}=\x07\x1b]21;{key}=?\x07").as_bytes());
        assert_eq!(t.take_replies(), format!("\x1b]21;{key}=rgb:0{i}/0{i}/0{i}\x07").as_bytes());
    }
    assert!(t.take_events().is_empty());
}

#[test]
fn the_number_of_colours_by_name_is_no_title() {
    let mut t = run("\x1b]2;mine\x07\x1b]21;another title\x07");
    assert_eq!(t.title(), "mine");
    assert_eq!(t.take_events(), [Event::Title("mine".into())]);
}

#[test]
fn all_colours_are_saved_and_given_back() {
    let mut t = run("\x1b]21;foreground=red;1=#010101;cursor=\x07\x1b]30001\x1b\\\x1b]21;foreground=blue;1;cursor=green\x07\x1b]6;0;0\x07\x1b]30001\x1b\\\x1b]104\x07\x1b]110\x07");
    t.advance(b"\x1b]30101\x1b\\");
    assert_eq!((t.palette().get(Slot::Foreground), t.palette().is_style_used(Style::Bold)), (Some([0, 0, 255]), false));
    t.advance(b"\x1b]30101\x1b\\");
    assert_eq!((t.palette().get(Slot::Foreground), t.palette().get(Slot::Indexed(1)), t.palette().is_dynamic(Slot::Cursor), t.palette().is_style_used(Style::Bold)), (Some([255, 0, 0]), Some([1; 3]), true, true));
    // There is no more, and a reset leaves nothing.
    t.advance(b"\x1b]30101\x1b\\");
    assert_eq!(t.palette().get(Slot::Foreground), Some([255, 0, 0]));
    t.advance(b"\x1bc");
    assert_eq!(*t.palette(), Palette::default());
}

/// Both halves are kept, so that text printed before the ground changes looks right after.
#[test]
fn text_can_have_one_colour_for_a_light_and_one_for_a_dark_ground() {
    let mut t = run("\x1b[38:12:1:2:3:4:5:6;48:13:7:8;58:12:9:9:9:8:8:8;4mx\x1b[38:13:5:5my\x1b[0;38:12:1:2mz");
    let row = t.grid().row(0);
    let (rgb, indexed) = (Color::rgb, Color::indexed);
    assert_eq!(row.cells()[0].fg.kind(), ColorKind::Either { light: rgb(1, 2, 3), dark: rgb(4, 5, 6) });
    assert_eq!(row.cells()[0].bg.kind(), ColorKind::Either { light: indexed(7), dark: indexed(8) });
    assert_eq!(row.extra(0).unwrap().underline_color.kind(), ColorKind::Either { light: rgb(9, 9, 9), dark: rgb(8, 8, 8) });
    assert_eq!((row.cells()[1].fg, row.cells()[2].fg), (indexed(5), Color::DEFAULT));
    // It is told as it was asked for, and so survives being handed over.
    t.advance(b"\x1b[0;38:12:1:2:3:4:5:6;48:13:7:8m\x1bP$qm\x1b\\");
    assert_eq!(t.take_replies(), b"\x1bP1$r0;38:12:1:2:3:4:5:6;48:13:7:8m\x1b\\");
    let mut next = run("");
    next.go_on(&t.again(10));
    assert_eq!(next.grid().row(0).cells()[..3], t.grid().row(0).cells()[..3]);
}

#[test]
fn who_goes_on_has_all_colours_and_those_that_were_saved() {
    let mut t = run("\x1b]13;red\x07\x1b]18;blue\x07\x1b]5;0;red;3;green\x07\x1b]6;3;0\x07\x1b]4;7;#010203\x07\x1b]30001\x07");
    t.advance(b"\x1b]113\x07\x1b]105;0\x07\x1b]6;3;1\x07\x1b]21;7;cursor=;selection_foreground=#040506;foreground=red\x07\x1b]30001\x07");
    t.advance(b"\x1b]110\x07\x1b]21;cursor=#070809;transparent_background_color2=red@0.004\x07\x1b]6;1;bg;green;brightness;9\x07");
    let mut next = run("");
    next.go_on(&t.again(10));
    assert_eq!(next.palette(), t.palette());
    for _ in 0..2 {
        t.advance(b"\x1b]30101\x07");
        next.advance(b"\x1b]30101\x07");
        assert_eq!(next.palette(), t.palette());
    }
}

#[test]
fn colours_are_saved_on_a_stack_and_in_places_with_numbers() {
    let mut t = run("\x1b[#R\x1b]10;red\x07\x1b[#P\x1b]10;green\x07\x1b[3#P\x1b]10;blue\x07\x1b[#R");
    assert_eq!(t.take_replies(), b"\x1b[?0;0#Q\x1b[?1;3#Q");
    let text = |t: &Terminal| t.palette().get(Slot::Foreground).unwrap();
    for (input, color) in [("\x1b[3#Q", [0, 255, 0]), ("\x1b[2#Q\x1b[11#Q\x1b[99#P", [0, 255, 0]), ("\x1b[#Q", [255, 0, 0]), ("\x1b[3#Q", [0, 255, 0]), ("\x1b[#Q", [0, 255, 0]), ("\x1b[1#Q", [255, 0, 0])] {
        t.advance(input.as_bytes());
        assert_eq!(text(&t), color, "{input:?}");
    }
    // A place with a number is there for whoever goes on too, and one can be saved without end.
    let mut next = run("");
    next.go_on(&t.again(10));
    next.advance(b"\x1b[3#Q");
    assert_eq!(text(&next), [0, 255, 0]);
    t.advance("\x1b[#P".repeat(1000).as_bytes());
    t.advance(b"\x1b[#R");
    assert_eq!(t.take_replies(), b"\x1b[?16;16#Q");
}
