//! What iTerm2 has under its own number, OSC 1337.

use ori_vt::grid::Size;
use ori_vt::palette::{Slot, Style};
use ori_vt::terminal::{CursorShape, Sequence};
use ori_vt::{Event, Terminal};

fn run(commands: &[&str]) -> Terminal {
    let mut t = Terminal::new(Size { rows: 3, columns: 20 }, 10);
    commands.iter().for_each(|c| t.advance(format!("\x1b]1337;{c}\x07").as_bytes()));
    t
}

fn events(commands: &[&str]) -> Vec<Event> {
    run(commands).take_events()
}

fn copied(data: &[u8]) -> Event {
    Event::ClipboardWrite { selection: "c".into(), data: data.into() }
}

#[test]
fn a_directory_is_on_the_machine_that_the_shell_named() {
    let at = |place: &str| [Event::Directory(place.into())];
    assert_eq!(events(&["CurrentDir=/a b"]), at("file:///a%20b"));
    assert_eq!(events(&["RemoteHost=me@far", "CurrentDir=/srv"]), at("file://far/srv"));
    assert_eq!(events(&["RemoteHost=me@far", "RemoteHost=", "CurrentDir=/srv"]), at("file:///srv"));
}

/// The marks that follow it speak for themselves.
#[test]
fn the_version_of_a_shells_script_changes_nothing() {
    for version in ["ShellIntegrationVersion=16;bash", "ShellIntegrationVersion=5"] {
        let mut t = run(&[version]);
        assert!(t.take_events().is_empty() && t.take_replies().is_empty(), "{version}");
    }
}

#[test]
fn text_is_copied_whole_or_in_parts() {
    assert_eq!(events(&["Copy=:aGVsbG8="]), [copied(b"hello")]);
    assert_eq!(events(&["Copy=2;a:aGU=", "Copy=3;a:bGw=", "Copy=3;b:eA==", "Copy=4;a:bw=="]), [copied(b"hello")]);
    assert_eq!(events(&["Copy=2;a:aGU=", "Copy=4;a:"]), [copied(b"he")]);
    for no in [&["Copy=:%%"][..], &["Copy=aGVsbG8="], &["Copy=3;a:aGU=", "Copy=4;a:"], &["Copy=2;a:aGU=", "Copy=4;b:"], &["Copy=2;a:aGU="]] {
        assert_eq!(events(no), [], "{no:?}");
    }
}

/// A part of it would look like all of it.
#[test]
fn a_copy_that_is_too_long_is_none() {
    let part = format!("Copy=3;a:{}", "QUFB".repeat(1 << 20));
    let mut t = run(&["Copy=2;a:"]);
    (0..8).for_each(|_| t.advance(format!("\x1b]1337;{part}\x07").as_bytes()));
    t.advance(b"\x1b]1337;Copy=4;a:\x07");
    assert_eq!(t.take_events(), []);
}

#[test]
fn the_size_of_a_cell_is_told() {
    let mut t = run(&[]);
    t.resize(Size { rows: 3, columns: 20 }, (9, 18));
    t.advance(b"\x1b]1337;ReportCellSize\x07");
    assert_eq!(t.take_replies(), b"\x1b]1337;ReportCellSize=18.0;9.0\x1b\\");
}

#[test]
fn the_cursor_takes_its_shape() {
    for (value, shape) in [("0", CursorShape::Block), ("1", CursorShape::Bar), ("2", CursorShape::Underline)] {
        assert_eq!(run(&[&format!("CursorShape={value}")]).cursor_shape(), shape);
    }
    assert_eq!(run(&["CursorShape=1", "CursorShape=3"]).cursor_shape(), CursorShape::Bar);
}

#[test]
fn the_history_goes_and_the_screen_stays() {
    let mut t = run(&[]);
    t.advance(b"1\r\n2\r\n3\r\n4\x1b]1337;ClearScrollback\x07");
    assert_eq!((t.grid().scrollback(), t.grid().row(2).text(0..1)), (0, "4".into()));
}

#[test]
fn attention_is_asked_for_and_the_keyboard_is_not_taken() {
    for how in ["yes", "once", "fireworks", "flash"] {
        assert_eq!(events(&[&format!("RequestAttention={how}")]), [Event::Attention], "{how}");
    }
    assert_eq!(events(&["RequestAttention=no", "StealFocus"]), []);
}

#[test]
fn a_notification_has_its_parts() {
    let told = |command: &str| match &events(&[command])[..] {
        [Event::Notify(notice)] => Some((notice.title.clone(), notice.body.clone())),
        _ => None,
    };
    assert_eq!(told("Notification=title=VGl0bGU=;subtitle=c3Vi;message=Ym9keQ==;image=L2V0Yy9wYXNzd2Q="), Some(("Title".into(), "sub\nbody".into())));
    assert_eq!(told("Notification=message=Ym9keQ=="), Some((String::new(), "body".into())));
    assert_eq!(told("Notification=title=%%"), None);
}

#[test]
fn colours_have_the_names_that_iterm2_gives_them() {
    let get = |command: &str, slot| run(&[command]).palette().get(slot);
    for (key, slot) in [("fg", Slot::Foreground), ("bg", Slot::Background), ("bold", Slot::Style(Style::Bold)), ("underline", Slot::Style(Style::Underline)), ("selbg", Slot::SelectionBackground), ("selfg", Slot::SelectionForeground), ("curbg", Slot::Cursor), ("curfg", Slot::CursorText)] {
        assert_eq!(get(&format!("SetColors={key}=010203"), slot), Some([1, 2, 3]), "{key}");
    }
    for (index, key) in ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"].into_iter().enumerate() {
        assert_eq!(get(&format!("SetColors={key}=f00"), Slot::Indexed(index as u8)), Some([255, 0, 0]), "{key}");
        assert_eq!(get(&format!("SetColors=br_{key}=f00"), Slot::Indexed(index as u8 + 8)), Some([255, 0, 0]), "br_{key}");
    }
    for value in ["srgb:0a0b0c", "rgb:0a0b0c", "p3:0a0b0c"] {
        assert_eq!(get(&format!("SetColors=fg={value}"), Slot::Foreground), Some([10, 11, 12]), "{value}");
    }
    assert_eq!(get("SetColors=fg=i:196", Slot::Foreground), Some([255, 0, 0]));
    let tab = |commands: &[&str]| run(commands).palette().tab();
    assert_eq!((tab(&["SetColors=tab=010203"]), tab(&["SetColors=tab=010203", "SetColors=tab=default"])), (Some([1, 2, 3]), None));
    // A preset is a theme, and that is the person's to choose.
    for no in ["preset=Dark", "fg=red", "fg=+1+1+1", "what=010203", "fg"] {
        assert_eq!(events(&[&format!("SetColors={no}")]), [], "{no}");
    }
}

/// Each would open, run, move or show something of the person's because some output says so.
#[test]
fn what_is_not_obeyed_goes_to_plugins_and_nowhere_else() {
    for command in ["OpenURL=:aHR0cDovL2E=", "SetProfile=x", "SetProfileProperty=a=e30=", "SetBackgroundImageFile=L2E=", "SetWindowFrame=0;0;9;9", "ReportWindowFrame", "ReportScreenFrames", "ReportVariable=YQ==", "Custom=id=secret:do it", "Disinter", "ClearCapturedOutput"] {
        let mut t = run(&[command]);
        assert_eq!(t.take_events(), [Event::Unhandled { kind: Sequence::Osc, data: format!("1337;{command}").into_bytes() }], "{command}");
        assert!(t.take_replies().is_empty(), "{command}");
    }
}

#[test]
fn the_older_number_is_understood_and_a_font_is_not() {
    let mut t = run(&[]);
    t.advance(b"\x1b]50;CursorShape=1\x07");
    assert_eq!(t.cursor_shape(), CursorShape::Bar);
    t.advance(b"\x1b]50;SetMark\x07\x1b]50;?\x07\x1b]50;-misc-fixed\x07");
    assert!(t.take_replies().is_empty());
}
