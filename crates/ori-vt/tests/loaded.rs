//! Characters that a program loads: what is taken, what is refused and why, and that no load,
//! however it is made, goes over the limits.

use ori_vt::Terminal;
use ori_vt::grid::Size;
use ori_vt::loaded::{Color, Inks, Kind, Loaded, MOST, Shape, Step, Store, protocol};
use std::sync::Arc;

type Held = Option<Box<Store>>;

const PLAIN: &str = "fill=nonzero,fg:M0 0H1V1H0Z";

fn hear(store: &mut Held, message: &str) -> String {
    protocol::hear(store, format!("25a1;{message}").as_bytes()).map_or(String::new(), |a| a.strip_prefix("25a1;").unwrap().to_owned())
}

fn register(store: &mut Held, cp: &str, keys: &str, outline: &str) -> String {
    let answer = hear(store, &format!("r;cp={cp};fmt=vg;{keys};{outline}"));
    let start = format!("r;cp={cp};status=");
    match answer.strip_prefix(&start).unwrap_or_else(|| panic!("{answer}")) {
        "0" => "ok".to_owned(),
        other => other.strip_prefix("1;reason=").unwrap().to_owned(),
    }
}

/// What becomes of an outline in a view box of 1 by 1.
fn outline(text: &str) -> String {
    register(&mut None, "100000", "vb=0,0,1,1", text)
}

fn steps(path: &str) -> Vec<Step> {
    let mut store = None;
    assert_eq!(register(&mut store, "100000", "vb=0,0,100,100", &format!("fill=nonzero,fg:{path}")), "ok", "{path}");
    let loaded = store.as_ref().unwrap().at('\u{100000}').unwrap();
    let Shape::Paths(paths) = &loaded.shape else { panic!() };
    paths.layers().remove(0).steps
}

fn params(numbers: &[u16]) -> Vec<Option<u16>> {
    numbers.iter().map(|n| Some(*n)).collect()
}

fn soft(store: &mut Held, numbers: &[u16], body: &str) {
    Store::soft(store, &params(numbers), body.as_bytes());
}

fn dots(loaded: &Loaded) -> (u8, usize) {
    let Shape::Dots(dots) = &loaded.shape else { panic!() };
    (dots.width, dots.rows.len())
}

/// Numbers without an order, the same in every run.
struct Random(u64);

impl Random {
    fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % most as u64) as usize
    }
}

#[test]
fn a_program_learns_what_there_is() {
    let mut store = None;
    assert_eq!(hear(&mut store, "s"), "s;fmt=vg");
    assert_eq!(hear(&mut store, "q;cp=100000"), "q;cp=100000;status=");
    assert_eq!(hear(&mut store, "q;cp=e0a0"), "q;cp=e0a0;reason=unknown");
    assert_eq!(hear(&mut store, "q;grapheme=1f468,200d"), "q;grapheme=1f468,200d;reason=unsupported");
    assert_eq!(hear(&mut store, "q;grapheme=1F468,200D"), "q;grapheme=1f468,200d;reason=unsupported");
    assert_eq!(hear(&mut store, "q;cp=E0A0"), "q;cp=e0a0;reason=unknown");
    for bad in ["q", "q;cp=", "q;cp=+41", "q;cp=d800", "q;cp=41;grapheme=41", "q;grapheme=41,", &format!("q;grapheme={}", ["41"; 33].join(","))] {
        assert_eq!(hear(&mut store, bad), "q;reason=malformed_query", "{bad}");
    }
    assert_eq!(hear(&mut store, "x;cp=100000"), "");
    assert_eq!(protocol::hear(&mut store, b"25a2;s"), None);
    assert_eq!(hear(&mut store, "c"), "c;status=0");
    assert!(store.is_none(), "asking loads nothing");
    assert_eq!(register(&mut store, "100000", "vb=0,0,1,1", PLAIN), "ok");
    assert_eq!(hear(&mut store, "q;cp=100000"), "q;cp=100000;status=glossary");
}

#[test]
fn only_the_block_is_taken() {
    let mut store = None;
    for cp in ["41", "e0a0", "f0000", "fffff", "100400", "10fffd", "110000", "2500"] {
        assert_eq!(hear(&mut store, &format!("r;cp={cp};fmt=vg;vb=0,0,1,1;{PLAIN}")).split_once("reason=").unwrap().1, "out_of_namespace");
        assert_eq!(hear(&mut store, &format!("c;cp={cp}")).split_once("reason=").unwrap().1, "out_of_namespace");
    }
    assert!(store.is_none());
    for cp in ["100000", "1003ff", "1003FF"] {
        assert_eq!(register(&mut store, cp, "vb=0,0,1,1", PLAIN), "ok");
    }
    let store = store.unwrap();
    assert!(store.at('\u{1003ff}').is_some() && store.at('\u{1003fe}').is_none() && store.at('\u{100400}').is_none() && store.at('a').is_none());
}

#[test]
fn the_first_mistake_is_told_and_only_if_wanted() {
    let long = "x".repeat((32 << 10) + 1);
    for (message, reason) in [
        (format!("cp=41;fmt=glyf;{long}"), "out_of_namespace"),
        (format!("cp=100000;{long}"), "unsupported_format"),
        (format!("cp=100000;fmt=colrv1;width=3;{long}"), "unsupported_format"),
        (format!("cp=100000;fmt=vg;width=3;vb=0,0,1,1;{long}"), "malformed_payload"),
        (format!("cp=100000;fmt=vg;vb=0,0,1,1;{long}"), "payload_too_large"),
        ("cp=100000;fmt=vg;vb=0,0,1,1;x".to_owned(), "malformed_payload"),
        ("cp=100000;fmt=vg;vb=0,0,1,1;fill=nonzero,fg:M9 9".to_owned(), "outline_too_large"),
    ] {
        let answer = hear(&mut None, &format!("r;{message}"));
        assert!(answer.ends_with(&format!(";status=1;reason={reason}")), "{answer} {reason}");
        assert_eq!(hear(&mut None, &format!("r;reply=0;{message}")), "");
        assert_eq!(hear(&mut None, &format!("r;reply=2;{message}")), answer);
    }
    assert_eq!(hear(&mut None, &format!("r;cp=100000;reply=2;fmt=vg;vb=0,0,1,1;{PLAIN}")), "");
    assert_eq!(hear(&mut None, &format!("r;cp=100000;reply=7;new=1;fmt=vg;vb=0,0,1,1;{PLAIN}")), "r;cp=100000;status=0");
    assert_eq!(hear(&mut None, "c;cp=100000;reply=2"), "");
    assert_eq!(hear(&mut None, "c;cp=100000"), "c;cp=100000;status=0");
}

#[test]
fn placement_is_checked() {
    let with = |keys: &str| register(&mut None, "100000", keys, "fill=nonzero,fg:M0 0");
    for good in ["vb=0,0,24,24", "vb=0 0 24 24", "vb=-12,-12,24,24", "vb=0,0,1,4096", "vb=0,0,24,24;fit=cover;align=start,end;width=2", "vb=0,0,24,24;size=x;upm=y"] {
        assert_eq!(with(good), "ok", "{good}");
    }
    for bad in ["", "vb=0,0,24", "vb=0,0,24,24,1", "vb=0,0,0,24", "vb=0,0,-1,24", "vb=0,0,1,4097", "vb=1000001,0,1,1", "vb=a", "vb=0,0,1,1;fit=height", "vb=0,0,1,1;align=center", "vb=0,0,1,1;align=center,baseline", "vb=0,0,1,1;width=0"] {
        assert_eq!(with(bad), "malformed_payload", "{bad}");
    }
}

#[test]
fn layers_are_as_the_protocol_writes_them() {
    for good in [
        "fill=evenodd,#ff0000:M0 0",
        "fill=nonzero,fg@0.5,m1 0 0 1 0 0:M0 0",
        "stroke=1,fg:M0 0H1",
        "stroke=.5/miter,#11223344:M0 0H1",
        "stroke=.5/miter10.5/butt,fg:M0 0H1",
        "stroke=.5/round/butt,fg:M0 0H1",
        "stroke=.5/square/bevel,fg,m 1 0 0 1 0 0:M0 0H1",
        "clip=1,nonzero:M0 0|fill=nonzero,fg:M0 0",
        "clip=1,nonzero:M0 0|fill=nonzero,fg:M0 0|clip=1,evenodd:M0 0|fill=nonzero,fg:M0 0",
        "fill=nonzero,lin(0 0 1 1 / 0 fg / 1 #000000):M0 0",
        "fill=nonzero,lin(0,0,1,1 reflect m 1 0 0 1 0 0 / 0 fg@0 / .5 fg / .5 #00000000):M0 0",
        "stroke=.1,rad(0 0 0 0 0 1 repeat / 0 fg / 1 fg):M0 0",
    ] {
        assert_eq!(outline(good), "ok", "{good}");
    }
    for bad in [
        "", "|", "fill:M0 0", "fill=nonzero:M0 0", "fill=odd,fg:M0 0", "fill=nonzero,red:M0 0", "fill=nonzero,#fff:M0 0", "fill=nonzero,fg@1.1:M0 0", "fill=nonzero,fg,:M0 0",
        "fill=nonzero,fg,m 1 0 0 1 0:M0 0", "fill=nonzero,fg,m 1 0 0 0 0 0:M0 0", "fill=nonzero,fg,m 0 0 0 0 0 0:M0 0", "fill=nonzero,fg,m 5000 0 0 1 0 0:M0 0",
        "stroke=0,fg:M0 0", "stroke=-1,fg:M0 0", "stroke=1.1,fg:M0 0", "stroke=.6,fg,m 2 0 0 1 0 0:M0 0", "stroke=1/butt/square,fg:M0 0", "stroke=1/miter0,fg:M0 0", "stroke=1/round/butt/bevel,fg:M0 0",
        "clip=1,nonzero:M0 0", "clip=0,nonzero:M0 0|fill=nonzero,fg:M0 0", "clip=2,nonzero:M0 0|fill=nonzero,fg:M0 0", "clip=1,nonzero:M0 0|clip=1,nonzero:M0 0|fill=nonzero,fg:M0 0", "clip=128,nonzero:M0 0",
        "fill=nonzero,lin(0 0 1 1 / 0 fg):M0 0", "fill=nonzero,lin(0 0 1 1 / 1 fg / 0 fg):M0 0", "fill=nonzero,lin(0 0 1 / 0 fg / 1 fg):M0 0", "fill=nonzero,rad(0 0 -1 0 0 1 / 0 fg / 1 fg):M0 0",
        "fill=nonzero,lin(0 0 1 1 / 0 fg / 1 lin(0 0 1 1 / 0 fg / 1 fg)):M0 0", "fill=nonzero,fg:M0 0|",
    ] {
        assert_eq!(outline(bad), "malformed_payload", "{bad}");
    }
}

#[test]
fn paths_are_those_of_svg() {
    use Step::{Close, Cubic, Line, Move, Quad};
    assert_eq!(steps("M10 20 30 40"), [Move([10.0, 20.0]), Line([30.0, 40.0])]);
    assert_eq!(steps("m10-20.5.5.25"), [Move([10.0, -20.5]), Line([10.5, -20.25])]);
    assert_eq!(steps("M1e1,2E+1h5v-5H0V0"), [Move([10.0, 20.0]), Line([15.0, 20.0]), Line([15.0, 15.0]), Line([0.0, 15.0]), Line([0.0, 0.0])]);
    assert_eq!(steps("M1 1h2v2zl1 1"), [Move([1.0, 1.0]), Line([3.0, 1.0]), Line([3.0, 3.0]), Close, Move([1.0, 1.0]), Line([2.0, 2.0])]);
    assert_eq!(steps("M1 1zzZ"), [Move([1.0, 1.0]), Close]);
    assert_eq!(steps("M0 0C1 2 3 4 5 6s7 8 9 10"), [Move([0.0; 2]), Cubic([1.0, 2.0], [3.0, 4.0], [5.0, 6.0]), Cubic([7.0, 8.0], [12.0, 14.0], [14.0, 16.0])]);
    assert_eq!(steps("M0 0Q1 2 3 4T5 6S1 1 2 2"), [Move([0.0; 2]), Quad([1.0, 2.0], [3.0, 4.0]), Quad([5.0, 6.0], [5.0, 6.0]), Cubic([5.0, 6.0], [1.0, 1.0], [2.0, 2.0])]);
    assert_eq!(steps("M1 1a5 5 0 010 0"), [Move([1.0; 2])], "an arc to where it begins is nothing");
    assert_eq!(steps("M1 1a0 5 0 0110 0"), [Move([1.0; 2]), Line([11.0, 1.0])], "one without a radius is a line");
    // A half turn is two curves, whose middle lies on the circle, and a radius too small grows.
    for path in ["M10 50A20 20 0 0150 50", "M10 50a1 1 0 0140 0"] {
        let steps = steps(path);
        let [Move(_), Cubic(_, _, top), Cubic(_, _, end)] = steps[..] else { panic!("{steps:?}") };
        assert!((top[0] - 30.0).abs() < 1e-4 && (top[1] - 30.0).abs() < 1e-4 && end == [50.0, 50.0], "{steps:?}");
    }
    for (path, count) in [("M10 30a20 20 0 0120-20", 2), ("M10 30a20 20 0 1120 20", 4), ("M10 30a20 20 0 0020 20", 2)] {
        assert_eq!(steps(path).len(), count, "{path}");
    }
    for bad in ["", " ", "L0 0", "M", "M0", "M0 0L", "M0 0,", "M0 0,L1 1", "M,0 0", "M0,,0", "M0 0L1", "M0 0 1", "M1. 0", "M0 0a1 1 0 2 0 1 1", "M0 0a1 1 0 0 0 1", "M0 0x", "M0 0z1 1", "Minf 0", "Mnan 0", "M0x10 0", "M0 0\t"] {
        assert_eq!(outline(&format!("fill=nonzero,fg:{bad}")), "malformed_payload", "{bad:?}");
    }
}

#[test]
fn an_outline_has_limits() {
    let fill = |path: &str| outline(&format!("fill=nonzero,fg:{path}"));
    assert_eq!((fill("M-1 -1L2 2"), fill("M-1.01 0"), fill("M0 0L0 2.01")), ("ok".into(), "outline_too_large".into(), "outline_too_large".into()));
    let still = |n: usize| fill(&format!("M0 0{}", "h0".repeat(n)));
    assert_eq!((still(2047), still(2048)), ("ok".into(), "outline_too_large".into()));
    let far = |n: usize| fill(&format!("M0 0{}", "h1h-1".repeat(n)));
    assert_eq!((far(32), far(33)), ("ok".into(), "outline_too_large".into()));
    let wide = |n: usize| outline(&format!("stroke=1,fg:M0 0{}", "h0".repeat(n)));
    assert_eq!((wide(63), wide(64)), ("ok".into(), "outline_too_large".into()));
    let layers = |n: usize| outline(&["fill=nonzero,fg:M0 0"].repeat(n).join("|"));
    assert_eq!((layers(128), layers(129)), ("ok".into(), "outline_too_large".into()));
    let stops = |n: usize| outline(&format!("fill=nonzero,lin(0 0 1 1{}):M0 0", " / 0 fg".repeat(n)));
    assert_eq!((stops(16), stops(17)), ("ok".into(), "outline_too_large".into()));
    // The largest number there is, as printed, and the first that is none any more.
    for (number, wanted) in [("3.4028235e38", "outline_too_large"), ("340282356779733661637539395458142568448", "outline_too_large"), ("1e-99", "ok")] {
        assert_eq!(fill(&format!("M{number} 0")), wanted);
    }
    // The side that fills the cell counts, which is the shorter one unless all is to be seen.
    let thin = |fit: &str| register(&mut None, "100000", &format!("vb=0,0,100,1;fit={fit}"), "fill=nonzero,fg:M0 0H100");
    assert_eq!((thin("contain"), thin("cover"), thin("stretch")), ("ok".into(), "outline_too_large".into(), "outline_too_large".into()));
}

#[test]
fn colours_decide_how_often_it_is_drawn() {
    for (text, wanted) in [
        ("fill=nonzero,fg:M0 0|stroke=1,fg@.5:M0 0", Inks::Text),
        ("fill=nonzero,#000000:M0 0", Inks::Own),
        ("clip=1,nonzero:M0 0|fill=nonzero,lin(0 0 1 1 / 0 fg / 1 #000000):M0 0", Inks::Both),
    ] {
        let mut store = None;
        assert_eq!(register(&mut store, "100000", "vb=0,0,1,1", text), "ok");
        let Shape::Paths(paths) = &store.as_ref().unwrap().at('\u{100000}').unwrap().shape else { panic!() };
        assert_eq!(paths.inks, wanted);
    }
}

#[test]
fn what_is_printed_keeps_what_it_was_printed_with() {
    let mut store = None;
    let print = |store: &Held| store.as_ref().unwrap().at('\u{100000}').cloned();
    register(&mut store, "100000", "vb=0,0,1,1", PLAIN);
    let (old, before) = (print(&store).unwrap(), store.as_ref().unwrap().revision());
    register(&mut store, "100000", "vb=0,0,1,1", PLAIN);
    assert_eq!((print(&store).unwrap().id, store.as_ref().unwrap().revision()), (old.id, before), "the same again changes nothing");
    register(&mut store, "100000", "vb=0,0,2,2", PLAIN);
    let new = print(&store).unwrap();
    assert!(new != old && store.as_ref().unwrap().revision() != before);
    hear(&mut store, "c;cp=100000");
    assert_eq!(print(&store), None);
    let Shape::Paths(paths) = &old.shape else { panic!() };
    assert_eq!((paths.view, paths.layers().len()), ([0.0, 0.0, 1.0, 1.0], 1));
}

#[test]
fn a_soft_font_is_loaded_and_named() {
    let mut store = None;
    // The dots of the first and the third row, in two characters from `!` on.
    soft(&mut store, &[1, 1, 0, 10, 0, 2, 12, 0], " @\r\nDDDDDDDDDD/??;~");
    let held = store.as_ref().unwrap();
    let set = held.set_named(b" ", b'@', false).unwrap();
    assert_eq!((held.set_named(b"", b'@', false), held.set_named(b" ", b'@', true)), (None, None));
    let one = held.in_set(set, b'!').unwrap();
    let Shape::Dots(shape) = &one.shape else { panic!() };
    assert_eq!((dots(one), shape.rows[0], shape.rows[1], shape.rows[2]), ((10, 12), 0xffc0, 0, 0xffc0));
    let Shape::Dots(shape) = &held.in_set(set, b'"').unwrap().shape else { panic!() };
    assert_eq!((shape.rows[5], shape.rows[6]), (0x8000, 0));
    assert!([b' ', b'#', 0x7f, 0xff, 0].into_iter().all(|b| held.in_set(set, b).is_none()));
    // More of the same font, then one that takes its place.
    let first = one.clone();
    soft(&mut store, &[1, 3, 1, 10, 0, 2, 12, 0], " @~");
    assert_eq!(store.as_ref().unwrap().in_set(set, b'!'), Some(&first));
    assert!(store.as_ref().unwrap().in_set(set, b'#').is_some());
    soft(&mut store, &[1, 3, 0, 10, 0, 2, 12, 0], " @~");
    assert!(store.as_ref().unwrap().in_set(set, b'!').is_none());
    soft(&mut store, &[1, 0, 2], " @");
    assert_eq!(store.as_ref().unwrap().set_named(b" ", b'@', false), None);
}

#[test]
fn a_set_of_96_has_a_first_and_a_last() {
    for (wide, count) in [(0, 94), (1, 96)] {
        let mut store = None;
        soft(&mut store, &[0, 0, 0, 0, 0, 2, 0, wide], &format!(" @{}", ["~"; 200].join(";")));
        let store = store.unwrap();
        let set = store.set_named(b" ", b'@', wide == 1).unwrap();
        assert_eq!((0..=255).filter(|b| store.in_set(set, *b).is_some()).count(), count);
    }
    // Without a number for the first, a set of 94 begins after the space.
    let mut store = None;
    Store::soft(&mut store, &[], b" @~");
    let store = store.unwrap();
    assert!(store.in_set(store.set_named(b" ", b'@', false).unwrap(), b'!').is_some());
}

#[test]
fn a_font_without_a_size_has_that_of_its_terminal() {
    let row = |n: usize| "~".repeat(n);
    let tall = |n: usize, lines: usize| vec![row(n); lines].join("/");
    // Its matrix, screen, use and height, its dots, and the cell.
    for ([matrix, screen, usage, height], pattern, wanted) in [
        ([0, 0, 0, 0], tall(8, 2), (10, 10)),
        ([0, 0, 0, 0], tall(15, 2), (15, 12)),
        ([0, 0, 0, 0], tall(10, 3), (10, 16)),
        ([0, 0, 0, 0], tall(10, 4), (10, 20)),
        ([0, 0, 0, 0], tall(12, 5), (12, 30)),
        ([0, 0, 0, 0], tall(16, 6), (16, 32)),
        ([0, 2, 0, 0], tall(6, 2), (6, 10)),
        ([0, 2, 0, 0], tall(6, 3), (6, 16)),
        ([4, 0, 0, 0], tall(7, 2), (10, 10)),
        ([3, 2, 2, 0], tall(6, 2), (6, 10)),
        ([3, 0, 0, 16], tall(6, 2), (10, 10)),
        ([0, 11, 0, 0], tall(8, 2), (10, 10)),
        ([0, 22, 0, 0], tall(6, 2), (6, 8)),
        ([7, 0, 2, 13], tall(7, 3), (7, 13)),
    ] {
        let mut store = None;
        soft(&mut store, &[1, 1, 0, matrix, screen, usage, height, 0], &format!(" @{pattern}"));
        let store = store.unwrap();
        assert_eq!(dots(store.in_set(store.set_named(b" ", b'@', false).unwrap(), b'!').unwrap()), wanted, "{matrix} {screen} {usage} {height}");
    }
    // The letters of a text font stand in the middle.
    let mut store = None;
    soft(&mut store, &[1, 1, 0, 6, 0, 1, 16, 0], &format!(" @{}", row(16)));
    let store = store.unwrap();
    let Shape::Dots(shape) = &store.in_set(store.set_named(b" ", b'@', false).unwrap(), b'!').unwrap().shape else { panic!() };
    assert_eq!((shape.width, shape.rows[0]), (10, 0x3f00));
}

#[test]
fn a_font_that_no_terminal_takes_is_refused() {
    for bad in [[3, 1, 0, 0, 0, 0, 0, 0], [1, 1, 3, 0, 0, 0, 0, 0], [1, 1, 0, 1, 0, 0, 0, 0], [1, 1, 0, 17, 0, 0, 0, 0], [1, 1, 0, 2, 0, 2, 0, 0], [1, 1, 0, 0, 3, 0, 0, 0], [1, 1, 0, 0, 0, 3, 0, 0], [1, 1, 0, 0, 0, 0, 33, 0], [1, 1, 0, 0, 0, 0, 0, 2]] {
        let mut store = None;
        soft(&mut store, &bad, " @~");
        assert!(store.is_none(), "{bad:?}");
    }
    for bad in ["", " ", "    @~", &format!(" @{}", "~".repeat(64 << 10))] {
        let mut store = None;
        soft(&mut store, &[], bad);
        assert!(store.is_none());
    }
}

#[test]
fn two_fonts_live_beside_each_other() {
    let mut store = None;
    for (name, pattern) in [(" A", "~"), (" B", "~~"), (" C", "~~~")] {
        soft(&mut store, &[0, 1, 0, 0, 0, 2], &format!("{name}{pattern}"));
    }
    let named = |store: &Held, end| store.as_ref().unwrap().set_named(b" ", end, false).map(|s| s.number());
    assert_eq!([b'A', b'B', b'C'].map(|end| named(&store, end)), [None, Some(1), Some(0)]);
    soft(&mut store, &[0, 2, 1, 0, 0, 2], " B~");
    assert_eq!(named(&store, b'B'), Some(1), "without a number it adds to the font of its name");
    soft(&mut store, &[1, 1, 0, 0, 0, 2], " B~");
    assert_eq!(named(&store, b'B'), Some(0), "the last one counts");
}

#[test]
fn no_load_takes_long() {
    let start = "fill=nonzero,fg:M0 0";
    let outlines = [
        format!("{start}{}", "a1 1 0 011e-9 0".repeat(1023)),
        format!("{start}h0.{}", "3".repeat(32_000)),
        format!("{start}{}", " ".repeat(32_000)),
        ["fill=nonzero,lin(0 0 1 1 / 0 fg / 0 fg / 0 fg / 0 fg / 0 fg / 0 fg / 0 fg / 0 fg / 1 fg):M0 0"; 128].join("|"),
        "x".repeat(16 << 20),
        ";".repeat(16 << 20),
    ];
    let least = |load: &dyn Fn(&mut Held)| {
        let once = |_| {
            let begin = std::time::Instant::now();
            load(&mut None);
            begin.elapsed()
        };
        (0..20).map(once).min().unwrap()
    };
    // The best of some runs, so that a busy machine changes nothing. Each takes a hundredth of
    // this in a build for people, and the largest is refused before it is read.
    let limit = std::time::Duration::from_millis(100);
    for outline in &outlines {
        let message = format!("25a1;r;cp=100000;fmt=vg;vb=0,0,1,1;{outline}");
        assert!(least(&|store| drop(protocol::hear(store, message.as_bytes()))) < limit, "{}", &outline[..30]);
    }
    for font in [vec!["~".repeat(680); 94].join(";"), "~/".repeat(32_000), ";".repeat(16 << 20)] {
        assert!(least(&|store| Store::soft(store, &[], format!(" @{font}").as_bytes())) < limit);
    }
}

/// An outline of so many bytes that draws little.
fn padded(bytes: usize) -> String {
    let start = "fill=nonzero,fg:M0 0";
    format!("{start}{}", " ".repeat(bytes - start.len()))
}

#[test]
fn a_pane_holds_no_more_than_its_limit() {
    let mut store = None;
    let mut shown = Vec::new();
    let mut answer = String::new();
    for n in 0..1000 {
        answer = register(&mut store, "100000", &format!("vb=0,0,1,{}", n + 1), &padded(32 << 10));
        if answer != "ok" {
            break;
        }
        // As a scrollback would, which keeps all that was ever printed.
        shown.push(store.as_ref().unwrap().at('\u{100000}').unwrap().clone());
        assert!(store.as_ref().unwrap().held() <= MOST);
    }
    assert_eq!(answer, "no_space");
    let last = shown.last().unwrap().id;
    assert_eq!(store.as_ref().unwrap().at('\u{100000}').unwrap().id, last, "what was there stays");
    // Neither a reset nor clearing makes room for what text still shows.
    hear(&mut store, "c");
    Store::reset(&mut store);
    assert_eq!(register(&mut store, "100001", "vb=0,0,1,1", &padded(32 << 10)), "no_space");
    shown.truncate(shown.len() - 2);
    assert_eq!(register(&mut store, "100001", "vb=0,0,1,1", &padded(32 << 10)), "ok");
    std::thread::spawn(move || drop(shown)).join().unwrap();
    hear(&mut store, "c");
    assert_eq!(store.as_ref().unwrap().held(), 0, "all of it is counted off again");
    Store::reset(&mut store);
    assert!(store.is_none());
}

#[test]
fn a_soft_font_without_room_leaves_the_old_one() {
    let mut store = None;
    soft(&mut store, &[1, 1, 0, 0, 0, 2], " @~");
    let old = store.as_ref().unwrap().in_set(store.as_ref().unwrap().set_named(b" ", b'@', false).unwrap(), b'!').unwrap().clone();
    let mut n = 0;
    for size in [32 << 10, 100] {
        while register(&mut store, &format!("{:x}", 0x100000 + n), "vb=0,0,1,1", &padded(size)) == "ok" {
            n += 1;
        }
    }
    let held = store.as_ref().unwrap().held();
    let all = ["~~~"; 94].join(";");
    soft(&mut store, &[1, 1, 0, 0, 0, 2], &format!(" A{all}"));
    let held_now = store.as_ref().unwrap();
    assert_eq!((held_now.held(), held_now.set_named(b" ", b'A', false)), (held, None));
    assert_eq!(held_now.in_set(held_now.set_named(b" ", b'@', false).unwrap(), b'!'), Some(&old));
}

/// Hands all of it over as the core does: each character once, then where they stand.
fn handed(store: &Store) -> Held {
    let mut all: Vec<Arc<Loaded>> = Vec::new();
    let places = store.told(|loaded| {
        all.iter().position(|l| l == loaded).unwrap_or_else(|| {
            all.push(loaded.clone());
            all.len() - 1
        })
    });
    let mut new = None;
    let told: Vec<_> = all.iter().map(|l| l.told()).collect();
    assert!(told.iter().chain([&places]).all(|t| t.bytes().all(|b| (b' '..=b'~').contains(&b))));
    let taken: Vec<_> = told.iter().map(|t| Loaded::from_told(&mut new, t).unwrap()).collect();
    assert!(taken.iter().zip(&all).all(|(a, b)| (&a.shape, a.wide) == (&b.shape, b.wide)));
    assert!(new.as_mut().unwrap().hear_told(&places, |n| taken.get(n).cloned()));
    new
}

#[test]
fn whoever_takes_the_pane_over_has_all_of_it() {
    let mut store = None;
    assert_eq!(register(&mut store, "100000", "vb=-0.1,1e-7,24.3,6e4;width=2;fit=cover;align=start,end", "fill=nonzero,fg:M0 0"), "ok");
    register(&mut store, "1003ff", "vb=0,0,1,1", PLAIN);
    soft(&mut store, &[2, 3, 0, 9, 0, 1, 12, 1], "\"!;~;?/~~~~~;");
    let new = handed(store.as_ref().unwrap()).unwrap();
    let old = store.as_ref().unwrap();
    assert_eq!(new.held(), old.held());
    for c in ['\u{100000}', '\u{1003ff}'] {
        assert_eq!(new.at(c).unwrap().shape, old.at(c).unwrap().shape);
    }
    // More may be added to its font, as if nothing had happened.
    let mut new = Some(new);
    for store in [&mut new, &mut store] {
        soft(store, &[2, 9, 1, 9, 0, 1, 12, 1], "\"!;~");
    }
    let (new, old) = (new.unwrap(), store.unwrap());
    let set = new.set_named(b"\"!", b';', true);
    assert_eq!(set, old.set_named(b"\"!", b';', true));
    for byte in 0x20..0x80 {
        let shape = |store: &Store| set.and_then(|set| store.in_set(set, byte).map(|l| l.shape.clone()));
        assert_eq!(shape(&new), shape(&old));
    }
}

/// A message with a few places changed, left out or said twice.
fn spoiled(random: &mut Random, message: &str) -> Vec<u8> {
    let mut bytes = message.as_bytes().to_vec();
    for _ in 0..random.below(4) {
        let at = random.below(bytes.len());
        match random.below(5) {
            0 => bytes[at] = random.below(256) as u8,
            1 => bytes.truncate(at.max(1)),
            2 => drop(bytes.remove(at)),
            3 => bytes[at] = b"0123456789-.,|:;=/ MmLlHhVvCcSsQqTtAaZz~?"[random.below(41)],
            _ => {
                let part = bytes[at..(at + random.below(40)).min(bytes.len())].to_vec();
                bytes.splice(at..at, part.repeat(1 + random.below(30)));
            }
        }
        if bytes.is_empty() {
            bytes.push(b'x');
        }
    }
    bytes
}

#[test]
fn random_and_spoiled_loads_stay_within_the_limits() {
    let outlines = [
        "25a1;r;cp=100000;fmt=vg;vb=0,0,24,24;width=2;fill=nonzero,#ff000080:M12 2A10 10 0 1022 12A10 10 0 0012 2ZM5 5l3 3c1 1 2 2 3 3s1 1 2 2q1 1 2 2t1 1h1v1z",
        "25a1;r;cp=100001;fmt=vg;vb=0,0,24,24;fit=cover;align=start,end;stroke=2/miter4/butt,fg@.5,m 1 0 0 1 0 0:M4 4L20 20|clip=1,evenodd:M0 0h9v9z|fill=evenodd,rad(1 1 0 5 5 9 reflect m 1 0 0 1 0 0 / 0 fg / .5 #123456 / 1 fg@.1):M0 0h24v24h-24z",
        "25a1;c;cp=100001",
        "25a1;q;grapheme=41,42",
    ];
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut store = None;
    let mut shown: Vec<Arc<Loaded>> = Vec::new();
    let mut taken = 0;
    for _ in 0..40_000 {
        if random.below(3) > 0 {
            let outline = outlines[random.below(outlines.len())];
            let message = spoiled(&mut random, outline);
            if let Some(answer) = protocol::hear(&mut store, &message) {
                assert!(answer.len() < 5000 && answer.bytes().all(|b| (b' '..=b'~').contains(&b)), "{answer:?}");
                taken += usize::from(answer.ends_with("status=0"));
            }
        } else {
            let body = spoiled(&mut random, "\r\n @~?@ABC/~~~;????/;DDDDDDDDDDDD/@@@@@@/AAAA");
            let params: Vec<_> = (0..random.below(9)).map(|_| Some(random.below(24) as u16).filter(|n| *n < 20)).collect();
            Store::soft(&mut store, &params, &body);
        }
        let Some(held) = &store else { continue };
        assert!(held.held() <= MOST);
        for c in ['\u{100000}', '\u{100001}'] {
            if let Some(loaded) = held.at(c).filter(|l| shown.last() != Some(l)) {
                let Shape::Paths(paths) = &loaded.shape else { panic!() };
                let layers = paths.layers();
                assert!((1..=128).contains(&layers.len()) && layers.iter().map(|l| l.steps.len()).sum::<usize>() <= 2048);
                let mut colors = layers.iter().filter_map(|l| match &l.kind {
                    Kind::Fill { paint, .. } | Kind::Stroke { paint, .. } => Some(paint),
                    Kind::Clip { .. } => None,
                }).flat_map(|p| p.colors());
                assert!(colors.all(|c| !matches!(c, Color::Text(a) if !(0.0..=1.0).contains(&a))));
                shown.push(loaded.clone());
            }
        }
    }
    assert!(taken > 1000 && shown.len() > 100, "{taken} {}", shown.len());
    let last = handed(store.as_ref().unwrap());
    assert!(last.is_some());
    // What is told may be spoiled as well.
    let texts: Vec<_> = shown.iter().rev().take(20).map(|l| l.told()).collect();
    let places = store.as_ref().unwrap().told(|_| 0);
    let mut new = None;
    for _ in 0..5000 {
        let text = &texts[random.below(texts.len())];
        let text = spoiled(&mut random, text);
        let _ = Loaded::from_told(&mut new, &String::from_utf8_lossy(&text));
        let text = spoiled(&mut random, &places);
        new.get_or_insert_default().hear_told(&String::from_utf8_lossy(&text), |n| shown.get(n).cloned());
        assert!(new.as_ref().unwrap().held() <= MOST);
    }
    drop((shown, last, new));
    hear(&mut store, "c");
    for slot in [1, 2] {
        soft(&mut store, &[slot, 0, 2], " @");
    }
    assert_eq!(store.map_or(0, |s| s.held()), 0);
}

const SCREEN: Size = Size { rows: 2, columns: 12 };

/// A terminal that got a font of this name with one letter, `!`, and then the rest.
fn named(name: &str, rest: &str) -> Terminal {
    let mut t = Terminal::new(SCREEN, 0);
    t.advance(format!("\x1bP1;1;1;8;0;2;16;0{{{name}~~~~~~~~/~~~~~~~~\x1b\\{rest}").as_bytes());
    t
}

/// The text of the first row, and which of its cells show something that was loaded.
fn row(t: &Terminal) -> (String, Vec<usize>) {
    let row = t.grid().row(0);
    (row.text(0..usize::MAX), (0..SCREEN.columns).filter(|c| row.loaded(*c).is_some()).collect())
}

fn seen(text: &str, loaded: &[usize]) -> (String, Vec<usize>) {
    (text.to_owned(), loaded.to_vec())
}

#[test]
fn a_font_may_take_the_name_of_a_set() {
    // `U` is Greek, where `!` is a Xi.
    assert_eq!(row(&named(" @", "\x1b(U!")), seen("Ξ", &[]));
    assert_eq!(row(&named("U", "\x1b(U!")), seen("\u{ef21}", &[0]));
    assert_eq!(row(&named("U", "\x1b)U\x0e!\x0f!")), seen("\u{ef21}!", &[0]));
    // One with 96 letters is another set.
    assert_eq!(row(&named("U", "\x1b-U!")).1, []);
    // What was printed before the font came stays, and a hard reset brings the set back.
    let mut t = Terminal::new(SCREEN, 0);
    t.advance(b"\x1b(U!");
    t.advance(b"\x1bP1;1;1;8;0;2;16;0{U~~~~~~~~/~~~~~~~~\x1b\\\x1b(U!");
    assert_eq!(row(&t), seen("Ξ\u{ef21}", &[1]));
    t.advance(b"\x1bc\x1b(U!");
    assert_eq!(row(&t), seen("Ξ", &[]));
}

#[test]
fn a_font_never_takes_the_place_of_what_all_programs_rely_on() {
    for name in ["B", "A", "0", "<", ">", "%5"] {
        for slot in ["(", "-"] {
            let print = format!("\x1b{slot}{name}{}!q\x7e", if slot == "-" { "\x0e" } else { "" });
            assert_eq!(row(&named(name, &print)), row(&named(" @", &print)), "{slot}{name}");
        }
    }
    // Also if the program before ends with its own fonts in force.
    let mut t = named("0", "\x1bP2;1;1;8;0;2;16;0{B~~~~~~~~/~~~~~~~~\x1b\\\x1b(B\x1b)0\x1b*U");
    t.advance(b"\x1b(B!q\x1b(0!q\x1b(B!");
    assert_eq!(row(&t), seen("!q!─!", &[]));
}

#[test]
fn who_takes_over_has_the_font_under_the_name_of_a_set() {
    let mut t = named("U", "\x1b(U!");
    let mut next = Terminal::new(SCREEN, 0);
    next.go_on(&t.again(0));
    next.advance(b"!\x1b(B!\x1b(U!");
    assert_eq!(row(&next), seen("\u{ef21}\u{ef21}!\u{ef21}", &[0, 1, 3]));
}
