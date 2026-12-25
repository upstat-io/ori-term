//! Files that programs send or ask for: kitty's OSC 5113, and iTerm2's that are not shown.

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use ori_vt::grid::Size;
use ori_vt::terminal::transfer::{CHUNK, Entry, Fault, Kind, Quiet, Said, Status, Teller, What};
use ori_vt::Terminal;
use std::cell::RefCell;

fn b(text: impl AsRef<[u8]>) -> String {
    STANDARD.encode(text)
}

thread_local! {
    /// What was said in the test that runs on this thread.
    static HEARD: RefCell<Vec<Said>> = const { RefCell::new(Vec::new()) };
}

fn heard() -> Vec<Said> {
    HEARD.take()
}

fn terminal() -> Terminal {
    let mut t = Terminal::new(Size { rows: 3, columns: 20 }, 10);
    t.take_files(|number, said| {
        assert_eq!(number, 7);
        HEARD.with_borrow_mut(|heard| heard.push(said));
    }, 7);
    t
}

/// What a taker of files hears, none of which may show or be answered by itself.
fn hears(bytes: &str) -> Vec<Said> {
    let mut t = terminal();
    t.advance(bytes.as_bytes());
    assert!(t.take_replies().is_empty() && t.take_events().is_empty(), "{bytes:.80}");
    assert_eq!(t.grid().row(0).text(0..20).trim(), "", "{bytes:.80}");
    heard()
}

fn kitty(commands: &[&str]) -> Vec<Said> {
    hears(&commands.iter().map(|c| format!("\x1b]5113;{c}\x1b\\")).collect::<String>())
}

fn whats(said: Vec<Said>, id: &str) -> Vec<What> {
    said.into_iter().map(|s| { assert_eq!(s.id, id); s.what }).collect()
}

#[test]
fn a_program_sends_files_step_by_step() {
    let name = b("~/a b.txt");
    let said = kitty(&[
        "ac=send;id=s1;q=1",
        &format!("ac=file;id=s1;fid=f1;n={name};sz=5;mod=1700000000000000001;prm=420;zip=zlib;tt=rsync"),
        &format!("ac=file;id=s1;fid=f2;n={};ft=directory", b("/d")),
        &format!("ac=data;id=s1;fid=f1;d={}", b("abc")),
        &format!("id=s1;d={};fid=f1;ac=end_data", b("de")),
        "ac=finish;id=s1",
    ]);
    let file = Entry { file: "f1".into(), name: Some("~/a b.txt".into()), kind: Kind::Regular, size: Some(5), modified: Some(1_700_000_000_000_000_001), permissions: Some(420), packed: true, delta: true };
    let data = |data: &str, last| What::Data { file: "f1".into(), data: data.into(), last };
    assert_eq!(whats(said, "s1"), [
        What::Send { quiet: Quiet::Faults, waits: true },
        What::File(file),
        What::File(Entry { file: "f2".into(), name: Some("/d".into()), kind: Kind::Directory, ..Entry::default() }),
        data("abc", false),
        data("de", true),
        What::Finish,
    ]);
}

#[test]
fn a_program_asks_for_files_and_may_think_better_of_it() {
    let said = kitty(&["ac=receive;id=r;sz=2;q=2", &format!("ac=file;id=r;fid=0;n={}", b("~/x")), "ac=cancel;id=r"]);
    assert_eq!(whats(said, "r"), [
        What::Receive { quiet: Quiet::Nothing, count: 2 },
        What::File(Entry { file: "0".into(), name: Some("~/x".into()), ..Entry::default() }),
        What::Cancel,
    ]);
}

/// Whoever takes files decides without it, as it does not hide the word well.
#[test]
fn a_password_and_unknown_keys_change_nothing() {
    let plain = kitty(&["ac=send;id=a"]);
    assert_eq!(kitty(&["ac=send;id=a;pw=c2hhMjU2OjE=;new=1;x"]), plain);
}

#[test]
fn what_cannot_be_read_is_nobodys_or_that_files() {
    let long = "x".repeat(257);
    for command in ["", "ac=send", "ac=send;id=", "ac=send;id=a b", "ac=send;id=\u{e9}", "ac=other;id=a", "id=a", "ac=file;id=a;fid=$(x)", &format!("ac=send;id={long}"), "ac=status;id=a;st=T0s="] {
        assert_eq!(kitty(&[command]), [], "{command}");
    }
    let nameless = |name: &str| {
        let [Said { what: What::File(entry), .. }] = &kitty(&[&format!("ac=file;id=a;fid=1;n={name}")])[..] else { panic!("{name:.80}") };
        entry.name.is_none()
    };
    for name in ["", "!", &b(b"\xff\xfe"), &b("a".repeat(256)), &b("a/".repeat(2049))] {
        assert!(nameless(name), "{name:.80}");
    }
    assert!(!nameless(&b("a".repeat(255))) && !nameless(&b("a/".repeat(2048))));
    for data in ["d=!", &format!("d={}", "A".repeat((256 << 10) + 4))] {
        assert_eq!(whats(kitty(&[&format!("ac=data;id=a;fid=1;{data}")]), "a"), [What::Broken { file: "1".into() }]);
    }
    let odd = kitty(&["ac=file;id=a;fid=1;sz=-5;mod=x;prm=-1;ft=pipe"]);
    assert_eq!(whats(odd, "a"), [What::File(Entry { file: "1".into(), ..Entry::default() })]);
}

/// Nobody waits for an answer that never comes, and nothing shows.
#[test]
fn without_a_taker_nothing_happens() {
    let mut t = Terminal::new(Size { rows: 3, columns: 20 }, 10);
    t.advance(b"\x1b]5113;ac=send;id=a\x1b\\\x1b]1337;File=:YQ==\x07x");
    assert!(t.take_events().is_empty() && t.take_replies().is_empty());
    assert_eq!(t.grid().row(0).text(0..20).trim(), "x");
}

/// The terminal can be looked at while a disk is slow, and takes nothing before that is over.
#[test]
fn each_piece_is_taken_before_the_next_is_read() {
    let mut t = terminal();
    let sent = b"\x1b]5113;ac=send;id=a\x07after";
    let taken = t.advance_some(sent);
    assert_eq!(&sent[taken..], b"after");
    assert!(heard().is_empty());
    let done = t.take_work().unwrap().run();
    assert_eq!(heard().len(), 1);
    t.finish(done);
}

#[test]
fn a_reset_does_not_end_who_takes_files() {
    let mut t = terminal();
    t.advance(b"\x1b]1337;MultipartFile=\x07\x1bc\x1b]1337;FilePart=YWJj\x07\x1b]5113;ac=finish;id=a\x1b\\");
    assert_eq!(heard().len(), 4);
}

/// The data of a file from iTerm2's sequences, and how it ended.
fn unnamed(bytes: &str) -> (Option<Entry>, Vec<u8>, &'static str) {
    let (mut entry, mut all, mut end) = (None, Vec::new(), "open");
    for what in whats(hears(bytes), "") {
        match what {
            What::Send { quiet, waits } => assert_eq!((quiet, waits), (Quiet::Nothing, false)),
            What::File(file) => (entry, all, end) = (Some(file), Vec::new(), "open"),
            What::Data { data, last, .. } => {
                assert!(data.len() <= 48 << 10 && end == "open");
                all.extend(data);
                end = if last { "whole" } else { "open" };
            }
            What::Broken { .. } => end = "broken",
            What::Finish => {}
            What::Cancel => end = "canceled",
            What::Receive { .. } => panic!(),
        }
    }
    (entry, all, end)
}

#[test]
fn a_file_of_iterm2_that_is_not_shown_is_sent() {
    let file: Vec<u8> = (0..200_000u32).map(|n| (n * 7) as u8).collect();
    let told = Entry { name: Some("a.bin".into()), size: Some(200_000), ..Entry::default() };
    let keys = format!("name={};size=200000", b("a.bin"));
    let text = b(&file);
    assert_eq!(unnamed(&format!("\x1b]1337;File={keys}:{text}\x07")), (Some(told.clone()), file.clone(), "whole"));
    for size in [1, 3, 4, 1000, 70_001] {
        let text = if size < 1000 { &text[..400] } else { &text };
        let parts: String = text.as_bytes().chunks(size).map(|p| format!("\x1b]1337;FilePart={}\x07", str::from_utf8(p).unwrap())).collect();
        let whole = STANDARD.decode(text).unwrap();
        assert_eq!(unnamed(&format!("\x1b]1337;MultipartFile={keys};inline=0\x07{parts}\x1b]1337;FileEnd\x07")), (Some(told.clone()), whole, "whole"), "{size}");
    }
    assert_eq!(unnamed("\x1b]1337;File=:YQ\x07"), (Some(Entry::default()), b"a".to_vec(), "whole"), "without padding or a name");
    assert_eq!(unnamed("\x1b]1337;File=:\x07"), (Some(Entry::default()), vec![], "whole"));
}

#[test]
fn a_file_of_iterm2_that_ends_wrong_is_told_so() {
    let begin = "\x1b]1337;MultipartFile=\x07\x1b]1337;FilePart=YWJj\x07";
    assert_eq!(unnamed(&format!("{begin}\x1b]1337;FilePart=!!!!\x07")).2, "broken");
    assert_eq!(unnamed(&format!("{begin}\x1b]1337;MultipartFile=inline=1\x07\x1b]1337;FilePart=YWJj\x07")).2, "canceled");
    assert_eq!(unnamed(&format!("{begin}\x1b]1337;File=:YQ==\x07")).1, b"a");
    // A whole picture is no part of it.
    assert_eq!(unnamed(&format!("{begin}\x1b]1337;File=inline=1:YQ==\x07\x1b]1337;FileEnd\x07")).2, "whole");
    for command in ["FilePart=YWJj", "FileEnd", "File=YWJj", "File=inline=1:YWJj"] {
        assert_eq!(hears(&format!("\x1b]1337;{command}\x07")), [], "{command}");
    }
}

fn fields(packet: &str) -> Vec<String> {
    let inner = packet.strip_prefix("\x1b]5113;").unwrap().strip_suffix("\x1b\\").unwrap();
    inner.split(';').map(|field| match field.split_once('=') {
        Some((key @ ("st" | "n" | "d"), value)) => format!("{key}={}", String::from_utf8(STANDARD_NO_PAD.decode(value).unwrap()).unwrap()),
        _ => field.into(),
    }).collect()
}

#[test]
fn answers_are_told_as_the_program_wants_them() {
    let to = |quiet| Teller { id: "s".into(), quiet };
    let all = [
        (Status::Done { name: None, size: None }, "st=OK"),
        (Status::Started("~/x"), "st=STARTED|n=~/x"),
        (Status::Progress(7), "st=PROGRESS|sz=7"),
        (Status::Done { name: Some("~/x"), size: Some(9) }, "st=OK|n=~/x|sz=9"),
        (Status::Canceled, "st=CANCELED"),
    ];
    for (status, says) in all {
        let told = to(Quiet::All).status("f", status).unwrap();
        assert_eq!(fields(&told).join("|"), format!("ac=status|id=s|fid=f|{says}"));
        assert_eq!((to(Quiet::Faults).status("f", status), to(Quiet::Nothing).status("f", status)), (None, None));
    }
    for (fault, code) in [(Fault::Refused, "EPERM"), (Fault::Missing, "ENOENT"), (Fault::Busy, "EBUSY"), (Fault::Failed, "EIO"), (Fault::Invalid, "EINVAL"), (Fault::TooLarge, "EFBIG"), (Fault::TooMany, "EMFILE"), (Fault::Full, "ENOSPC")] {
        let told = to(Quiet::Faults).status("", Status::Fault(fault, "a; b")).unwrap();
        assert_eq!(fields(&told).join("|"), format!("ac=status|id=s|st={code}:a; b"));
        assert_eq!(to(Quiet::Nothing).status("", Status::Fault(fault, "")), None);
    }
}

#[test]
fn a_list_and_data_are_told_however_quiet() {
    let to = Teller { id: "s".into(), quiet: Quiet::Nothing };
    let entry = Entry { file: "2".into(), name: Some("/a/l".into()), kind: Kind::Symlink, size: Some(3), modified: Some(-5), permissions: Some(0o644), ..Entry::default() };
    assert_eq!(fields(&to.listed("q", &entry, "1", "t")).join("|"), "ac=file|id=s|fid=q|st=2|n=/a/l|ft=symlink|sz=3|mod=-5|prm=420|pr=1|d=t");
    assert_eq!(fields(&to.all_listed("/home/a")).join("|"), "ac=status|id=s|st=OK|n=/home/a");
    let data = "x".repeat(CHUNK + 1);
    let told = to.data("f", data.as_bytes(), true);
    let packets: Vec<_> = told.split_inclusive("\x1b\\").map(fields).collect();
    assert_eq!((packets.len(), &packets[0][0], &packets[1][0], packets[1][3].as_str()), (2, &"ac=data".to_string(), &"ac=end_data".to_string(), "d=x"));
    assert_eq!(packets[0][3].len(), 2 + CHUNK);
    assert!(!to.data("f", b"x", false).contains("end_data"));
    assert_eq!(to.data("f", b"", true), "\x1b]5113;ac=end_data;id=s;fid=f\x1b\\");
    assert_eq!(to.data("f", b"", false), "");
}

/// ZMODEM and trzsz begin with bytes that any file can hold. Whoever answers them by itself
/// types into the shell of whoever looks at such a file.
#[test]
fn what_looks_like_the_start_of_a_transfer_is_answered_by_nobody() {
    let starts = [
        "**\x18B00000000000000\r\u{8a}\x11",
        "rz\r**\x18B00000000000000\r\n\x11",
        "**\x18B0100000023be50\r\n\x11",
        "*\x18A\0\0\0\0\0\0\0",
        "*\x18C\0\0\0\0\0\0\0\0\0",
        "::TRZSZ:TRANSFER:S:1.1.0:1234567890100\r\n",
        "::TRZSZ:TRANSFER:R:1.1.0:1234567890100:7431\r\n",
    ];
    for start in starts {
        let mut t = terminal();
        t.advance(start.as_bytes());
        t.advance(b"\x1b[Hafter");
        assert!(t.take_replies().is_empty() && t.take_events().is_empty() && heard().is_empty(), "{start:?}");
        assert_eq!(t.grid().row(0).text(0..5), "after", "{start:?}");
    }
}
