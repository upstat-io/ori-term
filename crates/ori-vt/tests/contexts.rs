//! What runs inside of what, as programs of systemd tell it (OSC 3008).

use ori_vt::cell::Mark;
use ori_vt::grid::Size;
use ori_vt::{Event, Terminal};

fn run(text: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 6, columns: 40 }, 50);
    t.advance(text.as_bytes());
    t
}

fn start(fields: &str) -> String {
    format!("\x1b]3008;start={fields}\x1b\\")
}

fn end(fields: &str) -> String {
    format!("\x1b]3008;end={fields}\x1b\\")
}

fn open(t: &Terminal) -> Vec<&str> {
    t.contexts().iter().map(|c| c.id.as_str()).collect()
}

#[test]
fn contexts_open_within_each_other_and_end_with_what_is_in_them() {
    let mut t = run(&[start("a"), start("b"), start("c")].concat());
    assert_eq!(open(&t), ["a", "b", "c"]);
    assert_eq!(t.take_events(), [Event::Contexts, Event::Contexts, Event::Contexts]);
    t.advance(end("b").as_bytes());
    assert_eq!(open(&t), ["a"]);
    // One that is not open has no end.
    t.take_events();
    t.advance(end("b").as_bytes());
    assert_eq!(open(&t), ["a"]);
    assert_eq!(t.take_events(), []);
}

#[test]
fn one_that_is_open_is_come_back_to_with_new_fields() {
    let t = run(&[start("a;user=one;pid=7"), start("b"), start("a;user=two")].concat());
    assert_eq!(open(&t), ["a"]);
    assert_eq!((t.contexts()[0].field("user"), t.contexts()[0].field("pid")), (Some("two"), None));
}

#[test]
fn every_kind_and_field_is_known() {
    for kind in ["service", "session", "shell", "command", "vm", "container", "elevate", "chpriv", "subcontext", "remote", "boot", "app"] {
        assert_eq!(run(&start(&format!("a;type={kind}"))).contexts()[0].kind, Some(kind));
    }
    for field in ["user", "hostname", "machineid", "bootid", "pid", "pidfdid", "comm", "cwd", "cmdline", "vm", "container", "targetuser", "targethost", "sessionid"] {
        assert_eq!(run(&start(&format!("a;{field}=12"))).contexts()[0].field(field), Some("12"), "{field}");
    }
}

#[test]
fn a_field_that_is_wrong_is_left_out_and_the_others_count() {
    let long = "x".repeat(2000);
    let t = run(&start(&format!("a;type=nothing;what=1;pid=-3;pidfdid=x;user;comm=;cwd={long};hostname=here")));
    let context = &t.contexts()[0];
    assert_eq!((context.kind, context.fields.clone()), (None, vec![("hostname", "here".to_string())]));
}

#[test]
fn a_value_holds_what_would_end_it_and_nothing_that_acts() {
    let t = run(&start(r"a;cmdline=a\x3b b\x5cx41\x1b[2J\x0ac\xzz"));
    assert_eq!(t.contexts()[0].field("cmdline"), Some(r"a; b\x41[2Jc\xzz"));
}

#[test]
fn an_id_is_short_and_printable() {
    for good in ["x", "a b", &"x".repeat(64)] {
        assert_eq!(open(&run(&start(good))), [good]);
    }
    for bad in ["", "\u{e9}", &"x".repeat(65)] {
        assert!(run(&start(bad)).contexts().is_empty(), "{bad}");
    }
    assert!(run("\x1b]3008\x07\x1b]3008;start\x07\x1b]3008;begin=a\x07").contexts().is_empty());
}

#[test]
fn no_reset_hides_what_a_program_runs_in_and_a_hangup_ends_it() {
    let mut t = run(&start("a;type=container"));
    t.advance(b"\x1b[!p\x1bc");
    assert_eq!(open(&t), ["a"]);
    // Neither does one that opens more than there may be.
    (0..500).for_each(|i| t.advance(start(&format!("n{i}")).as_bytes()));
    assert_eq!((t.contexts().len(), t.contexts()[0].id.as_str()), (64, "a"));
    t.hang_up();
    assert!(t.contexts().is_empty());
}

fn marks(t: &Terminal) -> Vec<(Mark, Option<i32>)> {
    let grid = t.grid();
    grid.numbers().map(|n| (grid.mark(n).unwrap(), grid.exit(n))).filter(|m| m.0 != Mark::None).collect()
}

fn session(ends: &str) -> String {
    format!("{}$ ls\r\n{}out\r\n{}$ ", start("s;type=shell"), start("c;type=command;cmdline=ls;cwd=/a b"), end(&format!("c;{ends}")))
}

#[test]
fn a_command_ends_in_the_way_it_says() {
    for (ends, exit) in [("exit=success", Some(0)), ("exit=failure;status=3", Some(3)), ("exit=failure", Some(1)), ("exit=crash;signal=SIGSEGV", Some(1)), ("exit=interrupt", None), ("exit=nothing;status=900", None), ("", None)] {
        let mut t = run(&session(ends));
        assert_eq!(marks(&t), [(Mark::Prompt, exit), (Mark::Output, None), (Mark::Prompt, None)], "{ends}");
        assert!(t.take_events().contains(&Event::CommandFinished { exit }));
    }
}

#[test]
fn a_shell_that_marks_its_prompts_itself_is_told_of_only_what_it_leaves_out() {
    let mut t = run("\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07");
    t.take_events();
    t.advance(format!("{}out\r\n{}", start("c;type=command;cmdline=ls;cwd=/a b"), end("c;exit=failure")).as_bytes());
    assert_eq!(marks(&t), [(Mark::Prompt, None), (Mark::Output, None)]);
    assert_eq!(t.take_events(), [Event::Directory("file:///a%20b".into()), Event::Contexts, Event::Contexts]);
    assert_eq!(t.told_line(), Some("ls"));
}

/// A path in a container or on another machine is another place here.
#[test]
fn a_directory_counts_only_where_the_terminal_is() {
    for kind in ["vm", "container", "remote"] {
        let mut t = run(&(start(&format!("a;type={kind};cwd=/x")) + &start("s;type=shell;cwd=/etc")));
        assert!(!t.take_events().iter().any(|e| matches!(e, Event::Directory(_))), "{kind}");
    }
    let mut t = run(&start("s;type=shell;hostname=far/away;cwd=/etc"));
    assert!(t.take_events().contains(&Event::Directory("file://faraway/etc".into())));
}
