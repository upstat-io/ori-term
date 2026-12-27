//! What lies under the pointer and leads somewhere: a link that a program marked, an
//! address, or words that may be the path of a file. Nothing here looks at files, and
//! nothing on the screen is ever looked up on a network.

use crate::find::{Match, Text};
use crate::select::Place;
use ori_vt::cell::Hyperlink;
use ori_vt::grid::Grid;
use ori_vt::unseen::is_unseen;
use regex::Regex;
use std::ops::Range;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Address(String),
    File(Reading),
}

/// A way to read words as a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub path: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub target: Target,
    pub place: Match,
    /// The program said so, and its text may say something else.
    pub marked: bool,
}

/// Kinds of address that go without the two slashes.
const BARE: [&str; 5] = ["mailto", "tel", "sms", "magnet", "urn"];

/// More characters than any system takes in a path.
const LONGEST: usize = 4096;

/// Rows that a marked link is followed up and down. It is looked for whenever the pointer
/// moves, and a program can mark all that it ever printed as one.
const MOST_ROWS: u64 = 1024;

/// What finds addresses of these kinds. None if no kind can be read.
pub fn pattern(kinds: &[String]) -> Option<Regex> {
    let named = |k: &&String| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    let kinds: Vec<_> = kinds.iter().filter(named).map(|k| format!("{}{}", regex::escape(k), if BARE.contains(&k.to_ascii_lowercase().as_str()) { ":" } else { "://" })).collect();
    if kinds.is_empty() {
        return None;
    }
    // The signs that no address has, and those that frame one in text.
    Regex::new(&format!(r#"(?i)\b(?:{})[^\s\x00-\x1f\x7f<>"`{{}}|\\^]+"#, kinds.join("|"))).ok()
}

/// What an address starts with, before the colon.
pub fn kind(address: &str) -> Option<&str> {
    let (kind, _) = address.split_once(':')?;
    let plain = kind.starts_with(|c: char| c.is_ascii_alphabetic()) && kind.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    plain.then_some(kind)
}

/// Without what belongs to the sentence around it. A closing bracket is part of it only
/// if it was opened there too.
pub fn trimmed(text: &str) -> &str {
    let mut text = text;
    while let Some(last) = text.chars().next_back() {
        let open = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '*' | '…' | '。' | '，' => None,
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            '）' => Some('（'),
            '」' => Some('「'),
            _ => break,
        };
        if open.is_some_and(|open| text.matches(open).count() >= text.matches(last).count()) {
            break;
        }
        text = &text[..text.len() - last.len_utf8()];
    }
    text
}

/// The ways to read words as a path, the likeliest first, each with its place in them.
fn readings(words: &str) -> Vec<(Range<usize>, Reading)> {
    let mut all: Vec<(Range<usize>, Reading)> = Vec::new();
    let mut add = |start: usize, text: &str, line, column| {
        let reading = Reading { path: text.into(), line, column };
        // What only leads somewhere because everything does is no path.
        if !text.is_empty() && !text.chars().all(|c| "./-~".contains(c)) && !all.iter().any(|(_, r)| *r == reading) {
            all.push((start..start, reading));
        }
    };
    let opened = words.trim_start_matches(['(', '[', '{', '*', '（', '「']);
    let start = words.len() - opened.len();
    let text = trimmed(opened);
    // After a sign that sets it apart, as in --out=a/b.
    let mut starts = vec![start];
    starts.extend(text.find('=').map(|at| start + at + 1));
    for start in starts {
        let text = &text[start - (words.len() - opened.len())..];
        let (path, line, column) = numbered(text);
        // Before a commit and after it, as git writes them.
        let bare = ["a/", "b/"].iter().find_map(|p| path.strip_prefix(p));
        add(start, path, line, column);
        if path != text {
            add(start, text, None, None);
        }
        if let Some(bare) = bare {
            add(start + 2, bare, line, column);
        }
    }
    for (range, reading) in &mut all {
        let rest = &words[range.start..];
        let after = rest.strip_prefix(reading.path.as_str()).unwrap_or(rest);
        let tail = if reading.line.is_some() { trimmed(after).len() } else { 0 };
        range.end = range.start + reading.path.len() + tail;
    }
    all
}

/// A path with the line and column that tools write behind it: `a.rs:3:7`, `a.cs(3,7)`,
/// `a.md#L3`.
fn numbered(text: &str) -> (&str, Option<u32>, Option<u32>) {
    let number = |t: &str| t.parse::<u32>().ok().filter(|n| *n > 0);
    if let Some((path, line)) = text.rsplit_once("#L")
        && let Some(line) = number(line)
    {
        return (path, Some(line), None);
    }
    if let Some((path, inside)) = text.strip_suffix(')').and_then(|t| t.rsplit_once('(')) {
        let (line, column) = inside.split_once(',').unwrap_or((inside, ""));
        if let Some(line) = number(line) {
            return (path, Some(line), number(column.trim()));
        }
    }
    let mut parts = text.splitn(4, ':');
    let (path, first, second) = (parts.next().unwrap_or(text), parts.next(), parts.next());
    // On Windows the drive has a colon too.
    let (path, first, second) = match first {
        Some(rest) if path.len() == 1 && rest.starts_with(['/', '\\']) => (&text[..2 + rest.len()], second, parts.next().and_then(|r| r.split(':').next())),
        _ => (path, first, second),
    };
    match first.and_then(number) {
        Some(line) => (path, Some(line), second.and_then(number)),
        None => (text, None, None),
    }
}

fn holds(found: &Match, at: Place) -> bool {
    found.start <= at && at < found.end
}

/// What a program marked at a cell, with all of it that hangs together there.
pub fn marked(grid: &Grid, at: Place) -> Option<Link> {
    let row = grid.line(at.line)?;
    let own = row.extra(at.column)?.link.clone()?;
    // Cells that were written at once share theirs, and an address may be long.
    let same = |row: &ori_vt::cell::Row, column| row.extra(column).and_then(|e| e.link.as_ref()).is_some_and(|l| Arc::ptr_eq(l, &own) || **l == *own);
    let width = grid.size().columns;
    let (mut start, mut end) = (at, Place { line: at.line, column: at.column + 1 });
    let left = |row: &ori_vt::cell::Row, from: usize| (0..from).rev().take_while(|c| same(row, *c)).last().unwrap_or(from);
    let right = |row: &ori_vt::cell::Row, from: usize| (from..row.len()).take_while(|c| same(row, *c)).last().map_or(from, |c| c + 1);
    start.column = left(&row, start.column);
    end.column = right(&row, end.column);
    // On to the rows beside it, for as long as it reaches the edge.
    while start.column == 0 && start.line > grid.numbers().start && at.line - start.line < MOST_ROWS {
        let Some(row) = grid.line(start.line - 1).filter(|r| r.len() >= width && same(r, width - 1)) else { break };
        start = Place { line: start.line - 1, column: left(&row, width - 1) };
    }
    while end.column >= width && end.line - at.line < MOST_ROWS {
        let Some(row) = grid.line(end.line + 1).filter(|r| same(r, 0)) else { break };
        end = Place { line: end.line + 1, column: right(&row, 0) };
    }
    let Hyperlink { uri, .. } = &*own;
    Some(Link { target: Target::Address(uri.clone()), place: Match { start, end }, marked: true })
}

/// An address in the text at a cell.
pub fn address(grid: &Grid, at: Place, pattern: &Regex) -> Option<Link> {
    let text = Text::around(grid, at.line);
    pattern.find_iter(&text.all).find_map(|found| {
        let address = trimmed(found.as_str());
        let place = text.span(grid, found.start()..found.start() + address.len());
        holds(&place, at).then(|| Link { target: Target::Address(address.into()), place, marked: false })
    })
}

/// The ways to read what is at a cell as a path.
pub fn files(grid: &Grid, at: Place) -> Vec<Link> {
    let text = Text::around(grid, at.line);
    let parts = |c: char| c.is_whitespace() || c.is_control() || "\"'`<>|\u{2500}\u{2502}".contains(c);
    let mut start = 0;
    for words in text.all.split(parts) {
        let from = start;
        start += words.len() + text.all[start + words.len()..].chars().next().map_or(0, char::len_utf8);
        if words.is_empty() || words.len() > LONGEST || !holds(&text.span(grid, from..from + words.len()), at) {
            continue;
        }
        let link = |(range, reading): (Range<usize>, Reading)| Link { target: Target::File(reading), place: text.span(grid, from + range.start..from + range.end), marked: false };
        return readings(words).into_iter().map(link).filter(|l| holds(&l.place, at)).collect();
    }
    Vec::new()
}

/// The ways to read words as a path that stand nowhere.
pub fn paths(words: &str) -> Vec<Link> {
    let nowhere = Match { start: Place { line: 0, column: 0 }, end: Place { line: 0, column: 0 } };
    readings(words).into_iter().map(|(_, r)| Link { target: Target::File(r), place: nowhere, marked: false }).collect()
}

/// An address as it is shown before it is opened. What would turn the text around, or
/// not show, is written out: such signs are there to deceive.
pub fn shown(address: &str) -> String {
    address.chars().flat_map(|c| if is_unseen(c) { c.escape_unicode().collect::<Vec<_>>() } else { vec![c] }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::Terminal;
    use ori_vt::grid::Size;

    fn terminal(columns: usize, text: &str) -> Terminal {
        let mut t = Terminal::new(Size { rows: 6, columns }, 100);
        t.advance(text.as_bytes());
        t
    }

    fn kinds() -> Regex {
        pattern(&["http", "https", "mailto"].map(String::from)).unwrap()
    }

    /// The addresses found when the pointer goes over every cell.
    fn all(t: &Terminal) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        for line in t.grid().numbers() {
            for column in 0..t.grid().size().columns {
                if let Some(Link { target: Target::Address(a), .. }) = address(t.grid(), Place { line, column }, &kinds())
                    && all.last() != Some(&a)
                {
                    all.push(a);
                }
            }
        }
        all
    }

    #[test]
    fn a_link_in_large_letters_is_what_shows_of_it() {
        let t = terminal(40, "at https://a.example/b\x1b#6");
        let found = address(t.grid(), Place { line: 0, column: 5 }, &kinds()).unwrap();
        assert_eq!((found.target, found.place.columns(0, 40)), (Target::Address("https://a.example".into()), 3..20));
    }

    #[test]
    fn an_address_ends_where_the_sentence_goes_on() {
        for (text, found) in [
            ("see https://a.example/b.", "https://a.example/b"),
            ("(https://a.example/b)", "https://a.example/b"),
            ("(at https://a.example/b_(c)).", "https://a.example/b_(c)"),
            ("[docs](https://a.example/b)", "https://a.example/b"),
            ("**https://a.example/b**", "https://a.example/b"),
            ("\"https://a.example/?q=1&r=2#x\", and", "https://a.example/?q=1&r=2#x"),
            ("https://a.example/b, or", "https://a.example/b"),
            ("<https://a.example/b>", "https://a.example/b"),
            ("https://a.example/b\\n", "https://a.example/b"),
            ("HTTPS://A.example", "HTTPS://A.example"),
            ("http://[::1]:80/x", "http://[::1]:80/x"),
            ("mailto:a@b.example;", "mailto:a@b.example"),
            ("https://a.example/ü漢", "https://a.example/ü漢"),
        ] {
            assert_eq!(all(&terminal(60, text)), [found], "{text}");
        }
        for text in ["xhttps://a.example", "http:/a", "ssh://a.example", "https://", "javascript:alert(1)"] {
            assert!(all(&terminal(60, text)).is_empty(), "{text}");
        }
        assert!(pattern(&[]).is_none() && pattern(&["(".into()]).is_none());
    }

    #[test]
    fn an_address_after_a_tab_is_found_where_it_stands() {
        for columns in [80, 30] {
            let t = terminal(columns, "\r\nTo sign in, visit:\r\n\r\n\thttps://login.example.com/a/1a2b3c4d5e6f\r\n\r\n");
            assert_eq!(all(&t), ["https://login.example.com/a/1a2b3c4d5e6f"], "{columns}");
            let link = address(t.grid(), Place { line: 3, column: 8 }, &kinds()).unwrap();
            assert_eq!(link.place.start, Place { line: 3, column: 8 });
            assert_eq!(address(t.grid(), Place { line: 3, column: 7 }, &kinds()), None);
        }
    }

    #[test]
    fn an_address_cut_by_the_width_is_whole_from_each_of_its_rows() {
        let t = terminal(20, "at https://a.example/one/two/three-and-four/five on\r\nhttps://b.example");
        assert_eq!(all(&t), ["https://a.example/one/two/three-and-four/five", "https://b.example"]);
        let link = address(t.grid(), Place { line: 1, column: 4 }, &kinds()).unwrap();
        assert_eq!((link.place.start, link.place.end), (Place { line: 0, column: 3 }, Place { line: 2, column: 8 }));
        assert_eq!(address(t.grid(), Place { line: 2, column: 8 }, &kinds()), None);
    }

    #[test]
    fn what_a_program_marked_is_taken_whole_and_apart_from_its_text() {
        let t = terminal(10, "\x1b]8;;https://evil.example\x1b\\https://bank.example\x1b]8;;\x1b\\ x");
        let link = marked(t.grid(), Place { line: 1, column: 3 }).unwrap();
        assert_eq!(link.target, Target::Address("https://evil.example".into()));
        assert_eq!((link.place.start, link.place.end), (Place { line: 0, column: 0 }, Place { line: 1, column: 10 }));
        assert_eq!(marked(t.grid(), Place { line: 2, column: 1 }), None);
        // Two beside each other are two.
        let t = terminal(10, "\x1b]8;;a:b\x1b\\ab\x1b]8;;a:c\x1b\\cd\x1b]8;;\x1b\\");
        assert_eq!(marked(t.grid(), Place { line: 0, column: 1 }).unwrap().place.end.column, 2);
    }

    #[test]
    fn links_of_one_id_and_other_addresses_are_two() {
        let t = terminal(10, "\x1b]8;id=x;a:b\x1b\\ab\x1b]8;id=x;a:c\x1b\\cd\x1b]8;;\x1b\\");
        let at = |column| marked(t.grid(), Place { line: 0, column }).unwrap();
        assert_eq!((at(0).target, at(0).place.end.column), (Target::Address("a:b".into()), 2));
        assert_eq!((at(3).target, at(3).place.start.column), (Target::Address("a:c".into()), 2));
    }

    #[test]
    fn one_link_over_all_of_the_history_is_followed_so_far_and_no_further() {
        let mut t = Terminal::new(Size { rows: 6, columns: 10 }, 5000);
        t.advance(format!("\x1b]8;;a:b\x1b\\{}", "x".repeat(10 * 5000)).as_bytes());
        let found = marked(t.grid(), Place { line: 2500, column: 4 }).unwrap().place;
        assert_eq!((found.start, found.end), (Place { line: 2500 - MOST_ROWS, column: 0 }, Place { line: 2500 + MOST_ROWS, column: 10 }));
    }

    #[test]
    fn words_are_read_as_the_paths_that_tools_write() {
        let first = |text: &str, column| match files(terminal(60, text).grid(), Place { line: 0, column }).into_iter().next() {
            Some(Link { target: Target::File(r), place, .. }) => Some((r.path, r.line, r.column, place.start.column..place.end.column)),
            _ => None,
        };
        let is = |path: &str, line, column, place| Some((path.to_string(), line, column, place));
        assert_eq!(first(" --> src/a.rs:12:5", 8), is("src/a.rs", Some(12), Some(5), 5..18));
        assert_eq!(first("a.cs(3,7): error", 1), is("a.cs", Some(3), Some(7), 0..9));
        assert_eq!(first("see docs/a.md#L4.", 6), is("docs/a.md", Some(4), None, 4..16));
        assert_eq!(first("in (lib/b.py:9),", 7), is("lib/b.py", Some(9), None, 4..14));
        assert_eq!(first("--out=x/y z", 7), is("--out=x/y", None, None, 0..9));
        assert_eq!(first(r"C:\a\b.c:4", 3), is(r"C:\a\b.c", Some(4), None, 0..10));
        assert_eq!(first("Makefile", 0), is("Makefile", None, None, 0..8));
        assert_eq!(first("'~/a b'", 2), is("~/a", None, None, 1..4));
        for nothing in ["...", "--", "/", "~", "   "] {
            assert_eq!(first(nothing, 0), None, "{nothing}");
        }
        let paths = |text: &str| files(terminal(60, text).grid(), Place { line: 0, column: 7 }).into_iter().map(|l| if let Target::File(r) = l.target { r.path } else { String::new() }).collect::<Vec<_>>();
        assert_eq!(paths("--out=x/y"), ["--out=x/y", "x/y"]);
        assert_eq!(paths("+++ b/src/a.rs"), ["b/src/a.rs", "src/a.rs"]);
        assert_eq!(paths("odd:12:name"), ["odd", "odd:12:name"]);
    }

    #[test]
    fn signs_that_deceive_are_written_out() {
        assert_eq!(shown("https://a.example/\u{202e}gpj.exe"), "https://a.example/\\u{202e}gpj.exe");
        assert_eq!(shown("https://ü.example"), "https://ü.example");
        for range in ['\0'..='\u{1f}', '\u{7f}'..='\u{9f}', '\u{ad}'..='\u{ad}', '\u{61c}'..='\u{61c}', '\u{115f}'..='\u{1160}', '\u{180e}'..='\u{180e}', '\u{200b}'..='\u{200f}', '\u{2028}'..='\u{202e}', '\u{2060}'..='\u{206f}', '\u{3164}'..='\u{3164}', '\u{feff}'..='\u{feff}', '\u{ffa0}'..='\u{ffa0}', '\u{fff9}'..='\u{fffb}', '\u{e0000}'..='\u{e007f}'] {
            for c in range {
                assert_eq!(shown(&format!("https://a{c}.example")), format!("https://a{}.example", c.escape_unicode()));
            }
        }
        assert_eq!((kind("vscode://x"), kind("//x"), kind("a b:c"), kind("C:\\x")), (Some("vscode"), None, None, Some("C")));
    }
}
