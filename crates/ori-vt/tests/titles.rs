//! The name of the window and the shorter one of the tab.

use ori_vt::grid::Size;
use ori_vt::{Event, Terminal};

fn after(bytes: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 4, columns: 20 }, 10);
    t.advance(bytes.as_bytes());
    t
}

fn names(t: &Terminal) -> (&str, Option<&str>) {
    (t.title(), t.tab_title())
}

#[test]
fn a_tab_has_a_name_of_its_own_until_the_next_title() {
    // In the order in which shells send the two.
    let mut t = after("\x1b]2;me@here: ~/a/b\x07\x1b]1;b\x07");
    assert_eq!(names(&t), ("me@here: ~/a/b", Some("b")));
    assert_eq!(t.take_events(), [Event::Title("me@here: ~/a/b".into()), Event::TabTitle("b".into())]);
    for title in ["0;vim", "2;vim", "2;me@here: ~/a/b", "lvim"] {
        t.advance(b"\x1b]1;b\x07");
        t.take_events();
        t.advance(format!("\x1b]{title}\x07").as_bytes());
        assert_eq!(t.tab_title(), None, "{title}");
        assert!(t.take_events().contains(&Event::TabTitle(String::new())), "{title}");
    }
    assert_eq!(after("\x1b]1;b\x07\x1b]1;\x07").tab_title(), None);
}

#[test]
fn the_same_name_again_tells_nobody() {
    let mut t = after("\x1b]1;b\x07");
    t.take_events();
    t.advance(b"\x1b]1;b\x07");
    assert!(t.take_events().is_empty());
}

#[test]
fn older_ways_to_name_them() {
    assert_eq!(names(&after("\x1b]lwindow\x1b\\\x1b]Ltab\x1b\\")), ("window", Some("tab")));
    assert_eq!(names(&after("\x1b]l;window\x07\x1b]L;tab\x07")), ("window", Some("tab")));
    assert_eq!(names(&after("\x1b]2L;tab\x1b\\")), ("", Some("tab")));
}

#[test]
fn a_property_of_the_window_is_no_directory() {
    assert_eq!(after("\x1b]3;/home/me\x07").take_events(), [Event::Directory("/home/me".into())]);
    assert!(after("\x1b]3;WM_CLASS=x\x07\x1b]3;WM_CLASS\x07").take_events().is_empty());
}

#[test]
fn each_of_the_two_is_kept_by_itself() {
    let shell = "\x1b]2;window\x07\x1b]1;tab\x07";
    // An editor keeps them one after the other, and takes them back in the same order.
    let mut t = after(&format!("{shell}\x1b[22;2t\x1b[22;1t\x1b]2;vim a.rs\x07\x1b]1;vim\x07"));
    assert_eq!(names(&t), ("vim a.rs", Some("vim")));
    t.advance(b"\x1b[23;2t");
    assert_eq!(names(&t), ("window", Some("vim")));
    t.advance(b"\x1b[23;1t");
    assert_eq!(names(&t), ("window", Some("tab")));
    let t = after(&format!("{shell}\x1b[22t\x1b]0;less\x07\x1b[23t"));
    assert_eq!(names(&t), ("window", Some("tab")));
    // What had no name of the tab has none again.
    assert_eq!(names(&after("\x1b]2;a\x07\x1b[22;0t\x1b]2;b\x07\x1b]1;c\x07\x1b[23;0t")), ("a", None));
}

#[test]
fn a_name_cannot_grow_without_end_or_hold_a_control() {
    let t = after(&format!("\x1b]1;{}\x07", "x".repeat(1 << 20)));
    assert!(t.tab_title().is_none_or(|n| n.len() <= 8 << 10));
    assert!(!after("\x1b]1;a\tb\x07").tab_title().unwrap().contains('\t'));
}

#[test]
fn both_and_all_that_is_kept_go_to_another_terminal() {
    let mut t = after("\x1b]2;one\x07\x1b]1;eins\x07\x1b[22t\x1b]2;two\x07\x1b]1;zwei\x07");
    let mut other = after("");
    other.advance(&t.again(100));
    assert_eq!(names(&other), ("two", Some("zwei")));
    other.advance(b"\x1b[23t");
    assert_eq!(names(&other), ("one", Some("eins")));
}
