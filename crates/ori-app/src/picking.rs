//! Letters on what is on show: addresses, paths, commits, numbers and what the person
//! describes. Typing the letters copies, opens or types it.

use crate::app::App;
use crate::clipboard::Which;
use crate::commands::{act, Declared, Outcome};
use crate::find::{Match, Text};
use crate::keys::Pressed;
use crate::links::{self, Target};
use crate::opening::Rules;
use crate::pane::Pane;
use crate::select::Place;
use crate::theme::Found as Colors;
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_render::screen::{Label, Mark};
use ori_vt::Terminal;
use ori_vt::input::{Key, Mods, Named};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    Copy,
    Open,
    Insert,
}

const DOES: [(&str, Does); 3] = [("copy", Does::Copy), ("open", Does::Open), ("insert", Does::Insert)];

#[derive(Debug, Clone, PartialEq)]
struct Found {
    kind: String,
    text: String,
    place: Match,
    /// What a program marked leads elsewhere than its text says.
    target: Option<Target>,
}

#[derive(Debug)]
pub struct Picking {
    does: Does,
    /// With their letters. The same text has the same ones everywhere.
    all: Vec<(String, Found)>,
    typed: String,
}

/// Which kinds are found, the first before those after it where they overlap.
const KINDS: [(&str, &str); 10] = [
    ("mail", r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+"),
    ("path", r#"(?:[A-Za-z]:\\|\\\\)[^\s"'<>|:*?]+|(?:~|\.{1,2}|[\w@.+-]+)?(?:/[\w@.+%,=-]+)+/?(?::\d+(?::\d+)?)?"#),
    ("uuid", r"\b[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}\b"),
    ("ip", r"\b\d{1,3}(?:\.\d{1,3}){3}(?::\d+|/\d+)?\b|\b(?:[0-9a-fA-F]{1,4}:){1,7}:(?:[0-9a-fA-F]{1,4}(?::[0-9a-fA-F]{1,4})*)?"),
    ("file", r"\b[\w+-][\w@.+-]*\.(?:[A-Za-z][A-Za-z0-9]{1,9}|[chdmorsvR])(?::\d+(?::\d+)?)?\b"),
    ("color", r"#[0-9a-fA-F]{6}(?:[0-9a-fA-F]{2})?\b"),
    ("commit", r"\b[0-9a-f]{7,128}\b"),
    ("address", r"\b0x[0-9a-fA-F]+\b"),
    ("option", r"(?:^|\s)(--[a-z][\w-]+)"),
    ("number", r"\b\d{4,}\b"),
];

fn built_in() -> &'static [(String, Regex)] {
    static ALL: OnceLock<Vec<(String, Regex)>> = OnceLock::new();
    ALL.get_or_init(|| KINDS.iter().map(|(kind, p)| (kind.to_string(), Regex::new(p).expect("checked by a test"))).collect())
}

/// Whether digits and letters are both in it: a plain number or a word is no commit.
fn is_mixed(text: &str) -> bool {
    text.contains(|c: char| c.is_ascii_digit()) && text.contains(|c: char| c.is_ascii_alphabetic())
}

/// Letters for so many things, none of which begins with another, the shortest first.
fn letters(alphabet: &str, count: usize) -> Vec<String> {
    let mut signs: Vec<char> = Vec::new();
    signs.extend(alphabet.to_lowercase().chars().filter(|c| c.is_alphanumeric()));
    let mut seen = Vec::new();
    signs.retain(|c| !seen.contains(c) && { seen.push(*c); true });
    if signs.len() < 2 {
        signs = "asdfghjkl".chars().collect();
    }
    let mut all: std::collections::VecDeque<String> = signs.iter().map(char::to_string).collect();
    let mut taken = 0;
    while all.len() - taken < count {
        // The last of the short ones becomes the beginning of longer ones.
        let shortest = all[0].len();
        let at = all.iter().rposition(|l| l.len() == shortest).unwrap_or(0);
        let Some(begin) = all.remove(at) else { break };
        all.extend(signs.iter().map(|c| format!("{begin}{c}")));
        taken = 0;
    }
    all.into_iter().take(count).collect()
}

/// What is in these lines, from the top down.
fn found(terminal: &Terminal, runs: &[Range<u64>], addresses: Option<&Regex>, own: &[(String, Regex)]) -> Vec<Found> {
    let grid = terminal.grid();
    let mut all: Vec<Found> = Vec::new();
    let shows = |place: &Match| runs.iter().any(|r| place.start.line < r.end && place.end.line >= r.start);
    let mut done = 0;
    // The last link that a program marked, which can go on over many lines.
    let mut over: Option<Match> = None;
    for line in runs.iter().cloned().flatten() {
        // A line that takes several rows is read once.
        if line < done {
            continue;
        }
        let text = Text::around(grid, line);
        let whole = text.span(grid, 0..text.all.len());
        done = whole.end.line.max(line) + 1;
        let mut here: Vec<Found> = Vec::new();
        let mut row = line;
        while row < done {
            let shown = grid.line(row);
            let cells = shown.as_ref().map_or(0, |r| r.len());
            let mut column = 0;
            while column < cells {
                if let Some(end) = over.map(|o| o.end).filter(|end| Place { line: row, column } < *end) {
                    column = if end.line > row { cells } else { end.column };
                    continue;
                }
                let is_marked = shown.as_ref().and_then(|r| r.extra(column)).is_some_and(|e| e.link.is_some());
                let Some(link) = is_marked.then(|| links::marked(grid, Place { line: row, column })).flatten() else {
                    column += 1;
                    continue;
                };
                over = Some(link.place);
                if let Target::Address(address) = &link.target {
                    here.push(Found { kind: "link".into(), text: address.clone(), place: link.place, target: Some(link.target) });
                }
            }
            row += 1;
        }
        let add = |kind: &str, bytes: Range<usize>, target: Option<Target>, here: &mut Vec<Found>| {
            let place = text.span(grid, bytes.clone());
            let free = here.iter().map(|f| f.place).chain(over).all(|f| place.end <= f.start || f.end <= place.start);
            if free && !bytes.is_empty() && shows(&place) {
                here.push(Found { kind: kind.into(), text: text.all[bytes].into(), place, target });
            }
        };
        for (kind, pattern) in own {
            for groups in pattern.captures_iter(&text.all) {
                // What stands in brackets is meant, if there are any.
                if let Some(part) = groups.get(1).or(groups.get(0)) {
                    add(kind, part.range(), None, &mut here);
                }
            }
        }
        for part in addresses.into_iter().flat_map(|p| p.find_iter(&text.all)) {
            let address = links::trimmed(part.as_str());
            add("link", part.start()..part.start() + address.len(), Some(Target::Address(address.into())), &mut here);
        }
        for (kind, pattern) in built_in() {
            for groups in pattern.captures_iter(&text.all) {
                if let Some(part) = groups.get(1).or(groups.get(0)).filter(|p| kind != "commit" || is_mixed(p.as_str())) {
                    let end = part.start() + links::trimmed(part.as_str()).len();
                    add(kind, part.start()..end, None, &mut here);
                }
            }
        }
        here.sort_by_key(|f| f.place.start);
        all.extend(here);
    }
    all
}

impl Picking {
    fn new(does: Does, found: Vec<Found>, alphabet: &str) -> Option<Self> {
        // What came last is most likely meant, and gets the shortest.
        let mut texts: Vec<&str> = Vec::new();
        found.iter().rev().for_each(|f| {
            if !texts.contains(&f.text.as_str()) {
                texts.push(&f.text);
            }
        });
        let letters = letters(alphabet, texts.len());
        let of = |f: &Found| texts.iter().position(|t| *t == f.text).map_or(String::new(), |i| letters[i].clone());
        let all: Vec<_> = found.iter().map(|f| (of(f), f.clone())).collect();
        (!all.is_empty()).then_some(Self { does, all, typed: String::new() })
    }

    fn live(&self) -> impl Iterator<Item = &(String, Found)> {
        self.all.iter().filter(|(letters, _)| letters.starts_with(&self.typed))
    }

    /// Takes a letter. None if nothing has it.
    fn take(&mut self, letter: char) -> Option<Option<Found>> {
        self.typed.push(letter);
        if self.live().next().is_none() {
            self.typed.pop();
            return None;
        }
        Some(self.live().find(|(letters, _)| *letters == self.typed).map(|(_, f)| f.clone()))
    }

    pub fn marks(&self, width: usize, colors: &Colors) -> Vec<Mark> {
        let one = |(_, f): &(String, Found)| {
            let place = f.place;
            (place.start.line..=place.end.line).map(move |line| Mark { line, columns: place.columns(line, width), text: Some(colors.text), back: Some(colors.back), under: None }).collect::<Vec<_>>()
        };
        self.live().flat_map(one).collect()
    }

    /// The letters, at the first cell of each that is on show from this line on.
    pub fn labels(&self, first: u64, colors: &Colors) -> Vec<Label> {
        let place = |f: &Found| if f.place.start.line < first { (first, 0) } else { (f.place.start.line, f.place.start.column) };
        let one = |(letters, f): &(String, Found)| {
            let (line, column) = place(f);
            // Those typed already are gone, so that the eye finds what comes next.
            Label { line, column, text: letters[self.typed.len()..].to_uppercase(), ink: colors.here_text, back: colors.here }
        };
        self.live().map(one).collect()
    }

    pub fn state(&self) -> Value {
        let one = |(letters, f): &(String, Found)| json!({ "letters": letters, "kind": f.kind, "text": f.text, "line": f.place.start.line, "column": f.place.start.column });
        json!({ "does": DOES.iter().find(|d| d.1 == self.does).map(|d| d.0), "typed": self.typed, "found": self.live().map(one).collect::<Vec<_>>() })
    }
}

impl App {
    /// A key while letters are shown, all of which are for them. False if none are.
    pub fn pick_key(&mut self, at: usize, pressed: &Pressed) -> bool {
        let picks = self.console(at, &Values::new()).is_ok_and(|c| c.pane.picking.is_some());
        if !picks {
            // They may have gone without a key.
            self.heed_keys(false);
            return false;
        }
        let Ok(console) = self.console(at, &Values::new()) else { return false };
        let Some(picking) = &mut console.pane.picking else { return false };
        let event = pressed.event();
        let plain = event.mods == Mods::default() || event.mods == Mods::SHIFT;
        // A keyboard with other letters tells which of ours is on the same key.
        let letter = pressed.chords().filter_map(|c| if let Some(Key::Char(c)) = c.key() { Some(c.to_ascii_lowercase()) } else { None });
        let (mut picked, mut ends) = (None, true);
        if event.key == Key::Named(Named::Backspace) && picking.typed.pop().is_some() {
            ends = false;
        } else if plain && let Some(taken) = letter.into_iter().find_map(|l| picking.take(l)) {
            ends = taken.is_some();
            picked = taken.map(|f| (f, picking.does));
        }
        if ends {
            console.pane.stop_picking();
        }
        self.windows[at].refresh();
        if let Some((found, does)) = picked {
            // Shift is for the other thing that one does most.
            let does = match does {
                Does::Copy if event.mods.has(Mods::SHIFT) => Does::Open,
                _ if event.mods.has(Mods::SHIFT) => Does::Copy,
                does => does,
            };
            if let Err(problem) = self.picked(at, found, does) {
                self.fail(format!("{problem:#}"));
            }
        }
        if ends {
            self.heed_keys(false);
        }
        true
    }

    fn picked(&mut self, at: usize, found: Found, does: Does) -> Result<()> {
        match (does, found.target) {
            (Does::Copy, _) => self.clipboards.write(Which::Clipboard, &found.text),
            (Does::Insert, _) => self.paste(at, None, &found.text),
            (Does::Open, Some(Target::Address(address))) => self.open_address(at, &address)?,
            (Does::Open, _) if found.kind == "mail" => self.open_address(at, &format!("mailto:{}", found.text))?,
            (Does::Open, _) => self.open_words(at, &found.text)?,
        }
        Ok(())
    }

    fn pick(&mut self, at: usize, does: Does) -> Result<()> {
        let Rules { letters, patterns, .. } = self.settings.now.links.clone();
        let own: Vec<_> = patterns.into_iter().map(|(kind, p)| Regex::new(&p).map(|r| (kind.clone(), r)).with_context(|| format!("Jump label rule \"{kind}\" in settings has a regular expression error"))).collect::<Result<_>>()?;
        let addresses = self.links.addresses(&self.settings.now.links.kinds);
        let pane = &mut self.console(at, &Values::new())?.pane;
        let found = pane.with(|t| found(t, &pane.folds(t).runs(pane.first_line(t), t.grid().size().rows as u64), addresses.as_ref(), &own));
        let Some(picking) = Picking::new(does, found, &letters) else { bail!("The screen shows no links, file names, IP addresses, or other items that get a jump label") };
        pane.start_picking(picking);
        self.heed_keys(does != Does::Insert);
        self.windows[at].refresh();
        Ok(())
    }
}

impl Pane {
    fn start_picking(&mut self, picking: Picking) {
        self.picking = Some(Box::new(picking));
        // The letters stay on what they were put on.
        let first = self.with(|t| self.first_line(t));
        self.show(Some(first));
    }

    pub fn stop_picking(&mut self) {
        if self.picking.take().is_some() {
            self.scroll(0);
        }
    }
}

/// What the person describes, by names.
pub type Patterns = BTreeMap<String, String>;

pub fn commands() -> [Declared; 1] {
    let does = Schema::default().with_default("does", Kind::choice(&DOES.map(|d| d.0)), "copy", "What to do with the picked text. Holding Shift while typing the jump label swaps copying and opening.");
    [act("pick.start", "Show jump labels", "Edit", Effect::Risks, does.called(&["Copy with jump labels", "Open with jump labels", "Insert at prompt with jump labels"]), |app, _, at, given| {
        let does = DOES.iter().find(|d| Some(d.0) == given["does"].as_str()).map_or(Does::Copy, |d| d.1);
        app.pick(at, does).map(|()| Outcome::DONE)
    })]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::grid::Size;

    fn all(columns: usize, text: &str, own: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut t = Terminal::new(Size { rows: 6, columns }, 100);
        t.advance(text.as_bytes());
        let own: Vec<_> = own.iter().map(|(k, p)| (k.to_string(), Regex::new(p).unwrap())).collect();
        let addresses = links::pattern(&["https".to_string()]);
        let shown = Some(t.grid().number(0)..t.grid().number(5) + 1);
        found(&t, shown.as_slice(), addresses.as_ref(), &own).into_iter().map(|f| (f.kind, f.text)).collect()
    }

    #[test]
    fn what_people_copy_from_a_terminal_is_found() {
        let is = |given: &[(&str, &str)]| given.iter().map(|(k, t)| (k.to_string(), t.to_string())).collect::<Vec<_>>();
        for (text, found) in [
            ("commit 87c7a69 by a.b@c.example", vec![("commit", "87c7a69"), ("mail", "a.b@c.example")]),
            ("(https://a.example/x), src/main.rs:3:9.", vec![("link", "https://a.example/x"), ("path", "src/main.rs:3:9")]),
            ("modified: Cargo.toml ~/a/b_c /usr", vec![("file", "Cargo.toml"), ("path", "~/a/b_c"), ("path", "/usr")]),
            ("10.0.0.1:80 fe80::1 12:30:45 0x7ffe #aabbcc", vec![("ip", "10.0.0.1:80"), ("ip", "fe80::1"), ("address", "0x7ffe"), ("color", "#aabbcc")]),
            ("pid 40123 took 12 s --no-wait", vec![("number", "40123"), ("option", "--no-wait")]),
            ("9b2c7f1e-1c2d-4e5f-8a9b-0c1d2e3f4a5b", vec![("uuid", "9b2c7f1e-1c2d-4e5f-8a9b-0c1d2e3f4a5b")]),
            (r"C:\Users\a\b.txt", vec![("path", r"C:\Users\a\b.txt")]),
            ("deadbeef is a word, facade too, and so on", vec![]),
        ] {
            assert_eq!(all(60, text, &[]), is(&found), "{text}");
        }
        // One cut by the width is whole; what a program marked is where it leads.
        assert_eq!(all(10, "see src/a/long/way.rs now", &[]), is(&[("path", "src/a/long/way.rs")]));
        assert_eq!(all(40, "\x1b]8;;https://b.example\x1b\\src/a.rs\x1b]8;;\x1b\\", &[]), is(&[("link", "https://b.example")]));
        // One over several lines is one, and no word of it is anything else.
        assert_eq!(all(6, "\x1b]8;;https://b.example\x1b\\a/b/cd\r\ne/f/gh\x1b]8;;\x1b\\ /usr", &[]), is(&[("link", "https://b.example"), ("path", "/usr")]));
        // The person's own come first, and may name a part.
        assert_eq!(all(60, "JIRA-123 id=a/b", &[("ticket", r"[A-Z]+-\d+"), ("id", r"id=(\S+)")]), is(&[("ticket", "JIRA-123"), ("id", "a/b")]));
    }

    #[test]
    fn letters_are_short_different_and_never_the_beginning_of_others() {
        for (alphabet, count) in [("asdf", 3), ("asdf", 4), ("asdf", 5), ("asdf", 60), ("ab", 9), ("", 30), ("aA a", 12)] {
            let all = letters(alphabet, count);
            assert_eq!(all.len(), count, "{alphabet}");
            for (i, one) in all.iter().enumerate() {
                assert!(all.iter().enumerate().all(|(j, other)| i == j || !other.starts_with(one.as_str())), "{alphabet} {one}: {all:?}");
            }
            assert!(all.windows(2).all(|w| w[0].len() <= w[1].len()));
        }
        assert_eq!(letters("asdf", 4), ["a", "s", "d", "f"]);
        assert_eq!(letters("asdf", 6), ["a", "s", "d", "fa", "fs", "fd"]);
    }

    #[test]
    fn typing_narrows_down_to_one() {
        let one = |text: &str, line| Found { kind: "x".into(), text: text.into(), place: Match { start: Place { line, column: 0 }, end: Place { line, column: 1 } }, target: None };
        let mut p = Picking::new(Does::Copy, vec![one("a", 0), one("b", 1), one("a", 2), one("c", 3)], "xy").unwrap();
        // The last has the shortest, and the same text the same.
        assert_eq!(p.all.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["yx", "yy", "yx", "x"]);
        assert_eq!(p.take('q'), None);
        assert_eq!(p.take('y'), Some(None));
        assert_eq!(p.live().count(), 3);
        assert_eq!(p.take('y').unwrap().unwrap().text, "b");
        assert!(Picking::new(Does::Copy, Vec::new(), "xy").is_none());
    }
}
