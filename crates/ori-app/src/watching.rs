//! Which program runs on a pane and whether it asks something, told to those that listen.
//! No system says when that changes, but a program that starts, ends or asks prints
//! something. So a look follows shortly after output, and there is none while nothing is
//! printed or nobody listens.

use crate::app::App;
use ori_mux::ContentId;
use ori_pty::Question;
use ori_vt::Terminal;
use serde_json::json;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub const EVENT: &str = "pane.program_changed";
pub const ASKED: &str = "pane.asked";

/// How long a pane has to be still, since a program starts a moment after its command
/// line is printed.
const STILL: Duration = Duration::from_millis(100);
/// One that never stops is looked at this often.
const PATIENCE: Duration = Duration::from_millis(500);

/// So many rows of a question are told, its end if it has more.
const ROWS: u64 = 8;

/// A line that was printed without an end.
#[derive(Debug, Clone, PartialEq)]
struct Open {
    /// Rows are numbered anew by a change of width.
    columns: usize,
    line: u64,
    text: String,
}

impl Open {
    fn of(terminal: &Terminal) -> Option<Self> {
        let (grid, cursor) = (terminal.grid(), terminal.cursor());
        if terminal.is_alternate() {
            return None;
        }
        let last = grid.number(cursor.row);
        let mut line = last;
        while line > 0 && last - line + 1 < ROWS && grid.line(line - 1).is_some_and(|row| row.wrapped) {
            line -= 1;
        }
        let text: String = (line..=last).filter_map(|n| grid.line(n)).map(|row| row.text(0..row.len())).collect();
        let text = text.trim_end().to_string();
        (cursor.column > 0 && !text.is_empty()).then_some(Self { columns: grid.size().columns, line, text })
    }

    /// What is typed into it makes it no other.
    fn is(&self, told: &Self) -> bool {
        if self.columns == told.columns { self.line == told.line } else { self.text.starts_with(&told.text) }
    }
}

/// When to look at a pane.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    due: Instant,
    last: Instant,
}

impl Look {
    fn after(before: Option<Self>, now: Instant) -> Self {
        let last = before.map_or(now + PATIENCE, |b| b.last);
        Self { due: (now + STILL).min(last), last }
    }

    /// Whether it is due since nothing more was printed.
    fn is_still(self) -> bool {
        self.due < self.last
    }
}

#[derive(Default)]
pub struct Watched {
    looks: BTreeMap<ContentId, Look>,
    /// What ran at the last look.
    known: BTreeMap<ContentId, Option<String>>,
    /// The question that was told last, while it stands.
    asked: BTreeMap<ContentId, Open>,
}

impl Watched {
    pub fn next(&self) -> Option<Instant> {
        self.looks.values().map(|l| l.due).min()
    }
}

impl App {
    /// Has a pane looked at that just printed something.
    pub fn watch(&mut self, content: ContentId) {
        if self.is_told(EVENT) || self.is_told(ASKED) {
            let look = Look::after(self.watched.looks.get(&content).copied(), Instant::now());
            self.watched.looks.insert(content, look);
        }
    }

    /// Looks at the panes that are due, and tells what changed.
    pub fn look_at_programs(&mut self) {
        let now = Instant::now();
        let due: Vec<_> = self.watched.looks.extract_if(.., |_, l| l.due <= now).collect();
        if due.is_empty() {
            return;
        }
        let consoles = &self.consoles;
        self.watched.known.retain(|content, _| consoles.contains_key(content));
        self.watched.asked.retain(|content, _| consoles.contains_key(content));
        let asks = self.is_told(ASKED);
        // Before looking, or what comes meanwhile would be missed. One look is for all of them.
        due.iter().filter_map(|(content, _)| self.consoles.get(content)).for_each(|c| c.pane.listen());
        let question = Question::within(crate::typing::PATIENCE);
        for (content, look) in due {
            let Some(console) = self.consoles.get(&content) else { continue };
            // Without an answer all stays as it was told, until the pane prints again.
            let Some(runs) = console.pane.running_within(&question) else { continue };
            // A shell that waits for a command asks nothing.
            let open = if asks && runs.is_some() { console.pane.with(Open::of) } else { None };
            let hidden = open.as_ref().and_then(|_| console.pane.hides());
            if asks && !look.is_still() {
                self.watched.looks.insert(content, Look::after(None, now));
            } else if let Some(open) = open {
                let told = self.watched.asked.get(&content).is_some_and(|told| open.is(told));
                if !told {
                    let text = open.text.clone();
                    self.watched.asked.insert(content, open);
                    self.tell_of(content, ASKED, json!({ "text": text, "hidden": hidden }));
                }
            } else {
                self.watched.asked.remove(&content);
            }
            let before = self.watched.known.insert(content, runs.clone());
            if before.unwrap_or_default() != runs {
                self.tell_of(content, EVENT, json!({ "program": runs }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::grid::Size;

    #[test]
    fn a_look_waits_for_stillness_but_not_for_ever() {
        let start = Instant::now();
        let first = Look::after(None, start);
        assert_eq!(first.due, start + STILL);
        let mut look = first;
        for n in 1..=20 {
            look = Look::after(Some(look), start + n * STILL / 2);
        }
        assert_eq!(look.due, start + PATIENCE);
        assert!(first.is_still() && !look.is_still());
        // After that look it begins anew.
        assert_eq!(Look::after(None, start + PATIENCE).due, start + PATIENCE + STILL);
    }

    #[test]
    fn a_question_is_a_line_without_an_end_and_stays_one_while_it_is_answered() {
        let mut t = Terminal::new(Size { rows: 4, columns: 10 }, 100);
        let mut print = |text: &str| {
            t.advance(text.as_bytes());
            Open::of(&t)
        };
        assert_eq!(print("done\r\n"), None);
        let first = print("Name: ").unwrap();
        assert_eq!(first.text, "Name:");
        assert!(print("me").unwrap().is(&first), "an answer is no question");
        let second = print("\r\nName: ").unwrap();
        assert!(!second.is(&first), "the same again is another");
        assert_eq!(print("\r\nGo on with all of it? ").unwrap().text, "Go on with all of it?");
        assert_eq!(print(&"x".repeat(500)).unwrap().text.len(), 10 * (ROWS as usize - 1) + 2, "no more than the end of a long one");
        assert_eq!(print("\x1b[?1049h\x1b[Hfile"), None, "a full-screen program asks nothing");
    }
}
