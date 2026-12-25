//! The bell as programs want it, and the notes that they send.

use ori_vt::grid::Size;
use ori_vt::music::Note;
use ori_vt::palette::Slot;
use ori_vt::terminal::{Event, Terminal};

fn after(text: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 3, columns: 20 }, 0);
    t.advance(text.as_bytes());
    t
}

fn bell(text: &str) -> Option<Note> {
    match after(&format!("{text}\x07")).take_events().pop() {
        Some(Event::Bell(note)) => note,
        other => panic!("{other:?}"),
    }
}

fn played(text: &str) -> Vec<Vec<Option<u8>>> {
    let events = after(text).take_events().into_iter();
    events.filter_map(|e| if let Event::Music(notes) = e { Some(notes.iter().map(|n| n.key).collect()) } else { None }).collect()
}

#[test]
fn a_program_can_change_its_bell_and_have_it_back() {
    let usual = Note { key: Some(66), sounds: 125.0, rests: 0.0, volume: 7 };
    assert_eq!(bell(""), None);
    assert_eq!(bell("\x1b[1 t"), Some(Note { volume: 0, ..usual }));
    assert_eq!(bell("\x1b[3 t"), Some(Note { volume: 3, ..usual }));
    assert_eq!(bell("\x1b[10;440]\x1b[11;60000]"), Some(Note { key: Some(57), sounds: 2000.0, ..usual }));
    // How `setterm` has it silent.
    assert_eq!(bell("\x1b[11;0]"), Some(Note { sounds: 0.0, ..usual }));
    for back in ["\x1b[1 t\x1b[0 t", "\x1b[1 t\x1b[8 t", "\x1b[10;440]\x1b[10]", "\x1b[11;9]\x1b[11]", "\x1b[1 t\x1bc", "\x1b[9 t", "\x1b[12;9]", "\x1b[1 u"] {
        assert_eq!(bell(back), None, "{back:?}");
    }
}

#[test]
fn notes_and_tunes_are_handed_on() {
    assert_eq!(played("\x1b[7;8;1;3;5,~"), [[Some(60), Some(62), Some(64)]]);
    assert_eq!(played("\x1b[|o2 a p b\x0e"), [[Some(57), None, Some(59)]]);
    // What is no music, or none at all.
    for nothing in ["\x1b[7;8,~", "\x1b[|m\x0e", "\x1b[|\x0e", "\x1b[|abc"] {
        assert!(played(nothing).is_empty(), "{nothing:?}");
    }
    assert_eq!(after("\x1b[|cde\x0eok").grid().row(0).text(0..20).trim_end(), "ok");
}

#[test]
fn plain_text_takes_colours_of_the_palette() {
    let t = after("\x1b[1;2;4,|\x1b[2;1;1,|\x1b[1;999;999,|");
    let colour = |slot| t.palette().get(slot);
    assert_eq!((colour(Slot::Foreground), colour(Slot::Background)), (colour(Slot::Indexed(2)), colour(Slot::Indexed(4))));
}
