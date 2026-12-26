//! Codes that several terminals read differently, each with the meaning that wins here.

use ori_vt::Terminal;
use ori_vt::grid::Size;

/// A screen on which nearly every code would do something, and the cursor amid its text.
const BEFORE: &str = "one\r\ntwo\r\nthree\r\nfour\r\nfive\x1b[3;3H";

/// How a meaning shows.
enum Wins {
    /// Nothing at all comes of it.
    Nothing,
    /// Nothing either, but the owner is handed the text, for whoever may know it.
    Handed,
    /// It does what this does, which has one meaning only.
    Same(&'static str),
    /// These rows and the place of the cursor, counted from one, are left, and no answer is given.
    Shows(&'static str, (usize, usize)),
    /// This is the answer, and nothing else changes.
    Says(&'static str),
    /// The answer begins so.
    Begins(&'static str),
    /// Of what the owner of the terminal is told, this is a part, whatever else changes.
    Tells(&'static str),
}
use Wins::*;

struct Left {
    /// Whatever the next one to show this terminal would be given.
    state: String,
    screen: String,
    cursor: (usize, usize),
    replies: String,
    events: String,
}

fn left(bytes: &str) -> Left {
    let mut t = Terminal::new(Size { rows: 6, columns: 20 }, 50);
    t.advance(BEFORE.as_bytes());
    t.take_replies();
    t.take_events();
    t.advance(bytes.as_bytes());
    let replies = t.take_replies().escape_ascii().to_string().replace("\\x1b", "\\e");
    let events = format!("{:?}", t.take_events());
    let rows: Vec<_> = (0..6).map(|r| t.grid().row(r).text(0..usize::MAX)).collect();
    let cursor = (t.cursor().row + 1, t.cursor().column + 1);
    Left { state: t.again(50).escape_ascii().to_string(), screen: rows.join("|").trim_end_matches('|').into(), cursor, replies, events }
}

/// What is wrong with it, if anything is.
fn wrong(bytes: &str, wins: &Wins) -> Option<String> {
    let (was, now) = (left(""), left(bytes));
    let still = now.state == was.state;
    let silent = now.replies.is_empty() && now.events == "[]";
    let said = || format!("screen {:?} cursor {:?} replies {:?} events {} state {}", now.screen, now.cursor, now.replies, now.events, if still { "as before" } else { &now.state });
    let right = match wins {
        Nothing => still && silent,
        Handed => still && now.replies.is_empty() && now.events.starts_with("[Unhandled {") && now.events.matches(" { kind: ").count() == now.events.matches("Unhandled").count(),
        Same(other) => {
            let other = left(other);
            // Two that do nothing would be the same too.
            let does = other.state != was.state || !other.replies.is_empty() || other.events != "[]";
            does && (&now.state, &now.replies, &now.events) == (&other.state, &other.replies, &other.events)
        }
        Shows(screen, cursor) => now.replies.is_empty() && now.screen == *screen && now.cursor == *cursor,
        Says(reply) => still && now.replies == *reply && now.events == "[]",
        Begins(reply) => still && now.replies.starts_with(reply) && now.events == "[]",
        Tells(event) => now.replies.is_empty() && now.events.contains(event),
    };
    (!right).then(said)
}

fn hold(rows: &[(&str, &str, Wins)]) {
    let wrong: Vec<_> = rows.iter().filter_map(|(code, bytes, wins)| wrong(bytes, wins).map(|w| format!("{code} as {bytes:?}: {w}"))).collect();
    assert!(wrong.is_empty(), "{} of {}\n{}", wrong.len(), rows.len(), wrong.join("\n"));
}

const SCREEN: &str = "one|two|three|four|five";

#[test]
fn control_sequences_mean_what_they_do_today() {
    hold(&[
        ("CSI M", "\x1b[M", Shows("one|two|four|five", (3, 1))),
        ("CSI N", "\x1b[NCDE\x0e\x0f", Shows("one|two|thCDE|four|five", (3, 6))),
        ("CSI |", "\x1b[|T120L4C\x0e", Tells("Music")),
        ("CSI ? |", "\x1b[?3|\x1b[2|", Nothing),
        ("CSI s", "\x1b[s\x1b[H\x1b8", Shows(SCREEN, (3, 3))),
        ("CSI s", "\x1b[?69h\x1b[4;9s", Shows(SCREEN, (1, 1))),
        ("CSI u", "\x1b[s\x1b[H\x1b[u", Shows(SCREEN, (3, 3))),
        ("CSI > u", "\x1b[>1u\x1b[?u", Same("\x1b[=1u\x1b[?u")),
        ("CSI ? r", "\x1b[?7s\x1b[?7l\x1b[?7r", Nothing),
        ("CSI ? m", "\x1b[?4m", Says("\\e[>4;0m")),
        ("CSI ? S", "\x1b[?1;1;0S", Begins("\\e[?1;0;")),
        ("CSI > T", "\x1b[>3T", Nothing),
        ("CSI > m", "\x1b[>4;2m\x1b[>4m", Nothing),
        ("CSI > p", "\x1b[>2p", Shows(SCREEN, (3, 3))),
        ("CSI > t", "\x1b[>2t\x1b[>2T", Nothing),
        ("CSI > s", "\x1b[>1s\x1b[>0s", Nothing),
        ("CSI t from 24", "\x1b[30t", Tells("rows: 30")),
        ("CSI 3 t", "\x1b[3;40;50t", Tells("Place(40, 50)")),
        ("CSI T", "\x1b[T", Shows("|one|two|three|four|five", (3, 3))),
        ("CSI T with five", "\x1b[1;1;1;1;1T", Nothing),
        ("CSI ^", "\x1b[2^", Same("\x1b[2T")),
        ("CSI p", "\x1b[65;66p\x1b[0;59p\x1b[1p", Nothing),
        ("CSI q", "\x1b[1q", Nothing),
        ("CSI ; r", "\x1b[2;4r", Shows(SCREEN, (1, 1))),
        ("CSI ; r with four", "\x1b[2;4;1;9r", Nothing),
        ("CSI x", "\x1b[x", Says("\\e[2;1;1;128;128;1;0x")),
        ("CSI z", "\x1b[1z", Nothing),
        ("CSI v, w, }", "\x1b[1v\x1b[1w\x1b[1;2}", Nothing),
        ("CSI k", "\x1b[2k", Shows(SCREEN, (1, 3))),
        ("CSI g", "\x1b[3;9H\x1bH\x1b[2g\x1b[3;3H\t", Shows(SCREEN, (3, 9))),
        ("CSI Z", "\x1b[3;18H\x1b[2Z", Shows(SCREEN, (3, 9))),
        ("CSI SP @", "\x1b[1 @", Shows("ne|wo|hree|our|ive", (3, 3))),
        ("CSI SP A", "\x1b[1 A", Shows(" one| two| three| four| five", (3, 3))),
        ("CSI F", "\x1b[F", Shows(SCREEN, (2, 1))),
        ("CSI ? 6 n", "\x1b[?6n", Says("\\e[?3;3;1R")),
        ("CSI = c", "\x1b[=c", Begins("\\eP!|")),
        ("CSI = others", "\x1b[=1h\x1b[=3l\x1b[=2M\x1b[=1;2C\x1b[=4F\x1b[=1S", Nothing),
        ("CSI <", "\x1b[<1h\x1b[<2M\x1b[<31m\x1b[<0;1;1M", Nothing),
        ("CSI > g", "\x1b[>8g", Nothing),
        ("CSI > 1 h", "\x1b[>1h\x1b[>2h\x1b[>3h\x1b[>5h\x1b[>6h\x1b[>7h", Nothing),
        ("CSI ]", "\x1b[1;4]\x1b[8]\x1b[12;60]", Nothing),
        ("CSI [", "\x1b[[A", Shows("one|two|thAee|four|five", (3, 4))),
        ("CSI !", "\x1b[1m\x1b[!p", Nothing),
        ("CSI _", "\x1b[65;30;97;1;0;1_", Nothing),
        ("CSI y", "\x1b[4;1y\x1b[2;3y", Nothing),
        ("CSI 6 i, 7 i", "\x1b[6i\x1b[7i", Nothing),
        ("CSI 2 J", "\x1b[2J", Shows("", (3, 3))),
        ("CSI 14 t, 16 t", "\x1b[16t", Begins("\\e[6;")),
        ("CSI SP q", "\x1b[4 q\x1b[0 q", Nothing),
        ("CSI SP D", "\x1b[1;2 D", Nothing),
        ("CSI , ~", "\x1b[1;4;1,~", Tells("Music")),
        ("CSI 7 h", "\x1b[7h", Nothing),
        ("CSI 34 l", "\x1b[34l\x1b[34h", Nothing),
        ("Modes 1, 12, 16", "\x1b[1h\x1b[16h\x1b[1l\x1b[16l", Nothing),
        // No program may lock the keyboard.
        ("Mode 2", "\x1b[2h\x1b[2$p\x1b[2l", Says("\\e[2;4$y")),
        ("Modes 18, 19", "\x1b[18h\x1b[19h\x1b[18l\x1b[19l", Nothing),
        ("Modes 40 and up", "\x1b[40h\x1b[42h\x1b[43h\x1b[53h\x1b[60h\x1b[79h", Nothing),
    ]);
}

#[test]
fn private_modes_are_those_of_xterm_and_today() {
    hold(&[
        ("9", "\x1b[?9h\x1b[?9$p", Same("\x1b[?1000h\x1b[?1000l\x1b[?9h\x1b[?9$p")),
        ("10, 13, 14", "\x1b[?10h\x1b[?13h\x1b[?14h\x1b[?10l\x1b[?13l\x1b[?14l", Nothing),
        ("12", "\x1b[?12h\x1bP$q q\x1b\\\x1b[?12l", Says("\\eP1$r1 q\\e\\\\")),
        ("15 to 17, 20 to 22", "\x1b[?15h\x1b[?16h\x1b[?17h\x1b[?20h\x1b[?21h\x1b[?22h", Nothing),
        ("31 to 33", "\x1b[?31h\x1b[?32h\x1b[?33h", Nothing),
        ("34, 35", "\x1b[?35h\x1b[?35l\x1b[?34h\x1b[?34l", Nothing),
        ("40, 41, 44, 46", "\x1b[?40h\x1b[?41h\x1b[?44h\x1b[?46h\x1b[?40l\x1b[?41l\x1b[?44l\x1b[?46l", Nothing),
        ("45", "\x1b[H12345678901234567890ab\x1b[?45h\x1b[4D", Shows("12345678901234567890|abo|three|four|five", (1, 19))),
        ("47", "\x1b[?47h", Shows("", (3, 3))),
        ("50 to 52", "\x1b[?50h\x1b[?51h\x1b[?52h", Nothing),
        ("69", "\x1b[?69h\x1b[4;9s\x1b[1;4H\r\x1b[3;3H\x1b[?69l", Nothing),
        ("80", "\x1bPq#1;2;100;0;0~\x1b\\\x1b[?80h\x1b[?80l", Same("\x1bPq#1;2;100;0;0~\x1b\\")),
        ("1021", "\x1b[?1021h\x1b[?1021$p", Says("\\e[?1021;4$y")),
        ("1010", "\x1b[?1010h\x1b[?1010$p", Same("\x1b[?1010h\x1b[?1010$p\x1b[?1h\x1b[?1l")),
        ("2027", "\x1b[?2027$p", Says("\\e[?2027;1$y")),
        ("8452", "\x1bPq~-~-~-~-~\x1b\\\x1b[?8452h\x1b[?8452l", Same("\x1bPq~-~-~-~-~\x1b\\")),
    ]);
}

#[test]
fn text_styles_are_those_of_ecma_48_and_xterm() {
    hold(&[
        ("2, 4, 5", "\x1b[1;2;4;5mx", Same("\x1b[1m\x1b[2m\x1b[4:1m\x1b[5mx")),
        ("3", "\x1b[3m\x1b[27mx", Same("\x1b[3mx")),
        ("10 to 12", "\x1b[11m\x1b[12m\x1b[10mq", Shows("one|two|thqee|four|five", (3, 4))),
        ("21", "\x1b[1;21mx", Same("\x1b[1m\x1b[4:2mx")),
        ("22, 23", "\x1b[1;3m\x1b[22;23mx", Shows("one|two|thxee|four|five", (3, 4))),
        ("31 to 37", "\x1b[31;44mx", Same("\x1b[38;5;1m\x1b[48;5;4mx")),
        // The drafts that have it mean the usual weight by some of its values, so none is bold.
        ("1:n", "\x1b[1:4mx\x1b[1:400mx", Same("xx")),
        ("76", "\x1b[76mx", Same("x")),
        ("100", "\x1b[100mx", Same("\x1b[48;5;8mx")),
        ("38:2 with four", "\x1b[38:2:9:1:2:3mx", Same("\x1b[38;2;1;2;3mx")),
        ("38:2 with three", "\x1b[38:2:1:2:3mx", Same("\x1b[38;2;1;2;3mx")),
    ]);
}

#[test]
fn strings_end_and_are_never_run() {
    hold(&[
        ("OSC P", "\x1b]P1ff0000\x1b\\", Same("\x1b]4;1;#ff0000\x1b\\")),
        ("OSC R", "\x1b]R\x1b\\", Handed),
        ("DCS $ p", "\x1bP5$pname\x1b\\", Handed),
        ("DCS p", "\x1bP0p\x1b\\", Handed),
        ("DCS 1000 p", "\x1bP1000p%begin 1 1 1", Shows(SCREEN, (3, 3))),
        ("DCS z", "\x1bPzhello\x1b\\", Handed),
        ("DCS {", "\x1bP{dir\x1b\\", Shows(SCREEN, (3, 3))),
        ("DCS $ t", "\x1bP9$tcommand\x1b\\", Nothing),
        ("DCS +", "\x1bP+q544e\x1b\\", Begins("\\eP1+r544e=")),
        ("DCS + digit", "\x1bP+1file\x1b\\", Nothing),
        ("DCS + s", "\x1bP0;1+sabc\x1b\\", Handed),
        ("DCS }", "\x1bP1}abc\x1b\\", Handed),
        ("DCS 1 $ r", "\x1bP$qm\x1b\\", Says("\\eP1$r0m\\e\\\\")),
        ("DCS 0 $ r", "\x1bP$qzz\x1b\\", Says("\\eP0$r\\e\\\\")),
        ("APC", "\x1b_run this\x1b\\\x1b_far2l1\x1b\\\x1b_01\x1b\\", Handed),
        ("APC 8A", "\x1b_\u{8a}LUM\x1b\\", Handed),
        ("PM", "\x1b^hidden\x1b\\", Nothing),
    ]);
}

#[test]
fn escape_sequences_and_controls_are_those_of_ecma_48_and_dec() {
    hold(&[
        ("ESC and a letter", "\x1bA\x1bB\x1bC\x1bI\x1bJ\x1bK\x1bY\x1bi\x1bv", Nothing),
        ("ESC =", "\x1b=", Same("\x1b[?66h")),
        ("ESC Z", "\x1bZ", Same("\x1b[c")),
        ("ESC l", "\x1bl\x1bm", Nothing),
        ("ESC k", "\x1bkname\x1b\\", Tells("name")),
        ("ESC }", "\x1b}", Nothing),
        ("ESC {", "\x1b{", Nothing),
        ("ESC ^", "\x1b^text\x1b\\", Nothing),
        ("ESC <", "\x1b<", Nothing),
        ("ESC :, ESC /, ESC ,", "\x1b:\x1b,A", Nothing),
        ("ESC T", "\x1bT", Nothing),
        ("ESC !, ESC &", "\x1b!C\x1b&@", Nothing),
        ("ESC [, ESC ], ESC _, ESC \\", "\x1b[31m\x1b]2;a\x1b\\\x1b_b\x1b\\\x1b[0m\x1b]2;\x1b\\", Shows(SCREEN, (3, 3))),
        ("ESC *, ESC -", "\x1b*0\x1bNq", Shows("one|two|th─ee|four|five", (3, 4))),
        ("ESC % @", "\x1b%@\x1b%G", Nothing),
        ("ESC % G", "\x1b%G", Nothing),
        ("ESC % 8", "\x1b%8é", Same("é")),
        ("ESC ( K", "\x1b[?42h\x1b(K[", Shows("one|two|thÄee|four|five", (3, 4))),
        ("ESC ( C", "\x1b[?42h\x1b(C[", Shows("one|two|thÄee|four|five", (3, 4))),
        ("ESC ( E", "\x1b[?42h\x1b(E[", Shows("one|two|thÆee|four|five", (3, 4))),
        ("ESC ( Q", "\x1b[?42h\x1b(Q@", Shows("one|two|thàee|four|five", (3, 4))),
        ("ESC ( >", "\x1b(>a", Shows("one|two|thαee|four|five", (3, 4))),
        ("ESC 1, ESC 2", "\x1b1\x1b2", Nothing),
        ("0x80 to 0x9F", "é", Shows("one|two|théee|four|five", (3, 4))),
        // The name of a file could start a sequence with them.
        ("U+0080 to U+009F", "\u{9b}2J", Shows("one|two|th2Je|four|five", (3, 5))),
        ("0x0B, 0x0C", "\x0b\x0c", Shows(SCREEN, (5, 3))),
        ("0x1A, 0x1E", "\x1e\x1b[2\x1a", Nothing),
        ("0x16, 0x19", "\x16\x19", Nothing),
        ("0x0E", "\x1b)0\x0eq\x0f\x1b)B", Shows("one|two|th─ee|four|five", (3, 4))),
        ("0x01, 0x18", "\x01\x1b[2\x18", Nothing),
        ("0x02", "\x02", Nothing),
        ("U+100000", "\u{100000}", Shows("one|two|th\u{100000}ee|four|five", (3, 4))),
    ]);
}

#[test]
fn numbers_of_osc_have_one_meaning_each() {
    hold(&[
        ("0", "\x1b]0;__pw:dir\x1b\\", Tells("__pw:dir")),
        ("2", "\x1b]2;title\x1b\\", Tells("title")),
        ("3", "\x1b]3;/dir\x1b\\", Tells("Directory(\"/dir\")")),
        ("5", "\x1b]5;0;?\x1b\\", Begins("\\e]5;0;rgb:")),
        ("6;1;bg", "\x1b]6;1;bg;red;brightness;255\x1b\\", Tells("PaletteChanged")),
        ("6 with file", "\x1b]6;file:///etc/x\x1b\\", Handed),
        ("10", "\x1b]10;?\x1b\\", Begins("\\e]10;rgb:")),
        ("9", "\x1b]9;hello\x1b\\", Tells("hello")),
        ("9;4", "\x1b]9;4;1;30\x1b\\", Tells("30")),
        ("18, 19", "\x1b]19;?\x1b\\", Begins("\\e]19;rgb:")),
        ("20", "\x1b]20;picture.png\x1b\\", Handed),
        ("21", "\x1b]21;foreground=?\x1b\\", Begins("\\e]21;foreground=")),
        ("22", "\x1b]22;pointer\x1b\\", Tells("ointer")),
        ("26", "\x1b]26\x1b\\", Handed),
        ("30", "\x1b]30;name\x1b\\", Handed),
        ("50", "\x1b]50;CursorShape=1\x1b\\", Same("\x1b[6 q")),
        ("51", "\x1b]51;[\"drop\",\"f\"]\x1b\\", Handed),
        ("60 to 62", "\x1b]60\x1b\\", Handed),
        ("66", "\x1b]66;s=2;x\x1b\\", Shows("one|two|thxe|fo|five", (3, 5))),
        ("68", "\x1b]68;1;text\x1b\\", Handed),
        ("83", "\x1b]83;kill\x1b\\", Handed),
        ("88", "\x1b]88;{}\x1b\\", Handed),
        ("110", "\x1b]10;#123456\x1b\\\x1b]110\x1b\\", Same("\x1b]4;1;#123456\x1b\\\x1b]104;1\x1b\\")),
        ("721", "\x1b]721;<b>x</b>\x1b\\", Handed),
        ("440", "\x1b]440;bell.wav\x1b\\", Handed),
        ("777", "\x1b]777;notify;head;body\x1b\\", Tells("body")),
        ("777 of an agent", "\x1b]777;notify;warp://cli-agent;{}\x1b\\", Nothing),
        ("7770", "\x1b]7770;12\x1b\\\x1b]7770;{}\x1b\\", Handed),
        ("7777", "\x1b]7777;5\x1b\\", Handed),
        ("1338", "\x1b]1338;url=x\x1b\\", Handed),
        ("9001", "\x1b]9001;CmdNotFound;x\x1b\\", Handed),
    ]);
}

#[test]
fn an_answer_ends_as_its_question_did() {
    for end in ["\x07", "\x1b\\"] {
        for asked in ["4;1;?", "10;?", "21;foreground=?"] {
            let mut t = Terminal::new(Size { rows: 6, columns: 20 }, 50);
            t.advance(format!("\x1b]{asked}{end}").as_bytes());
            let answer = String::from_utf8(t.take_replies()).unwrap();
            assert!(answer.starts_with("\x1b]") && answer.ends_with(end), "{asked}: {answer:?}");
            assert_eq!(answer.matches(['\x07', '\\']).count(), 1, "{asked}: {answer:?}");
        }
    }
}

#[test]
fn what_nobody_knows_of_a_notice_is_passed_over() {
    let plain = left("\x1b]99;i=1;news\x1b\\");
    assert!(plain.events.starts_with("[Notify("), "{}", plain.events);
    assert_eq!(left("\x1b]99;i=1:q=7:zz=x;news\x1b\\").events, plain.events);
    hold(&[("99", "\x1b]99;i=1:p=other;news\x1b\\", Nothing)]);
}
