//! Links that programs put on their text (OSC 8).

use ori_vt::Terminal;
use ori_vt::cell::Hyperlink;
use ori_vt::grid::Size;
use std::sync::Arc;

fn after(bytes: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 2, columns: 8 }, 0);
    t.advance(bytes.as_bytes());
    t
}

fn link(t: &Terminal, column: usize) -> Option<Arc<Hyperlink>> {
    t.grid().row(0).extra(column).and_then(|e| e.link.clone())
}

#[test]
fn a_link_that_is_open_already_is_kept() {
    let t = after("\x1b]8;id=1;http://a\x07x\x1b[1m\x1b]8;id=1;http://a\x07y\x1b]8;id=2;http://a\x07z\x1b]8;id=2;http://b\x07u\x1b]8;;http://b\x07v");
    let all: Vec<_> = (0..5).map(|column| link(&t, column).unwrap()).collect();
    assert!(Arc::ptr_eq(&all[0], &all[1]));
    let told: Vec<_> = all[1..].iter().map(|l| (l.id.as_str(), l.uri.as_str())).collect();
    assert_eq!(told, [("1", "http://a"), ("2", "http://a"), ("2", "http://b"), ("", "http://b")]);
}

#[test]
fn an_address_with_a_control_is_none_and_ends_the_one_before() {
    for (address, is_one) in [("http://é/\u{a0}", true), ("a;b", true), ("http://\u{85}", false), ("http://\u{9f}a", false), ("é\u{80}", false), ("", false)] {
        let t = after(&format!("\x1b]8;;http://a\x07x\x1b]8;;{address}\x1b\\y"));
        assert_eq!(link(&t, 1).map(|l| l.uri.clone()), is_one.then(|| address.to_string()), "{address:?}");
    }
    // What names one without an address ends it too.
    assert!(link(&after("\x1b]8;;http://a\x07x\x1b]8;id=1;\x07y"), 1).is_none() && link(&after("\x1b]8;;http://a\x07x\x1b]8\x07y"), 1).is_none());
}
