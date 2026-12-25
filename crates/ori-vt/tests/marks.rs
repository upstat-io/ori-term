//! What shells say about their prompts, and what of it stays with the rows.

use ori_vt::terminal::{Progress, ProgressState};
use ori_vt::{Event, Terminal};
use ori_vt::cell::Mark;
use ori_vt::grid::Size;

fn run(columns: usize, text: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 4, columns }, 50);
    t.advance(text.as_bytes());
    t
}

fn marks(t: &Terminal) -> Vec<(Mark, Option<usize>)> {
    let grid = t.grid();
    grid.numbers().map(|n| (grid.mark(n).unwrap(), grid.typed(n))).filter(|m| *m != (Mark::None, None)).collect()
}

const A: &str = "\x1b]133;A;redraw=0\x07";
const B: &str = "\x1b]133;B\x07";
const C: &str = "\x1b]133;C\x07";

#[test]
fn where_typing_begins_stays_with_its_text_at_any_width() {
    let mut t = run(20, &format!("{A}~/src $ {B}cargo test\r\n{C}ok\r\n{A}two\r\nrows $ {B}ls"));
    let expected = [(Mark::Prompt, Some(8)), (Mark::Output, None), (Mark::Prompt, None), (Mark::Input, Some(7))];
    assert_eq!(marks(&t), expected);
    for columns in [5, 3, 40, 20] {
        t.resize(Size { rows: 4, columns }, (8, 16));
        while t.rewrap_more(100) {}
        assert_eq!(marks(&t), expected, "{columns}");
    }
    // The prompt itself does not fit in a row.
    let mut t = run(5, &format!("{A}~/src $ {B}ls"));
    assert_eq!(marks(&t), [(Mark::Prompt, Some(8))]);
    t.resize(Size { rows: 4, columns: 30 }, (8, 16));
    assert_eq!(marks(&t), [(Mark::Prompt, Some(8))]);
}

#[test]
fn only_a_prompt_for_a_whole_command_counts() {
    let t = run(30, &format!("{A}$ {B}for a in 1\r\n\x1b]133;A;k=s\x07> do\r\n\x1b]133;P;k=c\x07> done\r\n{C}1"));
    assert_eq!(marks(&t), [(Mark::Prompt, Some(2)), (Mark::Further, None), (Mark::Further, None), (Mark::Output, None)]);
    // Drawn anew, as shells do when a line is edited.
    let t = run(30, &format!("{A}$ {B}\r{A}long $ {B}\r\n{A}bare"));
    assert_eq!(marks(&t), [(Mark::Prompt, Some(7)), (Mark::Prompt, None)]);
    // Output that begins before its line does must not hide the prompt.
    let t = run(30, &format!("{A}$ {B}ls{C}\r\na"));
    assert_eq!(marks(&t), [(Mark::Prompt, Some(2))]);
}

#[test]
fn a_fold_stays_with_its_row_and_costs_no_new_drawing() {
    let mut t = run(20, &format!("{A}$ {B}seq 9\r\n{C}1\r\n2\r\n3\r\n4\r\n5\r\n{A}$ "));
    let start = t.grid().numbers().find(|&n| t.grid().mark(n) == Some(Mark::Output)).unwrap();
    let before = (t.grid().revision(), t.grid().stamp(start));
    t.fold(start, true);
    assert_eq!((t.grid().revision(), t.grid().stamp(start)), before);
    for columns in [2, 9] {
        t.resize(Size { rows: 4, columns }, (8, 16));
        while t.rewrap_more(100) {}
        let folded: Vec<_> = t.grid().numbers().filter(|&n| t.grid().is_folded(n)).collect();
        assert!(folded.len() == 1 && t.grid().mark(folded[0]) == Some(Mark::Output), "{columns}: {folded:?}");
    }
    t.fold(u64::MAX, true);
    t.advance(b"\x1b[2J\x1b[3J");
    assert!(t.grid().numbers().all(|n| !t.grid().is_folded(n)));
}

#[test]
fn what_a_command_leaves_on_goes_off_when_it_ends() {
    use ori_vt::mode::Mode;
    // The shell has focus reports and one keyboard flag on by itself.
    let mut t = run(20, &format!("\x1b[?1004h\x1b[>1u{A}$ {B}ssh far\r\n{C}"));
    t.advance(b"\x1b[?1003h\x1b[?1006h\x1b[?25l\x1b[?1004l\x1b[?9001h\x1b[>31u\x1b[>5u broken pipe\r\n");
    assert!(t.mode(Mode::MouseAny) && t.keyboard_flags() == 5);
    t.advance(b"\x1b]133;D;255\x07");
    assert!(!t.mode(Mode::MouseAny) && !t.mode(Mode::MouseSgr) && t.mode(Mode::CursorVisible) && t.mode(Mode::FocusEvents));
    assert!(!t.mode(Mode::Win32Input));
    assert_eq!(t.keyboard_flags(), 1);
    // Without repetition a held key would type one letter from then on.
    t.advance(format!("{A}$ {B}game\r\n{C}\x1b[?8l").as_bytes());
    assert!(!t.mode(Mode::AutoRepeat));
    t.advance(b"\x1b]133;D;137\x07");
    assert!(t.mode(Mode::AutoRepeat));
    // An end without a beginning, as after an empty line, is no reason to touch anything.
    t.advance(b"\x1b[?1000h\x1b]133;D;0\x07");
    assert!(t.mode(Mode::MouseNormal));
}

fn lines(t: &Terminal) -> Vec<String> {
    t.grid().numbers().filter_map(|n| Some(t.grid().line(n)?.text(0..999))).filter(|l| !l.is_empty()).collect()
}

/// A shell that goes up by the rows it drew, clears what follows, and draws again.
fn drawn(up: usize, columns: usize, typed: &str) -> String {
    format!("\r\x1b[{up}A\x1b[J\x1b]133;A;redraw=1\x07{}\r\n{}$ {B}{typed}", "=".repeat(columns), "")
}

#[test]
fn a_prompt_that_the_shell_draws_again_leaves_no_pieces() {
    let mut t = Terminal::new(Size { rows: 8, columns: 20 }, 50);
    t.advance(format!("a line that is longer than twenty\r\n\x1b]133;A;redraw=1\x07{}\r\n$ {B}ls", "=".repeat(20)).as_bytes());
    for columns in [19, 15, 9, 6, 7, 12, 30, 20] {
        t.resize(Size { rows: 8, columns }, (8, 16));
        t.advance(drawn(1, columns, "ls").as_bytes());
        let now = lines(&t);
        assert_eq!(now[now.len() - 2..], ["=".repeat(columns), "$ ls".into()], "{columns}");
        assert_eq!(now.concat().matches('=').count(), columns);
        assert_eq!(now[..now.len() - 2].concat(), "a line that is longer than twenty");
    }
}

#[test]
fn only_the_line_that_a_shell_draws_again_is_cut() {
    let start = |redraw: &str| {
        let mut t = Terminal::new(Size { rows: 8, columns: 12 }, 50);
        t.advance(format!("\x1b]133;A{redraw}\x07top line....\r\n$ {B}typed words").as_bytes());
        t.resize(Size { rows: 8, columns: 6 }, (8, 16));
        (lines(&t), t.cursor())
    };
    let (all, cursor) = start(";redraw=1");
    assert_eq!((all, cursor.row, cursor.column), (vec!["top li".into(), "$ type".into(), "s".to_string()], 2, 1));
    let (last, cursor) = start(";redraw=last");
    assert_eq!((last, cursor.row), (vec!["top li".into(), "ne....".into(), "$ type".into(), "s".to_string()], 3));
    // Who draws nothing again, and who says nothing of commands or of this, loses nothing.
    for quiet in [";redraw=0", "", ";redraw=0;click_events=1", ";click_events=0"] {
        assert_eq!(start(quiet).0.concat(), "top line....$ typed words", "{quiet}");
    }
    // Who takes clicks by their place has an editor that draws, as fish has.
    assert_eq!(start(";click_events=1").0, start(";redraw=1").0);
}

#[test]
fn the_output_of_a_command_is_never_cut() {
    let mut t = run(12, &format!("\x1b]133;A;redraw=1\x07$ {B}ls\r\n{C}twelve chars"));
    t.resize(Size { rows: 4, columns: 6 }, (8, 16));
    assert_eq!(lines(&t).concat(), "$ lstwelve chars");
}

fn exits(t: &Terminal) -> Vec<Option<i32>> {
    let grid = t.grid();
    grid.numbers().filter(|&n| grid.mark(n) == Some(Mark::Prompt)).map(|n| grid.exit(n)).collect()
}

/// Where the console of Windows is between, a row that it does not know of would shift the rest.
#[test]
#[cfg(not(windows))]
fn a_prompt_begins_a_line_unless_it_says_otherwise() {
    let after = |mark: &str| lines(&run(20, &format!("no end\x1b]133;{mark}\x07$ ")));
    for fresh in ["A", "N", "L"] {
        assert_eq!(after(fresh), ["no end", "$"], "{fresh}");
    }
    for same in ["P", "A;k=s", "A;k=r", "B", "Z"] {
        assert_eq!(after(same), ["no end$"], "{same}");
    }
    // Where a line begins there is none too many.
    assert_eq!(lines(&run(20, "a\r\n\x1b]133;L\x07\x1b]133;A\x07b")), ["a", "b"]);
    assert_eq!(marks(&run(20, "x\x1b]133;P;k=i\x07$ ")), [(Mark::Prompt, None)]);
}

#[test]
fn input_that_runs_to_the_end_of_its_line_begins_like_any_other() {
    let t = run(20, "\x1b]133;A\x07$ \x1b]133;I\x07ls\r\nout");
    assert_eq!(marks(&t), [(Mark::Prompt, Some(2))]);
}

#[test]
fn a_command_ends_with_a_code_an_error_or_neither() {
    let end = |fields: &str| {
        let mut t = run(20, &format!("{A}$ {B}x\r\n{C}\x1b]133;D{fields}\x07"));
        let told = t.take_events().into_iter().find_map(|e| if let Event::CommandFinished { exit } = e { Some(exit) } else { None });
        assert_eq!(exits(&t), [told.unwrap()], "{fields}");
        told.unwrap()
    };
    let cases = [("", None), (";0", Some(0)), (";130", Some(130)), (";x", None), (";1;err=", Some(0)), (";0;err=ENOENT", Some(1)), (";0;err=7", Some(7)), (";0;err=0", Some(1)), (";99999999999", None)];
    for (fields, exit) in cases {
        assert_eq!(end(fields), exit, "{fields}");
    }
}

#[test]
fn a_shell_within_a_shell_ends_only_its_own_commands() {
    let shell = |name: &str, kind: &str| format!("\x1b]133;{kind};aid={name}\x07$ {B}");
    let mut t = run(20, &format!("{}bash\r\n{C}\x1b[?1000h", shell("out", "A")));
    t.take_events();
    // What it says before its first prompt is about none of its commands, and not about ours.
    t.advance(b"\x1b]133;D;5;aid=in\x07");
    assert_eq!((t.take_events(), exits(&t)), (vec![], vec![None]));
    t.advance(shell("in", "A").as_bytes());
    assert!(t.is_typed_at(), "it is asked for a command, though one of the outer shell runs");
    t.advance(format!("false\r\n{C}\x1b]133;D;1;aid=in\x07{}exit\r\n{C}", shell("in", "A")).as_bytes());
    assert_eq!(exits(&t), [None, Some(1), None]);
    t.advance(b"\x1b]133;D;3;aid=out\x07");
    assert_eq!(exits(&t), [Some(3), Some(1), None]);
    // The outer one has its input as before it ran the other.
    assert!(!t.mode(ori_vt::mode::Mode::MouseNormal));
    // It asks again, and what is said in the name of the other means nothing to it.
    t.advance(format!("{}x\r\n{C}\x1b]133;D;9;aid=in\x07", shell("out", "A")).as_bytes());
    assert_eq!(exits(&t), [Some(3), Some(1), None, None]);
}

#[test]
fn a_new_prompt_of_the_same_shell_ends_its_command() {
    let start = |kind: &str| {
        let mut t = run(20, &format!("\x1b]133;A;aid=a\x07$ {B}x\r\n{C}"));
        t.take_events();
        t.advance(format!("\x1b]133;{kind};aid=a\x07$ {B}").as_bytes());
        t.take_events()
    };
    assert_eq!(start("N"), [Event::CommandFinished { exit: None }]);
    assert_eq!(start("A"), []);
}

#[test]
fn shells_within_shells_are_bounded() {
    let mut t = run(20, "");
    for i in 0..5000 {
        t.advance(format!("\x1b]133;A;aid=shell{i}\x07\x1b]133;C\x07").as_bytes());
    }
    t.advance(format!("\x1b]133;D;0;aid=shell0\x07\x1b]133;D;0;aid=shell4999\x07\x1b]133;A;aid={}\x07", "x".repeat(5000)).as_bytes());
    assert!(t.is_typed_at());
}

#[test]
fn the_line_that_a_shell_says_it_runs_is_read_in_each_way_it_is_written() {
    let told = |fields: &str| run(40, &format!("{A}$ {B}x\r\n\x1b]133;C{fields}\x07")).told_line().map(String::from);
    let cases = [
        (";cmdline_url=echo%20a%3Bb%20%E2%82%AC%zz", Some("echo a;b \u{20ac}%zz")),
        (";cmdline=echo\\ a\\ \\'b\\'", Some("echo a 'b'")),
        (";cmdline='echo a'", Some("echo a")),
        (";cmdline=$'printf \\'\\\\x\\' \\x41\\101'", Some("printf '\\x' AA")),
        // Nothing in it can act, whoever prints it.
        (";cmdline_url=rm%0D%0A%1B%5B2J", Some("rm[2J")),
        (";cmdline=$'a\\nb\\r\\033'", Some("abr")),
        (";cmdline=\\", None),
        ("", None),
    ];
    for (fields, line) in cases {
        assert_eq!(told(fields).as_deref(), line, "{fields}");
    }
    assert_eq!(told(&format!(";cmdline_url={}", "x".repeat(1 << 20))).unwrap().len(), 8 << 10);
    // The next command has not told its own.
    let mut t = run(40, "\x1b]133;C;cmdline=one\x07\x1b]133;D\x07");
    assert_eq!(t.told_line(), Some("one"));
    t.advance(b"\x1b]133;A\x07\x1b]133;C\x07");
    assert_eq!(t.told_line(), None);
}

#[test]
fn an_editors_marks_are_the_same_and_its_command_line_is_read() {
    let mut t = run(20, "\x1b]633;A\x07$ \x1b]633;B\x07ls\r\n\x1b]633;E;echo\\x20a\\x3bb\\x0a\\\\;nonce\x07");
    assert_eq!(t.told_line(), None, "it does not run yet");
    t.advance(b"\x1b]633;C\x07a\r\n\x1b]633;D;2\x07");
    assert_eq!((marks(&t), exits(&t)), (vec![(Mark::Prompt, Some(2)), (Mark::Output, None)], vec![Some(2)]));
    assert_eq!(t.told_line(), Some("echo a;b\\"));
    t.take_events();
    t.advance(b"\x1b]633;P;Cwd=/a\\x20b;nonce\x07\x1b]633;P;IsWindows=True\x07\x1b]633;P;Prompt=x\x07");
    assert_eq!(t.take_events(), [Event::Directory("/a b".into())]);
}

/// Prompts of further lines and those at the right take no part, and the environment is not
/// for a terminal to know.
#[test]
fn what_else_an_editor_is_told_changes_nothing() {
    let t = run(40, "\x1b]633;A\x07$ \x1b]633;B\x07for\r\n");
    for more in ["F", "G", "H", "I", "EnvJson;{\"A\":\"b\"};n", "EnvSingleStart;1;n", "EnvSingleEntry;A;b;n", "EnvSingleDelete;A;b;n", "EnvSingleEnd;n", "Completions;0;1;2;[]", "Z", ""] {
        let mut one = run(40, "\x1b]633;A\x07$ \x1b]633;B\x07for\r\n");
        one.take_events();
        one.advance(format!("\x1b]633;{more}\x07").as_bytes());
        assert_eq!((marks(&one), lines(&one), one.take_events(), one.take_replies()), (marks(&t), lines(&t), vec![], vec![]), "{more}");
    }
}

#[test]
fn a_place_is_marked_and_takes_no_mark_from_a_shell() {
    let mut t = run(20, &format!("one\x1b]633;SetMark;Id=a\x07\r\n{A}$ {B}\x1b]633;SetMark\x07x\r\n"));
    assert_eq!(marks(&t), [(Mark::Place, None), (Mark::Prompt, Some(2))]);
    let mut next = run(20, "");
    next.go_on(&t.again(10));
    assert_eq!(marks(&next), marks(&t));
    let written = t.written(10);
    let mut again = run(20, "");
    again.print_again(&written);
    assert_eq!(marks(&again)[0], (Mark::Place, None));
}

#[test]
fn a_shell_says_how_far_it_is() {
    let told = |fields: &str| run(20, &format!("\x1b]133;G{fields}\x07")).take_events();
    let at = |percent| [Event::Progress(Some(Progress { state: ProgressState::Normal, percent }))];
    assert_eq!((told(";40;Copying"), told(";200")), (at(40).to_vec(), at(100).to_vec()));
    assert_eq!(told(""), [Event::Progress(None)]);
}

/// A menu, and commands of the terminal, are for the person to open and not for output.
#[test]
fn output_opens_no_menu_and_runs_no_command() {
    let mut t = run(20, "\x1b]133;E;1\x07text\x1b]133;F\x07\x1b]133;H;quit;#;a\x07");
    assert_eq!((lines(&t), marks(&t), t.take_events(), t.take_replies()), (vec!["text".to_string()], vec![], vec![], vec![]));
}

#[test]
fn a_shell_says_what_a_click_does() {
    let of = |fields: &str| format!("{:?}", run(20, &format!("\x1b]133;A;{fields}\x07")).clicks());
    let cases = [("", "Line"), ("cl=line", "Line"), ("cl=m", "Lines"), ("cl=v", "Rows { keeps: false }"), ("cl=w", "Rows { keeps: true }"), ("click_events=1;cl=m", "Told"), ("move-keys=rm,x", "Line")];
    for (fields, clicks) in cases {
        assert_eq!(of(fields), clicks, "{fields}");
    }
    // The next prompt says so again, or it holds no more.
    assert_eq!(format!("{:?}", run(20, &format!("\x1b]133;A;cl=m\x07{A}")).clicks()), "Line");
}

/// As ConEmu has them under one number: prompt, directory and progress.
#[test]
fn a_console_program_tells_its_prompt_directory_and_progress() {
    let mut t = run(20, "\x1b]9;12\x07C:\\>\x1b]9;9;\"C:\\a b\"\x07\x1b]9;4;1;30\x07");
    assert_eq!(marks(&t), [(Mark::Prompt, None)]);
    assert_eq!(t.take_events(), [Event::Directory("C:\\a b".into()), Event::Progress(Some(Progress { state: ProgressState::Normal, percent: 30 }))]);
}
