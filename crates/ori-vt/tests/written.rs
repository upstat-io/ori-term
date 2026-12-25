//! What is written down of a screen prints the same screen again.

use ori_vt::Terminal;
use ori_vt::cell::Mark;
use ori_vt::grid::Size;
use std::path::Path;

fn run(columns: usize, text: &[u8]) -> Terminal {
    let mut t = Terminal::new(Size { rows: 5, columns }, 1000);
    t.advance(text);
    t
}

/// Everything that can be seen of the lines up to the last with something on it.
fn seen(t: &Terminal) -> Vec<String> {
    let one = |t: &Terminal, n: u64| {
        let row = t.grid().line(n).unwrap();
        let cells: Vec<_> = (0..row.used()).map(|c| format!("{:?}{:?}", { let mut cell = row.cells()[c]; cell.flags.0 &= !(1 << 8); (cell.ch, cell.fg, cell.bg, cell.flags) }, row.extra(c))).collect();
        format!("{} {:?} {:?} {:?} {}", cells.concat(), row.mark, row.typed, row.exit, row.wrapped)
    };
    let mut all: Vec<_> = t.grid().numbers().map(|n| one(t, n)).collect();
    // A line that goes on from nothing into nothing is as empty as any other.
    while all.last().is_some_and(|l| l.trim_end_matches("true").trim_end_matches("false") == " None None None ") {
        all.pop();
    }
    all
}

fn again(columns: usize, from: &Terminal) -> Terminal {
    let mut t = Terminal::new(Size { rows: 5, columns }, 1000);
    t.print_again(&from.written(1000));
    t
}

const A: &str = "\x1b]133;A;redraw=0\x07";
const B: &str = "\x1b]133;B\x07";
const C: &str = "\x1b]133;C\x07";

#[test]
fn looks_links_and_wide_letters_come_back() {
    let text = "plain \x1b[1;31mred\x1b[m\r\n\x1b[4:3;58:2::1:2:3;48;5;17mcurly\x1b[0;7m back \x1b[m\r\n\
        \x1b]8;id=x;https://a.b/c\x1b\\link\x1b]8;;\x1b\\ \u{4e2d}\u{6587} e\u{301} \u{1f469}\u{200d}\u{1f680}\r\n\r\n\x1b[42mto the edge\x1b[K\x1b[m\r\nlast";
    for columns in [40, 10, 9, 3] {
        let t = run(columns, text.as_bytes());
        assert_eq!(seen(&again(columns, &t)), seen(&t), "{columns}");
    }
}

#[test]
fn lines_find_their_width_and_keep_their_last_letter() {
    // Exactly as long as the screen is wide, twice that, and one more.
    for length in [10, 20, 21] {
        let line = "abcdefghij".repeat(3)[..length].to_string();
        let t = run(10, format!("{line}\r\nnext\r\n").as_bytes());
        assert_eq!(seen(&again(10, &t)), seen(&t), "{length}");
        let wide = again(50, &t);
        assert_eq!([0, 1].map(|n| wide.grid().line(n).unwrap().text(0..50)), [line, "next".into()]);
    }
}

#[test]
fn commands_are_still_known_and_the_waiting_prompt_is_not_there() {
    let t = run(12, format!("{A}~/src $ {B}ls a b c d\r\n{C}out\r\n\x1b]133;D;2\x07{A}$ {B}true\r\n{C}\x1b]133;D;0\x07{A}$ {B}half typed").as_bytes());
    let mut t2 = again(12, &t);
    let grid = t2.grid();
    let marks: Vec<_> = grid.numbers().filter_map(|n| Some((grid.mark(n)?, grid.typed(n), grid.exit(n)))).filter(|m| m.0 != Mark::None).collect();
    assert_eq!(marks, [(Mark::Prompt, Some(8), Some(2)), (Mark::Output, None, None), (Mark::Prompt, Some(2), Some(0))]);
    assert!(!String::from_utf8(t.written(1000)).unwrap().contains("half typed"));
    assert!(!t2.has_events() && t2.take_replies().is_empty() && !t2.is_typed_at());
    // The first word of the new shell is on the end of a command that never was.
    t2.advance(b"\x1b]133;D;9\x07");
    assert_eq!(t2.grid().exit(3), Some(0));
}

#[test]
fn a_full_screen_program_leaves_what_was_there_before_it() {
    let t = run(20, b"one\r\ntwo\r\n\x1b[?1049h\x1b[Hall of the screen");
    assert_eq!(String::from_utf8(t.written(1000)).unwrap(), "one\r\ntwo\r\n");
    assert_eq!(run(20, b"").written(1000), b"");
}

#[test]
fn only_the_last_lines_are_written_and_whole_ones() {
    let t = run(5, b"first\r\nabcdefghijkl\r\nx\r\ny\r\n");
    assert_eq!(String::from_utf8(t.written(2)).unwrap(), "x\r\ny\r\n");
    assert_eq!(String::from_utf8(t.written(4)).unwrap(), "x\r\ny\r\n");
    assert_eq!(String::from_utf8(t.written(5)).unwrap(), "abcdefghijkl\r\nx\r\ny\r\n");
}

#[test]
fn recorded_sessions_come_back_as_they_were() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/alacritty");
    let recordings = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "recording"));
    let (mut count, mut wrong) = (0, Vec::new());
    for file in recordings {
        let spec: serde_json::Value = serde_json::from_slice(&std::fs::read(file.with_extension("json")).unwrap()).unwrap();
        let [rows, columns] = ["rows", "columns"].map(|k| spec[k].as_u64().unwrap() as usize);
        let mut t = Terminal::new(Size { rows, columns }, 1000);
        t.advance(&std::fs::read(&file).unwrap());
        // What they left running is not of the screen that is written.
        t.advance(b"\x1b]133;D\x07\x1b[?1049l\x1b[?47l\x1b[r\x1b[999;1H\x1b[m\r\n");
        let mut other = Terminal::new(Size { rows, columns }, 1000);
        other.print_again(&t.written(1000));
        let (got, wanted) = (seen(&other), seen(&t));
        if let Some(line) = (0..got.len().max(wanted.len())).find(|&i| got.get(i) != wanted.get(i)) {
            wrong.push(format!("{} line {line}:\n got {:?}\nwant {:?}", file.display(), got.get(line), wanted.get(line)));
        }
        count += 1;
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(count > 40, "only {count} were found");
}
