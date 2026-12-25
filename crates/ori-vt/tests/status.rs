//! What programs say they are doing, and how they learn whether they can be seen.

use ori_vt::grid::Size;
use ori_vt::terminal::{Event, State, Terminal};

fn after(text: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 3, columns: 20 }, 0);
    t.advance(text.as_bytes());
    t
}

fn told(reports: &[&str]) -> Terminal {
    after(&reports.iter().map(|r| format!("\x1b]7501;{r}\x1b\\")).collect::<String>())
}

fn ids(t: &Terminal) -> Vec<&str> {
    t.statuses().iter().map(|s| s.id.as_str()).collect()
}

fn news(t: &mut Terminal) -> usize {
    t.take_events().iter().filter(|e| **e == Event::Status).count()
}

#[test]
fn a_report_is_read_and_replaces_the_one_before() {
    let mut t = told(&["state=blocked:kind=permission:progress=40:app=make:title=QnVpbGQ=:msg=TWF5IEk_:new=1:what", "state=blocked:kind=permission:app=make"]);
    assert_eq!(news(&mut t), 2);
    let [s] = t.statuses() else { panic!("{:?}", t.statuses()) };
    assert_eq!((s.state, s.kind, s.progress, s.app.as_deref(), &s.title, &s.message), (State::Blocked, Some("permission"), None, Some("make"), &None, &None));
    let t = told(&["state=working:progress=40:kind=auth:title=QnVpbGQ=:msg=TWF5IEk/"]);
    let s = &t.statuses()[0];
    assert_eq!((s.kind, s.progress, s.title.as_deref(), s.message.as_deref()), (None, Some(40), Some("Build"), Some("May I?")));
    // The same once more is no news.
    assert_eq!(news(&mut told(&["state=done", "state=done"])), 1);
}

#[test]
fn what_is_over_a_limit_or_no_report_is_ignored_whole() {
    let (long, message) = (format!("state=done:id={}", "a".repeat(33)), format!("state=done:msg={}", "YWFh".repeat(683)));
    let whole = format!("state=done:x={}", "y".repeat(4096));
    let many = format!("state=done:id={}", ["a"; 9].join("/"));
    for bad in ["", "state=other", "id=a", "state=done:id=", "state=done:id=a//b", "state=done:id=a b", "?x", &long, &message, &whole, &many] {
        assert!(told(&[bad]).statuses().is_empty(), "{bad:.60}");
    }
    // Pairs that are broken by themselves are left out.
    let t = told(&["state=working:progress=101:app=a b:title=***:msg=G1ttCg==:=:nothing"]);
    let s = &t.statuses()[0];
    assert_eq!((s.progress, &s.app, &s.title, &s.message), (None, &None, &None, &None), "nor is text with controls taken");
}

#[test]
fn clearing_takes_what_is_beneath_along() {
    let all = ["state=working", "state=working:id=build", "state=done:id=build/test", "state=done:id=builder"];
    assert_eq!(ids(&told(&[&all[..], &["state=clear:id=build"]].concat())), ["", "builder"]);
    assert!(told(&[&all[..], &["state=clear"]].concat()).statuses().is_empty());
    // An id that is none must not count as that of everything.
    for bad in ["state=clear:id=", "state=clear:id=/", "state=clear:id=build/"] {
        assert_eq!(told(&[&all[..], &[bad]].concat()).statuses().len(), 4, "{bad}");
    }
}

#[test]
fn the_one_not_heard_of_for_the_longest_goes_first() {
    let reports: Vec<_> = (0..256).map(|n| format!("state=working:id=n{n}")).chain(["state=done:id=n0".into(), "state=done:id=new".into()]).collect();
    let t = told(&reports.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(t.statuses().len(), 256);
    assert!(!ids(&t).contains(&"n1") && ids(&t).ends_with(&["n0", "new"]));
}

#[test]
fn a_new_prompt_ends_what_ran_and_the_person_what_is_over() {
    let all = ["state=working:id=a", "state=blocked:id=b", "state=idle:id=c", "state=done:id=d", "state=error:id=e"];
    let mut t = told(&all);
    t.take_events();
    t.advance(b"\x1b[!p\x1b[?1049h\x1b[?1049l");
    assert_eq!((t.statuses().len(), news(&mut t)), (5, 0), "a soft reset and another screen change nothing");
    t.advance(b"\x1b]133;A\x07");
    assert_eq!(ids(&t), ["d", "e"]);
    assert_eq!(news(&mut t), 1);
    assert!(t.acknowledge() && t.statuses().is_empty() && !t.acknowledge());
    let mut t = told(&all);
    t.take_events();
    t.advance(b"\x1bc");
    assert_eq!((t.statuses().len(), news(&mut t)), (0, 1));
}

#[test]
fn who_waits_for_the_person_comes_first_and_has_the_name_from_above() {
    let t = told(&["state=blocked:id=a/b", "state=working:id=a:app=agent", "state=error:id=c", "state=done"]);
    let first = t.doing().unwrap();
    assert_eq!((first.id.as_str(), t.app_of(first)), ("a/b", Some("agent")));
    assert_eq!(t.app_of(&t.statuses()[2]), None);
}

#[test]
fn conemu_names_a_tab_and_what_it_has_beyond_that_does_nothing() {
    let mut t = after("\x1b]9;3;a; b\x07");
    assert!(matches!(&t.take_events()[..], [ori_vt::Event::Title(title)] if title == "a; b"));
    let mut t = after("x\x1b]9;1;5000\x07\x1b]9;2;look\x07\x1b]9;5\x07\x1b]9;6;macro\x07\x1b]9;7;cmd\x07\x1b]9;8;HOME\x07\x1b]9;10;0\x07\x1b]9;11;note\x07");
    assert_eq!((t.take_events().len(), t.take_replies().len(), t.cursor().column), (0, 0, 1));
}

#[test]
fn programs_can_ask_whether_reports_are_read() {
    assert_eq!(after("\x1b]7501;?\x1b\\").take_replies(), b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\");
}

#[test]
fn a_program_learns_when_it_can_be_seen_once_at_first_and_at_each_change() {
    let mut t = after("\x1b[?998n");
    assert_eq!(t.take_replies(), b"\x1b[?999;1n");
    t.set_visible(false);
    assert!(t.take_replies().is_empty(), "only who asked is told");
    t.advance(b"\x1b[?2033h");
    assert_eq!(t.take_replies(), b"\x1b[?999;2n");
    t.set_visible(false);
    t.set_visible(true);
    assert_eq!(t.take_replies(), b"\x1b[?999;1n");
    t.advance(b"\x1b[?2033l");
    t.set_visible(false);
    assert!(t.take_replies().is_empty());
}

#[test]
fn what_is_done_goes_along_when_a_terminal_is_handed_over() {
    let mut t = told(&["state=blocked:id=a/b:kind=auth:progress=3:app=x:title=QnVpbGQ=:msg=TWF5IEk/", "state=done"]);
    let mut other = Terminal::new(Size { rows: 3, columns: 20 }, 0);
    other.advance(&t.again(usize::MAX));
    assert_eq!(other.statuses(), t.statuses());
}
