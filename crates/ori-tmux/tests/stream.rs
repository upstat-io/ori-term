//! The talk with a tmux that is not there: what it says is written down here, or made up.

use ori_tmux::{Cell, Hear, News, Side, Talk, Turn};

#[derive(Default)]
struct Heard {
    printed: Vec<(u64, String)>,
    news: Vec<News>,
}

impl Hear for Heard {
    fn output(&mut self, pane: u64, bytes: &[u8]) {
        self.printed.push((pane, String::from_utf8_lossy(bytes).replace('\x1b', "^")));
    }
    fn news(&mut self, news: News) {
        self.news.push(news);
    }
}

/// tmux, as far as it says what it is told to.
struct Other {
    talk: Talk,
    heard: Heard,
    number: u64,
    /// The lines that came, but for those that begin every talk.
    lines: Vec<String>,
}

const ONE: &str = "a87d,100x30,0,0,0";

impl Other {
    /// A session with one window, `@0`, that has one pane, `%0`, which is shown and filled.
    fn begun() -> Self {
        let mut other = Self { talk: Talk::new((100, 30), 1000), heard: Heard::default(), number: 0, lines: Vec::new() };
        other.says("%begin 1 1 0\r\n%end 1 1 0\r\n%session-changed $0 work\r\n");
        other.answer("3.8");
        other.answers(5);
        assert!(other.lines.last().unwrap().starts_with("list-windows"), "{:?}", other.lines);
        other.answer(&format!("@0 1 %0 off 100 {ONE} {ONE} sh"));
        // It was told of a session meanwhile, and asks again.
        other.answer(&format!("@0 1 %0 off 100 {ONE} {ONE} sh"));
        other.talk.show(0);
        other.sent();
        other.filled("$ ");
        other.lines.clear();
        other.heard = Heard::default();
        other
    }

    fn says(&mut self, text: &str) -> Option<String> {
        let left = self.talk.feed(text.as_bytes(), &mut self.heard);
        self.sent();
        left.map(|l| String::from_utf8_lossy(&l).into_owned())
    }

    fn sent(&mut self) {
        let sent = String::from_utf8(self.talk.take_lines()).unwrap();
        self.lines.extend(sent.lines().map(String::from));
    }

    /// Answers the next command.
    fn answer(&mut self, text: &str) {
        self.number += 1;
        let (n, end) = (self.number, if text.is_empty() { "" } else { "\r\n" });
        assert_eq!(self.says(&format!("%begin 5 {n} 1\r\n{text}{end}%end 5 {n} 1\r\n")), None);
    }

    fn answers(&mut self, count: usize) {
        (0..count).for_each(|_| self.answer(""));
    }

    fn refuses(&mut self, why: &str) {
        self.number += 1;
        let n = self.number;
        self.says(&format!("%begin 5 {n} 1\r\n{why}\r\n%error 5 {n} 1\r\n"));
    }

    fn filled(&mut self, screen: &str) {
        self.answer("0:0:30:2:0:::0:0:0:1:0:0:0:0:0:0:1:0:29:0:VT10x:default:0:t");
        self.answer("");
        self.answer(screen);
        self.answers(3);
    }
}

#[test]
fn nothing_is_sent_before_tmux_has_answered_once() {
    let mut other = Other { talk: Talk::new((80, 24), 10), heard: Heard::default(), number: 0, lines: Vec::new() };
    other.talk.typed(0, b"x");
    other.says("%output %0 hello\r\n%window-add @1\r\n");
    assert_eq!(other.lines, [""; 0]);
    other.says("%begin 1 1 0\r\n%end 1 1 0\r\n");
    assert_eq!(other.lines[0], "display-message -p '#{version}'");
    assert!(other.lines.iter().any(|l| l == "refresh-client -C '80x24'"), "{:?}", other.lines);
}

#[test]
fn output_reaches_its_pane_as_it_was_printed() {
    let mut other = Other::begun();
    other.says("%output %0 a\\033[1mb\\134\\015\\012\r\n%extended-output %0 3 : \u{e9}\\303\\251\r\n%output %7 nobody shows this\r\n");
    assert_eq!(other.heard.printed, [(0, "a^[1mb\\\r\n".into()), (0, "\u{e9}\u{e9}".into())]);
}

#[test]
fn a_pane_begins_with_what_it_is_and_hears_nothing_twice() {
    let mut other = Other::begun();
    other.talk.show(1);
    other.talk.show(2);
    other.sent();
    assert_eq!(other.lines.len(), 1, "one after the other: {:?}", other.lines);
    other.says("%output %1 this is in the capture already\r\n");
    other.filled("$ one");
    other.says("%output %1 more\r\n%output %2 not yet\r\n");
    assert_eq!(other.lines.len(), 2);
    other.filled("$ two");
    let of = |pane| other.heard.printed.iter().filter(|p| p.0 == pane).map(|p| p.1.as_str()).collect::<Vec<_>>();
    assert!(of(1)[0].contains("$ one") && of(1)[1..] == ["more"], "{:?}", of(1));
    assert!(of(2).len() == 1 && of(2)[0].contains("$ two"), "{:?}", of(2));
}

#[test]
fn a_pane_that_was_held_back_goes_on_with_all_it_printed() {
    let mut other = Other::begun();
    other.says("%pause %0\r\n");
    assert!(other.lines[0].starts_with("refresh-client -A '%0:continue' ; display-message"), "{:?}", other.lines);
    other.answer("");
    other.says("%continue %0\r\n%output %0 this is in the capture already\r\n");
    other.filled("all of it");
    other.says("%output %0 more\r\n");
    let printed: Vec<_> = other.heard.printed.iter().map(|p| p.1.as_str()).collect();
    assert!(printed.len() == 2 && printed[0].starts_with("^c") && printed[0].contains("all of it") && printed[1] == "more", "{printed:?}");
}

#[test]
fn a_pane_that_is_gone_before_it_was_read_holds_nobody_up() {
    let mut other = Other::begun();
    (1..3).for_each(|pane| other.talk.show(pane));
    other.sent();
    other.answer("0:0:30:2:0");
    // The rest of the line is never answered.
    other.refuses("can't find pane: %1");
    assert!(other.lines.last().unwrap().contains("'%2'"), "{:?}", other.lines);
    other.filled("two");
    assert!(other.heard.printed.last().unwrap().1.contains("two"));
    other.talk.typed(2, b"x");
    other.sent();
    assert_eq!(other.lines.last().unwrap(), "send-keys -t '%2' -H 78");
}

#[test]
fn keys_do_not_wait_for_each_other() {
    let mut other = Other::begun();
    for key in ["a", "\u{e9}", "\x1b[200~"] {
        other.talk.typed(0, key.as_bytes());
        other.sent();
    }
    assert_eq!(other.lines, ["send-keys -t '%0' -H 61", "send-keys -t '%0' -H c3 a9", "send-keys -t '%0' -H 1b 5b 32 30 30 7e"]);
}

#[test]
fn a_size_is_asked_for_once_and_for_all_windows_where_tmux_is_old() {
    let mut other = Other::begun();
    for size in [(90, 20), (90, 20), (91, 20), (92, 20)] {
        other.talk.resize(0, size);
    }
    other.sent();
    assert_eq!(other.lines, ["refresh-client -C '@0:90x20'"], "tmux draws all anew at each");
    // Of those that came meanwhile only the last counts.
    other.answer("");
    assert_eq!(other.lines[1..], ["refresh-client -C '@0:92x20'"]);
    // tmux tells of the size it chose, which changes nothing in what we want.
    other.says("%layout-change @0 a35d,40x11,0,0,0 a35d,40x11,0,0,0 *\r\n");
    other.talk.resize(0, (92, 20));
    other.refuses("bad size argument");
    assert_eq!(other.lines[2..], ["refresh-client -C '92x20'"]);
    other.answer("");
    other.talk.resize(0, (92, 20));
    other.sent();
    assert_eq!(other.lines.len(), 3);
}

#[test]
fn a_divider_that_is_moved_quickly_sends_its_last_place_only() {
    let mut other = Other::begun();
    for cells in 10..20 {
        other.talk.resize_pane(0, Turn::Columns, cells);
    }
    other.sent();
    assert_eq!(other.lines, ["resize-pane -t '%0' -x 10"]);
    other.answer("");
    assert_eq!(other.lines[1..], ["resize-pane -t '%0' -x 19"]);
    other.answer("");
    assert_eq!(other.lines.len(), 2);
}

#[test]
fn a_talk_is_taken_up_where_the_answer_to_us_begins() {
    let mut other = Other { talk: Talk::resumed((100, 30), 10), heard: Heard::default(), number: 0, lines: Vec::new() };
    other.says("ut %0 half a line\r\n%begin 4 1 1\r\nfor another\r\n%end 4 1 1\r\n");
    assert_eq!(other.lines, [""; 0], "a shell may be there by now");
    other.talk.join(77);
    other.sent();
    assert_eq!(other.lines, ["display-message -p 'goes on 77 #{session_name}'"]);
    // What was asked by the one before us is answered yet.
    other.answer("goes on 76 work");
    other.says("%output %0 early\r\n");
    assert_eq!(other.lines.len(), 1);
    other.answer("goes on 77 work");
    assert_eq!(other.heard.news, [News::Session("work".into())]);
    assert_eq!(other.lines[1], "display-message -p '#{version}'");
    other.answer("3.8");
    other.answers(5);
    other.answer(&format!("@0 1 %0 off 100 {ONE} {ONE} sh"));
    assert!(other.heard.printed.is_empty() && matches!(&other.heard.news[..], [.., News::Windows(w)] if w[0].pane == 0), "{:?}", other.heard.news);
}

#[test]
fn windows_are_told_of_with_what_they_are_called() {
    let mut other = Other::begun();
    other.says("%window-add @1\r\n%window-renamed @1 x\r\n");
    assert_eq!(other.lines.len(), 1, "one question at a time");
    let list = format!("@0 0 %0 off 100 {ONE} {ONE} sh\r\n@1 1 %1 off 98 a87e,100x30,0,0,1 a87e,100x30,0,0,1 my long name\r\nnonsense\r\n@2 1 %2 off 0 0000,0x0,0,0,1 x y");
    other.answer(&list);
    let News::Windows(windows) = &other.heard.news[0] else { panic!("{:?}", other.heard.news) };
    let told: Vec<_> = windows.iter().map(|w| (w.window, w.active, w.name.as_deref())).collect();
    assert_eq!(told, [(0, false, Some("sh")), (1, true, Some("my long name"))]);
    assert_eq!(windows[0].shape.root, Cell::Pane { pane: 0, columns: 100, rows: 30 });
    assert_eq!(other.lines.len(), 2, "it changed while it was asked for");
}

#[test]
fn what_tmux_chose_before_it_heard_our_choice_is_not_followed() {
    let mut other = Other::begun();
    other.talk.select_window(1);
    other.sent();
    other.says("%session-window-changed $0 @2\r\n%window-pane-changed @2 %5\r\n");
    assert_eq!(other.heard.news, []);
    other.answer("");
    other.says("%session-window-changed $0 @2\r\n%window-pane-changed @2 %5\r\n");
    assert_eq!(other.heard.news, [News::ActiveWindow(2), News::ActivePane(5)]);
}

#[test]
fn what_the_person_asked_for_and_did_not_get_is_told() {
    let mut other = Other::begun();
    other.talk.split(0, Side::Left);
    other.talk.resize_pane(0, Turn::Rows, 5);
    other.sent();
    assert_eq!(other.lines, ["split-window -h -b -t '%0' -c '#{pane_current_path}'", "resize-pane -t '%0' -y 5"]);
    other.refuses("no space for a new pane\x1b[31m");
    assert_eq!(other.heard.news, [News::Said("no space for a new pane[31m".into())]);
}

/// A name that is refused is repeated as it is, with whatever is in it.
#[test]
fn an_escape_or_a_false_end_within_an_answer_ends_nothing() {
    let mut other = Other::begun();
    other.talk.rename(0, "x");
    other.sent();
    other.number += 1;
    let n = other.number;
    let left = other.says(&format!("%begin 5 {n} 1\r\ninvalid window name: a\r\n%end 1 2 1 \x1b[31m\r\n%end 5 1 1\r\n%exit\r\n\x1b\\\r\n%error 5 {n} 1\r\n%output %0 on\r\n"));
    assert_eq!((left, other.talk.is_over()), (None, false));
    assert_eq!(other.heard.printed, [(0, "on".into())]);
    assert!(matches!(&other.heard.news[..], [News::Said(why)] if why.starts_with("invalid window name")), "{:?}", other.heard.news);
}

#[test]
fn a_message_within_an_answer_is_part_of_it() {
    let mut other = Other::begun();
    other.talk.zoom(0);
    other.sent();
    other.answer("%message hello");
    other.says("%message there\r\n");
    assert_eq!(other.heard.news, [News::Said("there".into())]);
}

#[test]
fn the_terminal_goes_on_where_the_talk_ended() {
    for (last, why) in [("%exit\r\n\x1b\\$ ls", None), ("%exit lost server\r\n\x1b\\$ ls", Some("lost server")), ("%exit detached (from session work)\r\n\x1b\\$ ls", None)] {
        let mut other = Other::begun();
        assert_eq!(other.says(last).as_deref(), Some("$ ls"));
        assert_eq!(other.heard.news, [News::Over(why.map(String::from))]);
    }
    // The program was killed, and a prompt follows.
    let mut other = Other::begun();
    assert_eq!(other.says("%output %0 a\r\n\x1b[?2004h$ ").as_deref(), Some("\x1b[?2004h$ "));
    assert_eq!(other.heard.news, [News::Over(None)]);
}

/// The line to the other machine breaks and the shell here has the terminal again. What was to
/// go to tmux must not be typed there.
#[test]
fn nothing_is_sent_once_something_else_answers() {
    let mut other = Other::begun();
    other.says("client_loop: send disconnect: Broken pipe\r\n");
    assert_eq!(other.heard.news, [News::Doubt("client_loop: send disconnect: Broken pipe".into())]);
    other.talk.typed(0, b"rm");
    other.talk.kill_window(0);
    other.sent();
    assert_eq!(other.lines, [""; 0]);
    // A hook of the person's printed that, and tmux is still there.
    other.says("%output %0 a\r\n");
    assert_eq!(other.lines, ["send-keys -t '%0' -H 72 6d", "kill-window -t '@0'"]);
    other.says("Connection to host closed.\r\n");
    other.talk.typed(0, b"x");
    assert_eq!(other.says("\x1b]2;here\x07$ ").as_deref(), Some("\x1b]2;here\x07$ "));
    other.talk.typed(0, b"y");
    other.sent();
    assert_eq!(other.lines.len(), 2);
}

#[test]
fn the_person_can_leave_whatever_state_it_is_in() {
    let mut other = Other::begun();
    other.says("host$ ");
    other.talk.typed(0, b"x");
    assert_eq!(other.talk.leave(), (&b"\n"[..], b"host$ ".to_vec()));
    assert_eq!((other.talk.take_lines(), other.talk.is_over()), (Vec::new(), true));
    assert_eq!(other.talk.leave().0, b"", "it is told once");
}

#[test]
fn a_tmux_that_is_too_old_is_left_with_a_word() {
    for (version, good) in [("3.8", true), ("3.2a", true), ("3.1c", false), ("2.9", false), ("next-3.9", true), ("openbsd-7.1", true), ("master", true), ("10.0", true)] {
        let mut other = Other { talk: Talk::new((80, 24), 10), heard: Heard::default(), number: 0, lines: Vec::new() };
        other.says("%begin 1 1 0\r\n%end 1 1 0\r\n");
        other.lines.clear();
        other.answer(version);
        let told = other.heard.news.iter().any(|n| matches!(n, News::Said(words) if words.contains(version) && words.contains("3.2")));
        assert_eq!((told, other.lines.contains(&String::new())), (!good, !good), "{version}");
    }
}

/// Numbers that come up one after the other, the same each time.
struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

/// Whether a line is one that we send, with nothing in it but numbers. None of the words that
/// the tests below have others say is in one.
fn is_ours(line: &str) -> bool {
    let plain = line.is_empty() || ["display-message -p ", "refresh-client -", "list-windows -F ", "send-keys -t '%"].iter().any(|b| line.starts_with(b));
    plain && !["EVIL", "`", "$(", "#(", "|", "&", "run", "\x1b", "\x07"].iter().any(|bad| line.contains(bad))
}

/// What a file or a program prints may look like tmux in every way. It must not get us to type
/// anything of its choosing into whatever reads our input.
#[test]
fn nothing_that_is_printed_comes_back_as_typing() {
    let pieces = [
        "%begin 1 1 0\r\n", "%end 1 1 0\r\n", "%begin 5 1 1\r\n", "%end 5 1 1\r\n", "%error 5 1 1\r\n", "%begin 5 2 1\n", "%end 5 2 1\n", "%output %0 EVIL\\033[c\\012\r\n",
        "%extended-output %0 9 : \\033]10;?\\007EVIL\r\n", "%window-add @1\r\n", "%window-renamed @0 '; EVIL #(EVIL)\r\n", "%session-changed $0 `EVIL`\r\n", "%pause %0\r\n",
        "%pause %0'; EVIL\r\n", "%layout-change @0 a87d,100x30,0,0,0 a87d,100x30,0,0,0 *\r\n", "%layout-change @0;EVIL a87d,100x30,0,0,0 x *\r\n", "@0 1 %0 off 100 a87d,100x30,0,0,0 a87d,100x30,0,0,0 $(EVIL)\r\n",
        "EVIL\r\n", "3.8\r\n", "3.8; EVIL\r\n", "0:0:5:1:1:::0:0:0:1:0:0:0:0:0:0:1:0:4:1:Ext 1:bar:1:EVIL\r\n", "\\033[6nEVIL\r\n", "%", "%message EVIL\r\n", "%config-error EVIL\r\n", "%session-window-changed $0 @1\r\n",
    ];
    let mut sent = 0;
    for seed in 1..3000 {
        let (mut dice, mut talk, mut heard) = (Dice(seed), Talk::new((80, 24), 100), Heard::default());
        // Most begin as tmux does, so that they get further.
        if seed % 4 > 0 {
            talk.feed(b"%begin 1 1 0\r\n%end 1 1 0\r\n", &mut heard);
        }
        talk.show(0);
        for _ in 0..60 {
            talk.feed(pieces[dice.below(pieces.len())].as_bytes(), &mut heard);
            for news in heard.news.drain(..) {
                if let News::Windows(windows) = news {
                    windows.iter().for_each(|w| w.shape.panes().iter().for_each(|p| talk.show(*p)));
                }
            }
            let lines = String::from_utf8(talk.take_lines()).unwrap();
            for line in lines.lines() {
                assert!(is_ours(line), "{seed}: {line:?}");
                sent += 1;
            }
        }
    }
    assert!(sent > 10_000, "it got nowhere: {sent}");
}

/// Bytes at random, and good ones that are changed at random and cut anywhere.
#[test]
fn no_bytes_do_harm() {
    let good = format!("%begin 1 1 0\r\n%end 1 1 0\r\n%session-changed $0 a\r\n%begin 5 1 1\r\n3.8\r\n%end 5 1 1\r\n%begin 5 2 1\r\n%end 5 2 1\r\n%begin 5 3 1\r\n%end 5 3 1\r\n%begin 5 4 1\r\n%end 5 4 1\r\n%begin 5 5 1\r\n%end 5 5 1\r\n%begin 5 6 1\r\n%end 5 6 1\r\n%begin 5 7 1\r\n@0 1 %0 off 100 {ONE} {ONE} sh\r\n%end 5 7 1\r\n%output %0 a\\033[mb\r\n%layout-change @0 77dd,100x30,0,0{{50x30,0,0,0,49x30,51,0[49x15,51,0,1,49x14,51,16,2]}} {ONE} *\r\n%exit\r\n\x1b\\");
    for seed in 1..4000 {
        let mut dice = Dice(seed);
        let mut bytes = good.clone().into_bytes();
        for _ in 0..dice.below(12) {
            let at = dice.below(bytes.len());
            match dice.below(3) {
                0 => bytes[at] = dice.below(256) as u8,
                1 => drop(bytes.remove(at)),
                _ => bytes.insert(at, b"%@$\\{}[],0;: \x1b\r\n"[dice.below(16)]),
            }
        }
        let (mut talk, mut heard) = (Talk::new((80, 24), 100), Heard::default());
        talk.show(0);
        let mut at = 0;
        while at < bytes.len() && !talk.is_over() {
            let until = (at + 1 + dice.below(40)).min(bytes.len());
            talk.feed(&bytes[at..until], &mut heard);
            at = until;
        }
        assert!(heard.news.iter().filter(|n| matches!(n, News::Over(_))).count() <= 1);
        assert!(!talk.is_over() || matches!(talk.take_lines().as_slice(), b"" | b"\n"));
    }
}
