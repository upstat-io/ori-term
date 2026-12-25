//! Things that are dragged out of a program: kitty's OSC 72, the half in which the program gives.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use ori_vt::Terminal;
use ori_vt::grid::Size;
use ori_vt::terminal::drags::{Is, Look, Part, Place, Said, Tell};
use std::cell::RefCell;
use std::sync::mpsc::{Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex};

const SIZE: Size = Size { rows: 4, columns: 20 };

thread_local! {
    /// What was said in the test that runs on this thread.
    static HEARD: RefCell<Vec<Said>> = const { RefCell::new(Vec::new()) };
}

fn heard() -> Vec<Said> {
    HEARD.take()
}

fn b(text: impl AsRef<[u8]>) -> String {
    STANDARD.encode(text)
}

fn part(data: &str, last: bool) -> Part {
    Part { data: data.into(), last }
}

fn stop(why: &str) -> Said {
    Said::Stop { why: why.into() }
}

fn new() -> Terminal {
    let mut t = Terminal::new(SIZE, 0);
    t.take_drags(|number, said| {
        assert_eq!(number, 7);
        HEARD.with_borrow_mut(|heard| heard.push(said));
    }, 7);
    t
}

fn say(t: &mut Terminal, messages: &[&str]) {
    messages.iter().for_each(|m| t.advance(format!("\x1b]72;{m}\x1b\\").as_bytes()));
}

fn tell(t: &mut Terminal, what: Tell) -> Option<String> {
    t.tell_drag(what).map(|bytes| String::from_utf8(bytes).unwrap())
}

const HAND: Tell = Tell::Begins { cell: (3, 1), pixel: (31, 25) };

/// A program out of which a person drags, and which has said what it has.
fn offered(kinds: &str) -> Terminal {
    let mut t = new();
    say(&mut t, &["t=o:x=1;1:ab"]);
    tell(&mut t, HAND).unwrap();
    say(&mut t, &[&format!("t=o:o=3;{kinds}")]);
    heard();
    t
}

fn started(kinds: &str) -> Terminal {
    let mut t = offered(kinds);
    tell(&mut t, Tell::Started).unwrap();
    t
}

fn replies(t: &mut Terminal) -> String {
    String::from_utf8(t.take_replies()).unwrap()
}

#[test]
fn a_program_offers_things_and_a_person_drags_them() {
    let mut t = new();
    assert_eq!(tell(&mut t, HAND), None);
    assert_eq!(t.drags_from(), None);
    say(&mut t, &["t=o:x=1:i=5;1:ab"]);
    assert_eq!(t.drags_from(), Some("1:ab"));
    assert_eq!(tell(&mut t, HAND).unwrap(), "\x1b]72;t=o:x=3:y=1:X=31:Y=25:i=5\x1b\\");
    say(&mut t, &[
        "t=o:o=3:m=1;text/plain text/u",
        "m=0;ri-list",
        &format!("t=p:x=0;{}", b("some text")),
        "t=p:x=0",
        &format!("t=p:x=-1:y=32:X=1:Y=2:m=1;{}", b("12345678")),
        "t=p:x=-1:m=0",
        &format!("t=p:x=-2:y=0:X=3:Y=2:o=1024;{}", b("🦀")),
        "t=P:x=1",
        "t=P:x=-1",
    ]);
    let look = Look::Rgba { width: 1, height: 2 };
    assert_eq!(heard(), [
        Said::Kinds { copies: true, moves: true, kinds: vec!["text/plain".into(), "text/uri-list".into()] },
        Said::Ahead { kind: 0, part: part("some text", false) },
        Said::Ahead { kind: 0, part: part("", true) },
        Said::Picture { number: 0, look, part: part("12345678", false) },
        Said::Picture { number: 0, look, part: part("", true) },
        Said::Picture { number: 1, look: Look::Text { size: (3, 2), solid: 1024 }, part: part("🦀", false) },
        Said::Show(1),
        Said::Start,
    ]);
    let told: String = [Tell::Started, Tell::Accepted(1), Tell::Would(2), Tell::Dropped, Tell::Wants(0), Tell::WantsFile(2), Tell::Done(Some(2))].into_iter().map(|what| tell(&mut t, what).unwrap()).collect();
    assert_eq!(told, ["t=E:i=5;OK", "t=e:x=1:y=1:i=5", "t=e:x=2:o=2:i=5", "t=e:x=3:i=5", "t=e:x=5:y=0:i=5", "t=k:x=2:i=5", "t=e:x=4:y=0:o=2:i=5"].map(|m| format!("\x1b]72;{m}\x1b\\")).concat());
    // It is over, and the next one can begin.
    assert_eq!((tell(&mut t, Tell::Dropped), replies(&mut t)), (None, String::new()));
    assert!(tell(&mut t, HAND).is_some());
}

#[test]
fn what_was_done_is_named_only_if_it_is_known() {
    for (what, told) in [(Tell::Done(None), "t=e:x=4:y=0"), (Tell::Done(Some(0)), "t=e:x=4:y=0:o=0"), (Tell::Cancelled, "t=e:x=4:y=1")] {
        assert_eq!(tell(&mut started("a/b"), what).unwrap(), format!("\x1b]72;{told}\x1b\\"));
    }
}

#[test]
fn data_that_was_asked_for_comes_in_parts_cut_anywhere() {
    let text = "a longer text, of which each part is cut somewhere".repeat(4);
    for letters in [b(&text), STANDARD_NO_PAD.encode(&text)] {
        for size in [1, 2, 3, 5, 7, 64] {
            let mut t = started("a/b c/d");
            for piece in letters.as_bytes().chunks(size) {
                say(&mut t, &[&format!("t=e:y=1:m=1;{}", str::from_utf8(piece).unwrap())]);
            }
            say(&mut t, &["t=e:y=1:m=0"]);
            let said = heard();
            let ends = said.iter().filter(|s| matches!(s, Said::Data { part: Part { last: true, .. }, .. })).count();
            let data: Vec<u8> = said.into_iter().flat_map(|s| if let Said::Data { kind: 1, part } = s { part.data } else { panic!("{s:?}") }).collect();
            assert_eq!((data, ends), (text.clone().into_bytes(), 1), "{size}");
        }
    }
    // Without padding, and with an end that comes later or never.
    let mut t = offered("a/b c/d");
    say(&mut t, &["t=p:x=0;YWJjZA", "t=p:x=1;YWI", "t=p:x=1", "m=0;YWJj"]);
    assert_eq!(heard(), [
        Said::Ahead { kind: 0, part: part("abcd", false) },
        Said::Ahead { kind: 1, part: part("ab", false) },
        Said::Ahead { kind: 1, part: part("", true) },
    ]);
    // An empty one, and one that failed.
    let mut t = started("a/b c/d");
    say(&mut t, &["t=e:y=0", "t=E:y=1;EIO:the\x07 disk"]);
    assert_eq!(heard()[0], Said::Data { kind: 0, part: part("", true) });
}

#[test]
fn files_folders_and_links_are_told_apart() {
    let mut t = started("text/uri-list");
    say(&mut t, &[
        &format!("t=k:x=1:m=1;{}", b("abc")),
        "t=k:x=1",
        &format!("t=k:x=2:X=1:T=2;{}", b("to")),
        "t=k:x=2:X=1",
        &format!("t=k:x=3:X=9:m=1;{}", b("p\0q")),
        "m=0",
        &format!("t=k:x=3:Y=9:y=2:m=1;{}", b("in")),
        "t=k:x=3:Y=9:y=2:m=0",
    ]);
    let top = |item| Place { item, within: None };
    let said = |place, is, data, last| Said::File { place, is, part: part(data, last) };
    let within = Place { item: 3, within: Some((9, 2)) };
    assert_eq!(heard(), [
        said(top(1), Is::File, "abc", false),
        said(top(1), Is::File, "", true),
        said(top(2), Is::Link(2), "to", false),
        said(top(2), Is::Link(2), "", true),
        said(top(3), Is::Folder(9), "p\0q", false),
        said(top(3), Is::Folder(9), "", true),
        said(within, Is::File, "in", false),
        said(within, Is::File, "", true),
    ]);
}

#[test]
fn no_drag_begins_without_a_hand() {
    // Text that happens to hold these is not answered, as a shell would get that as typing.
    let mut t = new();
    say(&mut t, &["t=o:o=1;a/b", "t=p:x=0;YQ==", "t=P:x=-1", "t=e:y=0;YQ==", "t=E:y=-1", "t=k:x=1;YQ=="]);
    assert_eq!((heard(), replies(&mut t)), (vec![], String::new()));
    say(&mut t, &["t=o:x=1", "t=o:o=1;a/b"]);
    assert_eq!((heard(), replies(&mut t).as_str()), (vec![], "\x1b]72;t=E;EPERM\x1b\\"));
    // The button is up again.
    let mut t = offered("a/b");
    assert_eq!(tell(&mut t, Tell::Refused("EPERM")).unwrap(), "\x1b]72;t=E;EPERM\x1b\\");
    say(&mut t, &["t=p:x=0;YQ=="]);
    assert_eq!((heard(), replies(&mut t)), (vec![], String::new()));
    say(&mut t, &["t=P:x=-1"]);
    assert_eq!((heard(), replies(&mut t).as_str()), (vec![], "\x1b]72;t=E;EPERM\x1b\\"));
    assert!(tell(&mut t, HAND).is_some(), "and the next one works");
    // Where nobody takes any, a program can say what it likes.
    let mut t = Terminal::new(SIZE, 0);
    say(&mut t, &["t=o:x=1", "t=o:o=1;a/b"]);
    assert_eq!(t.tell_drag(HAND), None);
}

#[test]
fn what_is_wrong_ends_the_drag_and_says_why() {
    let long = format!("t=o:o=1;{}", "a".repeat(300));
    let many = format!("t=o:o=1;{}", "a/b ".repeat(65));
    for (messages, why) in [(&["t=o:o=0;a/b"][..], "EINVAL"), (&["t=o:o=1; "], "EINVAL"), (&[&long], "EFBIG"), (&[&many], "EFBIG")] {
        let mut t = new();
        say(&mut t, &["t=o:x=1"]);
        tell(&mut t, HAND);
        say(&mut t, messages);
        assert_eq!((heard(), replies(&mut t)), (vec![], format!("\x1b]72;t=E;{why}\x1b\\")), "{messages:?}");
    }
    let part = b(vec![b'x'; 48 << 10]);
    let large = format!("t=p:x=-1:y=100;{part}");
    let large = vec![large.as_str(); 86];
    for (messages, why) in [
        (&["t=p:x=2;YQ=="][..], "EINVAL"),
        (&["t=p:x=0;a!c="], "EINVAL"),
        (&["t=p:x=0:m=1;YWJjZ", "t=p:x=0"], "EINVAL"),
        (&["t=p:x=0:m=1;YWJjZA", "t=p:x=1;YWJj"], "EINVAL"),
        (&["t=p:x=-1:y=24;YQ=="], "EINVAL"),
        (&["t=p:x=-1:y=7:X=1:Y=1;YQ=="], "EINVAL"),
        (&["t=p:x=-17:y=100;YQ=="], "EFBIG"),
        (&["t=p:x=-2147483648:y=100;YQ=="], "EFBIG"),
        (&["t=e:y=0;YQ=="], "EINVAL"),
        (&["t=k:x=1;YQ=="], "EINVAL"),
        (&large, "EFBIG"),
    ] {
        let mut t = offered("a/b c/d");
        say(&mut t, messages);
        assert_eq!((heard().pop(), replies(&mut t)), (Some(stop(why)), format!("\x1b]72;t=E;{why}\x1b\\")), "{:.60}", messages[0]);
    }
    for message in ["t=e:y=2;YQ==", "t=k:x=0;YQ==", "t=k:x=1:Y=3;YQ==", "t=p:x=0;YQ==", "t=o:o=1;a/b"] {
        let mut t = started("a/b c/d");
        say(&mut t, &[message]);
        assert_eq!((heard(), replies(&mut t).as_str()), (vec![stop("EINVAL")], "\x1b]72;t=E;EINVAL\x1b\\"), "{message}");
    }
}

#[test]
fn what_is_left_of_a_drag_that_was_cut_off_does_not_harm_the_next() {
    let mut t = started("a/b");
    say(&mut t, &["t=e:y=0:m=1;YWJj"]);
    heard();
    tell(&mut t, Tell::Cancelled).unwrap();
    tell(&mut t, HAND).unwrap();
    let left = ["t=e:y=0:m=1;YWJj", "t=e:y=0", "t=e:y=5;a!", "t=k:x=1;YQ==", "t=p:x=0;YQ=="];
    say(&mut t, &left);
    assert_eq!((heard(), replies(&mut t)), (vec![], String::new()));
    // However much it is, it does not count for the new drag, which may have no more than this.
    let large = format!("t=p:x=0;{}", b(vec![b'x'; 48 << 10]));
    (0..1500).for_each(|_| say(&mut t, &[&large]));
    say(&mut t, &["t=o:o=1;c/d", "t=p:x=0;YQ==", "t=P:x=-1"]);
    let kinds = Said::Kinds { copies: true, moves: false, kinds: vec!["c/d".into()] };
    assert_eq!((heard(), replies(&mut t)), (vec![kinds, Said::Ahead { kind: 0, part: part("a", false) }, Said::Start], String::new()));
    assert!(tell(&mut t, Tell::Started).is_some());
    // From its offer on all that comes is about the new one.
    for faulty in &left[..4] {
        let mut t = started("a/b");
        tell(&mut t, Tell::Cancelled).unwrap();
        tell(&mut t, HAND).unwrap();
        say(&mut t, &["t=o:o=1;c/d", faulty]);
        assert_eq!((heard().pop(), replies(&mut t).as_str()), (Some(stop("EINVAL")), "\x1b]72;t=E;EINVAL\x1b\\"), "{faulty}");
    }
}

#[test]
fn a_program_stops_a_drag_itself() {
    for (message, why) in [("t=E:y=-1", ""), ("t=E;EIO:gone", "EIO:gone")] {
        let mut t = started("a/b");
        say(&mut t, &[message, "t=e:y=0;YQ==", "t=e:y=0"]);
        assert_eq!((heard(), replies(&mut t)), (vec![stop(why)], String::new()));
    }
    let mut t = started("a/b");
    say(&mut t, &["t=E:y=0;ENOENT"]);
    assert_eq!(heard(), [Said::Fails { kind: 0, why: "ENOENT".into() }]);
}

#[test]
fn a_program_that_is_gone_gives_nothing_any_more() {
    for end in ["\x1b]133;D;1\x1b\\", "\x1bc", "\x1b]72;t=o:x=2\x1b\\"] {
        let mut t = new();
        t.advance(b"\x1b]133;C\x1b\\");
        say(&mut t, &["t=o:x=1"]);
        tell(&mut t, HAND);
        say(&mut t, &["t=o:o=1;a/b"]);
        heard();
        t.advance(end.as_bytes());
        assert_eq!((heard(), t.tell_drag(HAND)), (vec![stop("")], None), "{end:?}");
        assert_eq!(t.drags_from(), None);
        // The terminal can still give, once another program offers something.
        say(&mut t, &["t=o:x=1"]);
        assert!(t.tell_drag(HAND).is_some());
    }
}

#[test]
fn who_takes_over_knows_what_can_be_dragged() {
    let mut t = started("a/b");
    say(&mut t, &["t=o:x=1:i=3;1:cd"]);
    assert_ne!(t.manner_key(), new().manner_key());
    for state in [t.again(0), t.manner()] {
        let mut next = new();
        next.go_on(&state);
        assert_eq!((next.drags_from(), next.manner()), (Some("1:cd"), t.manner()));
        // What was under way is not.
        assert_eq!(tell(&mut next, Tell::Dropped), None);
        assert_eq!(tell(&mut next, HAND).unwrap(), "\x1b]72;t=o:x=3:y=1:X=31:Y=25:i=3\x1b\\");
        assert!(heard().is_empty());
    }
}

#[test]
fn whoever_takes_data_may_wait_while_others_look() {
    let mut t = started("a/b");
    let sent = format!("\x1b]72;t=e:y=0:m=1;{}\x1b\\after", b("abc"));
    let taken = t.advance_some(sent.as_bytes());
    assert_eq!((&sent[taken..], heard()), ("after", vec![]));
    let work = t.take_work().unwrap().run();
    assert_eq!(heard(), [Said::Data { kind: 0, part: part("abc", false) }]);
    t.finish(work);
}

#[test]
fn a_target_that_never_reads_holds_up_nobody_and_can_be_left() {
    type Held = Mutex<Option<(Sender<()>, SyncSender<Said>)>>;
    static TARGET: Held = Mutex::new(None);
    let (waits, waiting) = channel();
    let (target, reads) = sync_channel(0);
    *TARGET.lock().unwrap() = Some((waits, target));
    let mut t = Terminal::new(SIZE, 0);
    t.take_drags(|_, said| {
        let Said::Data { .. } = said else { return };
        let (waits, target) = TARGET.lock().unwrap().clone().unwrap();
        waits.send(()).unwrap();
        // It ends as soon as the other side is gone.
        let _ = target.send(said);
    }, 1);
    say(&mut t, &["t=o:x=1"]);
    t.tell_drag(HAND).unwrap();
    say(&mut t, &["t=o:o=1;a/b"]);
    t.tell_drag(Tell::Started).unwrap();
    let terminal = Arc::new(Mutex::new(t));
    let fed = terminal.clone();
    let feeds = std::thread::spawn(move || {
        let sent = format!("\x1b]72;t=e:y=0:m=1;{}\x1b\\after", b("abc"));
        let mut rest = sent.as_bytes();
        while !rest.is_empty() {
            let work = {
                let mut t = fed.lock().unwrap();
                rest = &rest[t.advance_some(rest)..];
                t.take_work()
            };
            if let Some(work) = work {
                let done = work.run();
                fed.lock().unwrap().finish(done);
            }
        }
    });
    waiting.recv().unwrap();
    let told = terminal.try_lock().expect("nobody holds it").tell_drag(Tell::Cancelled);
    assert_eq!(told.unwrap(), b"\x1b]72;t=e:x=4:y=1\x1b\\");
    assert!(!feeds.is_finished());
    drop(reads);
    feeds.join().unwrap();
    assert_eq!(terminal.lock().unwrap().grid().row(0).text(0..5), "after");
}

#[test]
fn random_messages_keep_to_the_order_of_a_drag() {
    const KEYS: &[&str] = &["t=o", "t=o:x=1", "t=o:x=2", "t=o:o=1", "t=p", "t=P", "t=P:x=-1", "t=e", "t=E", "t=k", "t=k:x=1", "m=1", "m=0", ":m=1", ":x=0", ":x=-1", ":x=1", ":y=0", ":y=1", ":y=32", ":y=-1", ":X=1", ":Y=1", ":X=99999999999", ":o=3", ":i=4", ";", ";a/b c/d", ";YWJj", ";YW", ";!!"];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut pick = |most: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 9) as usize % most
    };
    for _ in 0..3000 {
        let mut t = new();
        // Whether the program waits for the end of a drag that has started, as the owner has it.
        let (mut under_way, mut started) = (false, false);
        for _ in 0..30 {
            match pick(7) {
                0 => drop(t.tell_drag(HAND)),
                1 => started |= t.tell_drag(Tell::Started).is_some(),
                2 => assert_eq!(t.tell_drag(Tell::Dropped).is_some(), started),
                3 => {
                    let end = [Tell::Done(None), Tell::Done(Some(2)), Tell::Cancelled][pick(3)];
                    let told = t.tell_drag(end).is_some();
                    assert!(told || !started);
                    if started || end == Tell::Cancelled {
                        (under_way, started) = (false, false);
                    }
                }
                _ => {
                    let message: String = (0..1 + pick(4)).map(|_| KEYS[pick(KEYS.len())]).collect();
                    say(&mut t, &[&message]);
                }
            }
            for said in heard() {
                match said {
                    Said::Kinds { .. } => under_way = true,
                    Said::Stop { .. } => (under_way, started) = (false, false),
                    // A new drag may have begun by then, and nothing comes for the old one.
                    said => assert!(under_way, "{said:?}"),
                }
            }
        }
    }
}
