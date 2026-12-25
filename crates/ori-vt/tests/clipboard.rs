//! Programs ask for the clipboard and send to it, with data of every kind.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ori_vt::Terminal;
use ori_vt::grid::Size;
use ori_vt::terminal::Event;
use ori_vt::terminal::clip::{Asker, Clip, Part, Trouble, pasting};

fn b(text: impl AsRef<[u8]>) -> String {
    STANDARD.encode(text)
}

/// What comes of packets, each without its beginning and end.
fn said(packets: &[String]) -> (Vec<Clip>, String) {
    let mut terminal = Terminal::new(Size { rows: 3, columns: 10 }, 0);
    packets.iter().for_each(|p| terminal.advance(format!("\x1b]5522;{p}\x1b\\").as_bytes()));
    let clips = terminal.take_events().into_iter().map(|e| if let Event::Clip(clip) = e { clip } else { panic!("{e:?}") }).collect();
    (clips, String::from_utf8(terminal.take_replies()).unwrap())
}

fn data(kind: &str, text: &str) -> String {
    format!("type=wdata:mime={};{text}", b(kind))
}

fn part(kinds: &[&str], data: &[u8]) -> Part {
    Part { kinds: kinds.iter().map(|k| k.to_string()).collect(), data: data.into() }
}

const BEGIN: &str = "type=write";
const END: &str = "type=wdata";

#[test]
fn a_program_asks_which_kinds_there_are_or_for_some_of_them() {
    let primary = Asker { primary: true, id: "a-1_+.z".into(), known_by: None };
    let (clips, replies) = said(&[format!("type=read;{}", b(".")), format!("type=read:loc=primary:id=a-1_\u{e4}!+.z;{}", b("text/plain  image/png text/plain"))]);
    assert_eq!(clips, [Clip::List(Asker::default()), Clip::Read(primary, vec!["text/plain".into(), "image/png".into()])]);
    assert_eq!(replies, "");
}

#[test]
fn a_password_counts_only_with_a_name_that_can_be_shown() {
    let known = |keys: String| match said(&[format!("type=read{keys};{}", b("text/plain"))]).0.pop() {
        Some(Clip::Read(asker, _)) => asker.known_by,
        other => panic!("{other:?}"),
    };
    assert_eq!(known(format!(":pw={}:name={}", b("s3"), b("Vim\x1b[31m"))), Some(("s3".into(), "Vim[31m".into())));
    for keys in [format!(":pw={}", b("s3")), format!(":name={}", b("Vim")), format!(":pw={}:name={}", b("s3"), b(" ")), format!(":pw={}:name={}", b(""), b("Vim")), format!(":pw=?:name={}", b("Vim"))] {
        assert_eq!(known(keys.clone()), None, "{keys}");
    }
}

#[test]
fn data_comes_in_pieces_of_any_length_and_under_other_names() {
    let text = b("hello, clipboard");
    let packets = [BEGIN.into(), data("text/plain", &text[..5]), data("text/plain", &text[5..6]), data("text/plain", &text[6..]), format!("type=walias:mime={};{}", b("text/plain"), b("UTF8_STRING TEXT")), data("image/png", &b([1, 2])), data("image/png", &b([3])), END.into()];
    let (clips, replies) = said(&packets);
    assert_eq!(clips, [Clip::Write(Asker::default(), vec![part(&["text/plain", "UTF8_STRING", "TEXT"], b"hello, clipboard"), part(&["image/png"], &[1, 2, 3])])]);
    assert_eq!(replies, "");
}

#[test]
fn a_new_write_takes_the_place_of_one_that_has_not_ended() {
    let (clips, replies) = said(&[BEGIN.into(), data("text/plain", &b("one")), format!("{BEGIN}:id=2"), data("text/plain", &b("two")), END.into()]);
    assert_eq!(clips, [Clip::Write(Asker { id: "2".into(), ..Asker::default() }, vec![part(&["text/plain"], b"two")])]);
    assert_eq!(replies, "");
}

#[test]
fn what_is_wrong_ends_a_write_with_one_answer() {
    let long = "x".repeat(300);
    let wrong = [data("text/plain", "a b="), data("text/plain", "abc\u{e4}"), format!("{END};abcd"), format!("{END}:mime=;abcd"), format!("{END}:mime=??;abcd"), data(&long, "abcd"), data("two words", "abcd"), format!("type=walias:mime={};?", b("a/b")), format!("type=walias;{}", b("a/b"))];
    for packet in wrong {
        let (clips, replies) = said(&[format!("{BEGIN}:id=7"), data("text/plain", &b("one")), packet.clone(), data("text/plain", &b("two")), END.into(), END.into()]);
        assert_eq!((clips, replies.as_str()), (vec![], "\x1b]5522;type=write:status=EINVAL:id=7\x1b\\"), "{packet}");
    }
    // Text that stops within a byte.
    assert_eq!(said(&[BEGIN.into(), data("text/plain", "abcde"), END.into()]).1, "\x1b]5522;type=write:status=EINVAL\x1b\\");
}

#[test]
fn what_means_nothing_is_passed_over() {
    for packet in ["", "type=read", "type=read;?", "type=read;", "type=", "type=wdata", "type=walias", "nothing", "type=wdata:mime=dGV4dA==;abcd"] {
        assert_eq!(said(&[packet.into()]), (vec![], String::new()), "{packet}");
    }
    let many: String = (0..65).map(|n| format!("a/{n} ")).collect();
    assert_eq!(said(&[format!("type=read;{}", b(many))]), (vec![], String::new()));
}

#[test]
fn a_write_that_never_ends_holds_no_more_than_it_may() {
    // The same names again and again are held once, and too many of them end it.
    let alias = |n: usize| format!("type=walias:mime={};{}", b("a/b"), b(format!("a/{n}")));
    let same: Vec<String> = [BEGIN.into(), data("a/b", "")].into_iter().chain((0..5000).map(|_| alias(1))).chain([END.into()]).collect();
    assert_eq!(said(&same).0, [Clip::Write(Asker::default(), vec![part(&["a/b", "a/1"], b"")])]);
    let other: Vec<String> = [BEGIN.into()].into_iter().chain((0..5000).map(alias)).collect();
    assert_eq!(said(&other).1, "\x1b]5522;type=write:status=EINVAL\x1b\\");
    let kinds: Vec<String> = [BEGIN.into()].into_iter().chain((0..100).map(|n| data(&format!("a/{n}"), ""))).collect();
    assert_eq!(said(&kinds).1, "\x1b]5522;type=write:status=EINVAL\x1b\\");
}

#[test]
fn sixty_four_megabytes_are_taken_and_no_more() {
    let mut terminal = Terminal::new(Size { rows: 3, columns: 10 }, 0);
    let packet = format!("\x1b]5522;{}\x1b\\", data("a/b", &b(vec![7; 3 << 20])));
    terminal.advance(b"\x1b]5522;type=write\x1b\\");
    (0..21).for_each(|_| terminal.advance(packet.as_bytes()));
    terminal.advance(format!("\x1b]5522;{}\x1b\\", data("a/b", &b(vec![7; 1 << 20]))).as_bytes());
    assert_eq!(terminal.take_replies(), b"");
    terminal.advance(packet.as_bytes());
    assert_eq!(terminal.take_replies(), b"\x1b]5522;type=write:status=EFBIG\x1b\\");
}

#[test]
fn answers_come_in_pieces_that_are_padded_by_themselves() {
    let asker = Asker { id: "9".into(), ..Asker::default() };
    let answer = asker.told(&[("a/b".into(), vec![65; 5000]), ("c/d".into(), vec![])]);
    let packets: Vec<&str> = answer.split_terminator("\x1b\\").collect();
    let kind = b("a/b");
    assert_eq!(packets[0], "\x1b]5522;type=read:status=OK:id=9");
    assert_eq!(packets[1], format!("\x1b]5522;type=read:status=DATA:mime={kind}:id=9;{}", b(vec![65; 4096])));
    assert_eq!(packets[2], format!("\x1b]5522;type=read:status=DATA:mime={kind}:id=9;{}", b(vec![65; 904])));
    assert_eq!(packets[3..], [format!("\x1b]5522;type=read:status=DATA:mime={}:id=9", b("c/d")).as_str(), "\x1b]5522;type=read:status=DONE:id=9"]);
    let primary = Asker { primary: true, ..Asker::default() };
    assert_eq!(primary.listed(&["a/b".into(), "c/d".into()]), format!("\x1b]5522;type=read:status=OK:loc=primary\x1b\\\x1b]5522;type=read:status=DATA:mime=Lg==;{}\x1b\\\x1b]5522;type=read:status=DONE\x1b\\", b("a/b c/d")));
    assert_eq!(asker.read_failed(Trouble::Refused), "\x1b]5522;type=read:status=EPERM:id=9\x1b\\");
    assert_eq!(asker.written(), "\x1b]5522;type=write:status=DONE:id=9\x1b\\");
}

#[test]
fn a_paste_is_told_of_as_its_authors_wrote_it() {
    let told = pasting(false, &["text/plain".into()], "secret123");
    assert_eq!(told, "\x1b]5522;type=read:status=OK:pw=c2VjcmV0MTIz\x1b\\\x1b]5522;type=read:status=DATA:mime=Lg==:pw=c2VjcmV0MTIz;dGV4dC9wbGFpbg==\x1b\\\x1b]5522;type=read:status=DONE:pw=c2VjcmV0MTIz\x1b\\");
    assert!(pasting(true, &[], "x").starts_with("\x1b]5522;type=read:status=OK:loc=primary:pw="));
    let mut terminal = Terminal::new(Size { rows: 3, columns: 10 }, 0);
    terminal.advance(b"\x1b[?5522$p\x1b[?5522h\x1b[?5522$p");
    assert_eq!(terminal.take_replies(), b"\x1b[?5522;2$y\x1b[?5522;1$y");
}

#[test]
fn what_is_printed_while_a_program_copies_goes_along() {
    let copied = |bytes: &[u8]| {
        let mut terminal = Terminal::new(Size { rows: 3, columns: 10 }, 0);
        terminal.advance(bytes);
        terminal.take_events().into_iter().find_map(|e| if let Event::ClipboardWrite { selection, data } = e { Some((selection, String::from_utf8(data).unwrap())) } else { None })
    };
    let text = "a\x1b]1337;CopyToClipboard=\x07one \x1b[31mä\r\ntwo\tx\x1b]1337;EndCopy\x07b";
    assert_eq!(copied(text.as_bytes()), Some(("c".into(), "one ä\ntwo\tx".into())));
    // Each character once, however it gets to its cell: inserted, joined to the one before,
    // or of two columns at the end of a row.
    for (before, text) in [("\x1b[4h", "abc"), ("\x1b[20h", "a\nb"), ("", "e\u{301}x"), ("", "\u{1f469}\u{200d}\u{1f680}."), ("", "123456789\u{4e00}"), ("\x1b[?117h", "a\nb"), ("\x1b[2 k", "a\nb")] {
        let input = format!("{before}\x1b]1337;CopyToClipboard=\x07{text}\x1b]1337;EndCopy\x07");
        assert_eq!(copied(input.as_bytes()), Some(("c".into(), text.into())), "{before:?}");
    }
    assert_eq!(copied(b"\x1b]1337;CopyToClipboard=font\x07one\x1b]1337;EndCopy\x07"), None);
    assert_eq!(copied(b"one\x1b]1337;EndCopy\x07"), None);
    let endless = [b"\x1b]1337;CopyToClipboard=\x07".as_slice(), &vec![b'x'; 40 << 20], b"\x1b]1337;EndCopy\x07"].concat();
    assert_eq!(copied(&endless), None);
}
