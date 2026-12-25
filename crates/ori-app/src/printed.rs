//! Tells plugins what programs print, in batches of whole lines. Nothing is looked at
//! unless a plugin listens, and one that is slow is told how much it missed instead of
//! holding up the terminal or filling memory.

use crate::app::App;
use ori_mux::ContentId;
use ori_vt::Terminal;
use serde_json::json;

pub const EVENT: &str = "pane.printed";

/// Rows looked at for a batch.
const MOST: u64 = 500;
/// A line without end is told in pieces of so many rows.
const LONGEST: usize = 64;

/// The first row that was not told yet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    /// Rows are numbered anew by a change of width: how many there were.
    turn: u64,
    line: u64,
    /// The top of the screen at the last look, and what the grid's changes had come to.
    top: u64,
    seen: u64,
}

/// Where a pane is with that: the changes of width so far, and the row where the
/// cursor's line began after the last.
#[derive(Debug, Clone, Copy, Default)]
pub struct Turn {
    count: u64,
    line: u64,
}

impl Turn {
    /// The pane has another width now. What is on it was there before.
    pub fn next(&mut self, terminal: &Terminal) {
        *self = Self { count: self.count + 1, line: begin(terminal) };
    }

    pub fn now(self, terminal: &Terminal) -> Mark {
        Mark { line: begin(terminal), ..self.first() }
    }

    pub fn first(self) -> Mark {
        Mark { turn: self.count, line: self.line, top: u64::MAX, seen: 0 }
    }
}

/// Where the line with the cursor begins.
fn begin(terminal: &Terminal) -> u64 {
    let grid = terminal.grid();
    let mut line = grid.number(terminal.cursor().row);
    while line > 0 && grid.line(line - 1).is_some_and(|row| row.wrapped) {
        line -= 1;
    }
    line
}

/// The lines finished since the mark, and how many rows were passed over because
/// there were too many. Full-screen programs print no lines.
fn finished(terminal: &Terminal, turn: Turn, mark: &mut Mark) -> (Vec<String>, u64) {
    let grid = terminal.grid();
    if terminal.is_alternate() {
        return (Vec::new(), 0);
    }
    if mark.turn != turn.count {
        *mark = turn.first();
    }
    let end = grid.number(terminal.cursor().row);
    // A cleared screen changes every row that was told, and what comes then is new.
    // Programs that draw a few lines again leave others alone.
    let cleared = mark.top < mark.line && (mark.top..mark.line).all(|n| grid.stamp(n).is_none_or(|stamp| stamp > mark.seen));
    let wanted = if cleared { mark.top.min(end) } else { mark.line };
    (mark.top, mark.seen) = (grid.number(0), grid.revision());
    if wanted > end {
        return (Vec::new(), 0);
    }
    let from = wanted.max(end.saturating_sub(MOST)).max(grid.numbers().start);
    let (mut lines, mut line, mut rows) = (Vec::new(), String::new(), 0);
    mark.line = from;
    for number in from..end {
        let Some(row) = grid.line(number) else { break };
        line += &row.text(0..row.len());
        rows += 1;
        if !row.wrapped || rows == LONGEST {
            lines.push(std::mem::take(&mut line));
            (rows, mark.line) = (0, number + 1);
        }
    }
    (lines, from - wanted)
}

impl App {
    /// Tells the plugins that listen what a pane printed.
    pub fn tell_printed(&mut self, content: ContentId) {
        if !self.plugins.hear(EVENT) {
            return;
        }
        let Some(console) = self.consoles.get(&content) else { return };
        let Some((pane, spot)) = self.session.showing(content) else { return };
        // Before looking, or what comes meanwhile would be missed. While all are busy
        // output wakes nobody on their account.
        if self.plugins.idle(EVENT) {
            console.pane.listen();
        }
        let turn = console.turn;
        self.plugins.tell_batch(EVENT, content, &self.proxy, turn, |mark| {
            let (lines, skipped) = console.pane.with(|t| finished(t, turn, mark));
            (!lines.is_empty() || skipped > 0).then(|| json!({ "window": spot.window.0, "tab": spot.tab.0, "pane": pane.id.0, "lines": lines, "skipped": skipped }))
        });
    }

    /// A plugin is done with a batch, so that there may be another for it. The panes
    /// take turns.
    pub fn tell_all_printed(&mut self, after: Option<ContentId>) {
        let mut all: Vec<_> = self.session.panes().map(|(p, _)| p.content).collect();
        if let Some(at) = after.and_then(|a| all.iter().position(|c| *c == a)) {
            all.rotate_left(at + 1);
        }
        all.into_iter().for_each(|content| self.tell_printed(content));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::grid::Size;

    struct Stage {
        terminal: Terminal,
        turn: Turn,
        mark: Mark,
    }

    impl Stage {
        fn new() -> Self {
            let terminal = Terminal::new(Size { rows: 4, columns: 10 }, 1000);
            let turn = Turn::default();
            Self { mark: turn.first(), terminal, turn }
        }

        fn print(&mut self, text: &str) -> (Vec<String>, u64) {
            self.terminal.advance(text.as_bytes());
            finished(&self.terminal, self.turn, &mut self.mark)
        }
    }

    #[test]
    fn each_line_is_told_once_and_only_when_it_is_whole() {
        let mut s = Stage::new();
        assert_eq!(s.print("one\r\ntw"), (vec!["one".into()], 0));
        assert_eq!(s.print("o"), (vec![], 0));
        assert_eq!(s.print("\r\n\r\nfour\r\n"), (vec!["two".into(), "".into(), "four".into()], 0));
        assert_eq!(s.print("a line of more than ten"), (vec![], 0));
        assert_eq!(s.print("\r\n"), (vec!["a line of more than ten".into()], 0));
    }

    #[test]
    fn what_follows_a_cleared_screen_is_new_and_lines_drawn_again_are_not() {
        let mut s = Stage::new();
        s.print("one\r\ntwo\r\n10%\r\n");
        assert_eq!(s.print("\x1b[A20%\r"), (vec![], 0));
        assert_eq!(s.print("\r\n"), (vec![], 0));
        assert_eq!(s.print("\x1b[H\x1b[2Jnew\r\n"), (vec!["new".into()], 0));
        assert_eq!(s.print("\x1b[H\x1b[2J1\r\n2\r\n3\r\n4\r\n5\r\n"), (vec!["1".into(), "2".into(), "3".into(), "4".into(), "5".into()], 0));
    }

    #[test]
    fn a_change_of_width_and_full_screen_programs_tell_nothing_again() {
        let mut s = Stage::new();
        s.print("a line of more than ten\r\nand another one\r\nhalf");
        s.terminal.resize(Size { rows: 4, columns: 6 }, (8, 16));
        s.turn.next(&s.terminal);
        assert_eq!(s.print(" more\r\n"), (vec!["half more".into()], 0));
        assert_eq!(s.print("\x1b[?1049hfull\r\nscreen\r\n"), (vec![], 0));
        assert_eq!(s.print("\x1b[?1049lback\r\n"), (vec!["back".into()], 0));
    }

    #[test]
    fn a_flood_is_passed_over_and_counted() {
        let mut s = Stage::new();
        let (lines, skipped) = s.print(&"x\r\n".repeat(900));
        assert_eq!((lines.len() as u64, skipped), (MOST, 900 - MOST));
        let (lines, _) = s.print(&"y".repeat(10 * 200));
        assert_eq!(lines.iter().map(String::len).collect::<Vec<_>>(), [640, 640, 640]);
    }
}
