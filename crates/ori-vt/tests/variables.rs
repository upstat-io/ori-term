//! Variables that programs give their terminal.

use ori_vt::Event;
use ori_vt::grid::Size;
use ori_vt::terminal::Terminal;

fn variables(sent: &str) -> Vec<(String, Option<String>)> {
    let mut t = Terminal::new(Size { rows: 3, columns: 20 }, 0);
    t.advance(sent.as_bytes());
    let events = t.take_events();
    events.into_iter().filter_map(|e| if let Event::Variable { name, value } = e { Some((name, value)) } else { None }).collect()
}

#[test]
fn a_program_sets_and_unsets_variables() {
    let set = |name: &str, value: Option<&str>| (name.to_string(), value.map(String::from));
    assert_eq!(variables("\x1b]1337;SetUserVar=branch=bWFpbg==\x07"), [set("branch", Some("main"))]);
    // Without padding, ended the other way, and with a sign in the name.
    assert_eq!(variables("\x1b]1337;SetUserVar=is_vim=dHJ1ZQ\x1b\\"), [set("is_vim", Some("true"))]);
    assert_eq!(variables("\x1b]1337;SetUserVar=a=\x07\x1b]1337;SetUserVar=b\x07"), [set("a", None), set("b", None)]);
}

#[test]
fn what_is_no_variable_or_dangerous_is_none() {
    assert_eq!(variables("\x1b]1337;SetUserVar==YQ==\x07\x1b]1337;SetUserVar=a=%%\x07\x1b]1337;SetUserVar\x07"), []);
    let long = "n".repeat(200);
    assert_eq!(variables(&format!("\x1b]1337;SetUserVar={long}=YQ==\x07")), []);
    // "x\nrm\x1b[A": the controls in it are gone.
    assert_eq!(variables("\x1b]1337;SetUserVar=a=eApybRtbQQ==\x07"), [("a".into(), Some("xrm[A".into()))]);
}
