//! Replays Alacritty's recorded sessions and compares every cell.

use ori_vt::Terminal;
use ori_vt::cell::{Cell, Color, ColorKind, Extra, Flags, Underline};
use ori_vt::grid::Size;
use serde_json::{Value, json};
use std::path::Path;

const NAMED: [&str; 16] = [
    "Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "White", "BrightBlack", "BrightRed", "BrightGreen", "BrightYellow",
    "BrightBlue", "BrightMagenta", "BrightCyan", "BrightWhite",
];

/// Recordings where Alacritty departs from xterm and we follow xterm. One that
/// starts to match must leave this list, so it stays true.
const DEPARTURES: [(&str, &str); 5] = [
    ("decaln_reset", "DECALN homes the cursor"),
    ("deccolm_reset", "DECCOLM does nothing until mode 40 allows it"),
    ("erase_in_line", "EL with a wrap pending erases the last column"),
    ("selective_erasure", "DECSED and DECSEL are supported"),
    ("underline", "SGR 21 is a double underline"),
];

fn color(value: Color, default: &str) -> Value {
    match value.kind() {
        ColorKind::Default => json!(default),
        ColorKind::Indexed(i) => NAMED.get(i as usize).map_or(json!(i), |name| json!(name)),
        ColorKind::Rgb(r, g, b) => json!(format!("#{r:02x}{g:02x}{b:02x}")),
        ColorKind::Either { .. } => unreachable!("Alacritty has none of these"),
    }
}

/// Alacritty keeps the first sixteen palette entries apart from the named
/// colours; both mean the same slot.
fn canonical(value: &Value) -> Value {
    value.as_u64().and_then(|i| NAMED.get(i as usize)).map_or(value.clone(), |name| json!(name))
}

fn flags(cell: &Cell) -> Vec<&'static str> {
    let named = [
        (Flags::BOLD, "BOLD"),
        (Flags::ITALIC, "ITALIC"),
        (Flags::FAINT, "DIM"),
        (Flags::REVERSE, "INVERSE"),
        (Flags::HIDDEN, "HIDDEN"),
        (Flags::STRIKE, "STRIKEOUT"),
        (Flags::WIDE, "WIDE_CHAR"),
        (Flags::SPACER, "WIDE_CHAR_SPACER"),
        (Flags::WRAP_SPACER, "LEADING_WIDE_CHAR_SPACER"),
    ];
    let mut out: Vec<_> = named.iter().filter(|(f, _)| cell.flags.has(*f)).map(|(_, n)| *n).collect();
    match cell.flags.underline() {
        Underline::None => {}
        Underline::Single => out.push("UNDERLINE"),
        Underline::Double => out.push("DOUBLE_UNDERLINE"),
        Underline::Curly => out.push("UNDERCURL"),
        Underline::Dotted => out.push("DOTTED_UNDERLINE"),
        Underline::Dashed => out.push("DASHED_UNDERLINE"),
    }
    out.sort_unstable();
    out
}

fn actual(cell: &Cell, extra: Option<&Extra>) -> Value {
    let text = extra.and_then(|e| e.cluster.as_deref()).map_or(cell.ch.to_string(), String::from);
    let link = extra.and_then(|e| e.link.as_ref()).map(|l| l.uri.as_str());
    let underline = extra.map(|e| e.underline_color).filter(|c| *c != Color::DEFAULT).map(|c| color(c, ""));
    json!([text, color(cell.fg, "Foreground"), color(cell.bg, "Background"), flags(cell), link, underline])
}

/// Unfolds a run into cells written the way `actual` writes them.
fn expected(run: &Value) -> Vec<Value> {
    let texts: Vec<String> = match &run[0] {
        Value::String(s) => s.chars().map(String::from).collect(),
        list => list.as_array().unwrap().iter().map(|t| t.as_str().unwrap().into()).collect(),
    };
    let mut flags: Vec<&str> = run[3].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).filter(|f| *f != "WRAPLINE").collect();
    flags.sort_unstable();
    texts.into_iter().map(|t| json!([t, canonical(&run[1]), canonical(&run[2]), flags, run[4], canonical(&run[5])])).collect()
}

fn replay(name: &str, dir: &Path) -> Result<(), String> {
    let spec: Value = serde_json::from_slice(&std::fs::read(dir.join(format!("{name}.json"))).unwrap()).unwrap();
    let recording = std::fs::read(dir.join(format!("{name}.recording"))).unwrap();
    let number = |key: &str| spec[key].as_u64().unwrap() as usize;
    let mut terminal = Terminal::new(Size { rows: number("rows"), columns: number("columns") }, number("history"));
    // Somebody else goes on with it now and then, as a daemon and its windows do.
    for part in recording.chunks(recording.len() / 7 + 1) {
        let mut next = Terminal::new(terminal.grid().size(), number("history"));
        next.go_on(&terminal.again(number("history")));
        terminal = next;
        terminal.advance(part);
    }
    let (grid, lines) = (terminal.grid(), spec["lines"].as_array().unwrap());
    let numbers = grid.numbers();
    let count = (numbers.end - numbers.start) as usize;
    // Alacritty writes out scrollback it has reserved but not used.
    let unused = lines.len().checked_sub(count).ok_or_else(|| format!("{name}: {count} lines, expected {}", lines.len()))?;
    let (padding, lines) = lines.split_at(unused);
    let blank = actual(&Cell::default(), None);
    if padding.iter().flat_map(|l| l.as_array().unwrap()).flat_map(expected).any(|cell| cell != blank) {
        return Err(format!("{name}: {unused} lines of scrollback are missing"));
    }
    for (index, (number, line)) in numbers.zip(lines).enumerate() {
        let row = grid.line(number).unwrap();
        for (column, wanted) in line.as_array().unwrap().iter().flat_map(expected).enumerate() {
            // Scrollback does not store its blank tail.
            let cell = row.cells().get(column).copied().unwrap_or_default();
            let got = actual(&cell, row.extra(column));
            if got != wanted {
                return Err(format!("{name}: line {index} column {column}\n     got {got}\n  wanted {wanted}"));
            }
        }
    }
    Ok(())
}

#[test]
fn recorded_sessions_match() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/alacritty");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().to_str()?.strip_suffix(".recording").map(String::from))
        .collect();
    names.sort();
    assert!(names.len() >= 40);
    let failures: Vec<String> = names
        .iter()
        .filter_map(|name| {
            let departs = DEPARTURES.iter().find(|(n, _)| n == name);
            match (replay(name, &dir), departs) {
                (Err(e), None) => Some(e),
                (Ok(()), Some((_, why))) => Some(format!("{name}: matches although listed as a departure ({why})")),
                _ => None,
            }
        })
        .collect();
    assert!(failures.is_empty(), "{} of {} differ:\n{}", failures.len(), names.len(), failures.join("\n"));
}
