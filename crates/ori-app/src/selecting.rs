//! Selecting without a mouse: a caret of our own in the text, which keys move and which
//! takes a selection along. Its keys are a key mode like any other, so they are the
//! person's to change; here is only what the commands behind them do.

use crate::app::App;
use crate::clipboard::Which;
use crate::commands::{act, Declared, Outcome};
use crate::pane::Pane;
use crate::select::{Place, Selection, Unit};
use crate::steps::{STEPS, Sight, Step, step, within};
use anyhow::{Context, Result};
use ori_core::{Effect, Kind, Right, Schema, Values};
use ori_vt::Terminal;
use serde::Deserialize;
use serde_json::{Value, json};

/// The mode that its keys are in.
pub const MODE: &str = "select";

/// A selection that the caret takes along.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hold {
    unit: Unit,
    from: Place,
    /// It was begun with Shift, and ends with the first step without it.
    shift: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Caret {
    pub at: Place,
    wish: usize,
    hold: Option<Hold>,
}

impl Caret {
    pub fn new(at: Place) -> Self {
        Self { at, wish: at.column, hold: None }
    }

    /// Lets go of what it took along, as when the text of that is another now.
    pub fn let_go(&mut self) {
        self.hold = None;
    }

    pub fn state(&self) -> Value {
        json!({ "line": self.at.line, "column": self.at.column, "selects": self.hold.map(|h| UNITS.iter().find(|u| u.1 == h.unit).map(|u| u.0)) })
    }
}

const UNITS: [(&str, Unit); 4] = [("cell", Unit::Cell), ("word", Unit::Word), ("line", Unit::Line), ("block", Unit::Block)];

/// The keys of the mode, by which people know them: those of vi, and those of editors.
pub fn mode() -> Value {
    let go = |by: &str| json!({ "run": "select.move", "by": by });
    let on = |by: &str| json!({ "run": "select.move", "by": by, "extend": true });
    let mut keys = Values::new();
    for (key, by) in [
        ("h", "left"), ("j", "down"), ("k", "up"), ("l", "right"), ("w", "word_right"), ("b", "word_left"), ("e", "word_end"), ("shift+w", "long_right"), ("shift+b", "long_left"), ("shift+e", "long_end"),
        ("0", "line_start"), ("^", "line_text"), ("$", "line_end"), ("g g", "top"), ("shift+g", "bottom"), ("shift+h", "view_top"), ("shift+m", "view_middle"), ("shift+l", "view_bottom"),
        ("{", "paragraph_up"), ("}", "paragraph_down"), ("[", "prompt_up"), ("]", "prompt_down"), ("%", "bracket"), ("ctrl+u", "half_up"), ("ctrl+d", "half_down"), ("ctrl+b", "page_up"), ("ctrl+f", "page_down"),
    ] {
        keys.insert(key.into(), go(by));
    }
    for (key, by) in [
        ("left", "left"), ("right", "right"), ("up", "up"), ("down", "down"), ("home", "line_start"), ("end", "line_end"), ("page_up", "page_up"), ("page_down", "page_down"),
        ("ctrl+left", "word_left"), ("ctrl+right", "word_right"), ("ctrl+home", "top"), ("ctrl+end", "bottom"),
    ] {
        keys.insert(key.into(), go(by));
        let (mods, key) = key.rsplit_once('+').map_or((String::new(), key), |(m, k)| (format!("{m}+"), k));
        keys.insert(format!("{mods}shift+{key}"), on(by));
    }
    let copy = json!({ "run": "select.copy", "when": "selected" });
    for (key, does) in [
        ("v", json!({ "run": "select.hold", "by": "cell" })), ("shift+v", json!({ "run": "select.hold", "by": "line" })), ("ctrl+v", json!({ "run": "select.hold", "by": "block" })), ("o", json!("select.swap")),
        ("y", copy.clone()), ("enter", copy.clone()), ("ctrl+c", copy), ("y y", json!({ "run": "select.copy", "line": true })), ("g x", json!("select.follow")), ("ctrl+enter", json!("select.follow")),
        ("/", json!("find.open")), ("n", json!("find.older")), ("shift+n", json!("find.newer")), ("escape", json!({ "run": "select.clear", "when": "selected" })), ("q", json!("select.stop")), ("i", json!("select.stop")),
        ("ctrl+y", json!({ "run": "view.scroll_lines", "lines": -1 })), ("ctrl+e", json!({ "run": "view.scroll_lines", "lines": 1 })),
    ] {
        keys.insert(key.into(), does);
    }
    json!({ "keys": keys, "title": "select", "others": "commands" })
}

/// The last line with anything in it, or where the program stands.
fn last(terminal: &Terminal) -> u64 {
    let grid = terminal.grid();
    let filled = (terminal.cursor().row..grid.size().rows).rev().find(|&r| !grid.row(r).text(0..usize::MAX).trim().is_empty());
    grid.number(filled.unwrap_or(terminal.cursor().row))
}

impl Pane {
    /// Puts the caret where the person is looking: at what was found, at the program's
    /// cursor, or at the end of what is on show.
    fn start_caret(&mut self) {
        if let Some(finding) = &mut self.finding {
            finding.typing = false;
        }
        let (at, first) = self.with(|t| {
            let (first, bottom) = (self.first_line(t), self.last_line(t));
            let cursor = Place { line: t.grid().number(t.cursor().row), column: t.cursor().column };
            let found = self.finding.as_ref().and_then(|f| f.here()).map(|h| h.start);
            let at = found.unwrap_or(cursor);
            let line = self.folds(t).shown(at.line.clamp(first, bottom.min(last(t)).max(first)));
            (within(t.grid(), Place { line, ..at }), first)
        });
        self.caret = Some(Caret::new(at));
        // What comes now must not carry off what is read.
        self.show(Some(first));
    }

    pub fn stop_caret(&mut self) {
        if self.caret.take().is_some() {
            self.selection = None;
            if self.finding.is_some() {
                self.stop_finding();
            }
            self.scroll(0);
        }
    }

    /// Puts the caret elsewhere, with what it holds.
    pub fn place_caret(&mut self, at: Place) {
        if let Some(caret) = &mut self.caret {
            (caret.at, caret.wish) = (at, at.column);
            self.span();
        }
    }

    fn move_caret(&mut self, by: Step, count: u64, extend: bool) {
        if self.caret.is_none() {
            self.start_caret();
        }
        let Some(mut caret) = self.caret else { return };
        let (view, line) = self.with(|t| {
            let sight = Sight { grid: t.grid(), folds: self.folds(t), first: self.first_line(t), last: last(t) };
            let was = caret.at;
            for _ in 0..count {
                let before = caret.at;
                let (to, wish) = step(sight, caret.at, caret.wish, by);
                (caret.at, caret.wish) = (within(t.grid(), to), wish);
                if caret.at == before {
                    break;
                }
            }
            match caret.hold {
                None if extend => caret.hold = Some(Hold { unit: Unit::Cell, from: was, shift: true }),
                Some(hold) if hold.shift && !extend => caret.hold = None,
                _ => {}
            }
            let (line, rows) = (caret.at.line, t.grid().size().rows as u64);
            let view = if line < sight.first { Some(line) } else if line > self.last_line(t) { Some(sight.folds.up(line, rows - 1)) } else { None };
            (view, line)
        });
        debug_assert!(self.with(|t| t.grid().numbers().contains(&line)));
        self.caret = Some(caret);
        if view.is_some() {
            self.show(view);
        }
        self.span();
    }

    /// Makes the selection what lies between where it began and the caret, both included.
    fn span(&mut self) {
        let Some(Caret { at, hold, .. }) = self.caret else { return };
        let Some(Hold { unit, from, .. }) = hold else { return self.selection = None };
        let after = |p: Place| Place { column: p.column + 1, ..p };
        let forward = if unit == Unit::Block { at.column >= from.column } else { at >= from };
        let (from, to) = if forward { (from, after(at)) } else { (after(from), at) };
        let known = self.selection.take().filter(|s| s.unit() == unit);
        let signs = self.signs.clone();
        self.selection = Some(self.with(|t| {
            let mut selection = known.unwrap_or_else(|| Selection::with_signs(unit, from, t.grid(), signs));
            selection.span(from, to, t.grid());
            selection
        }));
    }

    fn hold(&mut self, unit: Unit) {
        if self.caret.is_none() {
            self.start_caret();
        }
        if let Some(caret) = &mut self.caret {
            caret.hold = match caret.hold {
                // The same again lets go, another changes what is taken.
                Some(hold) if hold.unit == unit => None,
                Some(hold) => Some(Hold { unit, shift: false, ..hold }),
                None => Some(Hold { unit, from: caret.at, shift: false }),
            };
            self.span();
        }
    }

    fn let_go(&mut self) {
        self.caret.iter_mut().for_each(Caret::let_go);
    }

    pub fn select_all(&mut self) {
        self.selection = Some(self.with(|t| {
            let grid = t.grid();
            let mut selection = Selection::new(Unit::Cell, Place { line: grid.numbers().start, column: 0 }, grid);
            selection.extend(Place { line: last(t), column: grid.size().columns }, grid);
            selection
        }));
    }
}

impl App {
    /// Ends the selecting by keys everywhere.
    pub fn stop_carets(&mut self) {
        self.consoles.values_mut().for_each(|c| c.pane.stop_caret());
    }

    fn start_selecting(&mut self, at: usize) -> Result<()> {
        self.enter(MODE)?;
        self.console(at, &Values::new())?.pane.start_caret();
        self.windows[at].refresh();
        Ok(())
    }

    fn copy_selected(&mut self, at: usize, line: bool, leave: bool) -> Result<()> {
        let pane = &mut self.console(at, &Values::new())?.pane;
        if line {
            pane.let_go();
            pane.hold(Unit::Line);
        }
        let text = pane.selected();
        pane.let_go();
        pane.span();
        if let Some(text) = text {
            self.clipboards.write(Which::Clipboard, &text);
        }
        if leave {
            self.leave_mode();
        }
        self.windows[at].refresh();
        Ok(())
    }

    /// Does something with the pane that has the keyboard, and shows it.
    fn on_pane(&mut self, at: usize, change: impl FnOnce(&mut Pane)) -> Result<Outcome> {
        change(&mut self.console(at, &Values::new())?.pane);
        self.windows[at].refresh();
        Ok(Outcome::DONE)
    }
}

pub fn commands() -> Vec<Declared> {
    let none = Schema::default;
    let moved = none()
        .required("by", Kind::choice(&STEPS), "Direction or target. Values with `long` treat everything up to a space as one word.")
        .with_default("count", Kind::Integer { min: 1, max: 1_000_000 }, 1, "Number of times to repeat the action.")
        .with_default("extend", Kind::Bool, false, "Select text as the cursor moves, like holding Shift in an editor.");
    let unit = none().with_default("by", Kind::choice(&UNITS.map(|u| u.0)), "cell", "Unit to select. Use `block` to select a rectangle.");
    let copy = none().with_default("line", Kind::Bool, false, "Copy the full line the cursor is on.").with_default("leave", Kind::Bool, true, "Clear the selection afterward.");
    vec![
        act("select.start", "Start keyboard selection", "Edit", Effect::Arranges, none(), |app, _, at, _| app.start_selecting(at).map(|()| Outcome::DONE)),
        act("select.stop", "Stop keyboard selection", "Edit", Effect::Arranges, none(), |app, _, at, _| {
            app.stop_carets();
            if app.keying.mode().is_some_and(|m| m.name == MODE) {
                app.leave_mode();
            }
            app.windows[at].refresh();
            Ok(Outcome::DONE)
        }),
        act("select.move", "Moves the cursor during keyboard selection", "Scripting", Effect::Arranges, moved, |app, _, at, given| {
            let by = Step::deserialize(&given["by"]).context("Unknown cursor direction or target. Use a supported direction or target.")?;
            app.on_pane(at, |p| p.move_caret(by, given["count"].as_u64().unwrap_or(1), given["extend"] == true))
        }),
        act("select.hold", "Starts a selection at the cursor, or clears it, during keyboard selection", "Scripting", Effect::Arranges, unit, |app, _, at, given| {
            let unit = UNITS.iter().find(|u| Some(u.0) == given["by"].as_str()).map_or(Unit::Cell, |u| u.1);
            app.on_pane(at, |p| p.hold(unit))
        }),
        act("select.swap", "Jumps to the opposite end of the selection during keyboard selection", "Scripting", Effect::Arranges, none(), |app, _, at, _| {
            app.on_pane(at, |p| {
                if let Some(Caret { at, hold: Some(hold), .. }) = &mut p.caret {
                    std::mem::swap(at, &mut hold.from);
                    let to = *at;
                    p.place_caret(to);
                }
            })
        }),
        act("select.copy", "Copies the selection during keyboard selection", "Scripting", Effect::Arranges, copy, |app, _, at, given| {
            app.copy_selected(at, given["line"] == true, given["leave"] == true).map(|()| Outcome::DONE)
        }).needs(&[Right::Clipboard]),
        act("select.clear", "Clears the selection", "Scripting", Effect::Arranges, none(), |app, _, at, _| {
            app.on_pane(at, |p| {
                p.let_go();
                p.selection = None;
            })
        }),
        act("select.follow", "Opens the link under the cursor while selecting text with the keyboard", "Scripting", Effect::Risks, none(), |app, _, at, _| {
            if let Some(place) = app.console(at, &Values::new())?.pane.caret.map(|c| c.at) {
                app.open_at(at, place)?;
            }
            Ok(Outcome::DONE)
        }).needs(&[Right::Processes]),
        act("select.all", "Select all", "Edit", Effect::Arranges, none(), |app, _, at, _| app.on_pane(at, Pane::select_all)),
    ]
}
