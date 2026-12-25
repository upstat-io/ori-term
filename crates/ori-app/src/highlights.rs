//! Text that fits a pattern has a colour of its own, whatever printed it. Only the lines
//! on show are looked at, and only when they changed, so it costs nothing at rest and as
//! much for a long scrollback as for none.

use crate::commands::{act, Declared, Outcome};
use crate::find::{Case, Find};
use crate::workspace::naming_pane;
use anyhow::{anyhow, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_render::screen::Mark;
use ori_vt::Terminal;
use ori_vt::palette::{Palette, Rgb, Slot};
use serde::Deserialize;
use serde_json::Value;
use std::ops::Range;
use std::sync::Arc;

/// So many patterns for one pane by the command.
const MOST: usize = 64;
/// Matches shown at a time. A pattern that fits every letter must not slow the pane down.
const MOST_SHOWN: usize = 4096;

/// The colours of every scheme, in the order in which programs number them.
const NAMES: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tint {
    /// It follows the scheme.
    Of(Slot),
    Own(Rgb),
}

impl Tint {
    fn read(text: &str) -> Result<Self, String> {
        let (bright, name) = text.strip_prefix("bright ").map_or((0, text), |name| (8, name));
        if let Some(at) = NAMES.iter().position(|n| *n == name) {
            return Ok(Self::Of(Slot::Indexed(at as u8 + bright)));
        }
        let own = text.starts_with('#').then(|| ori_vt::palette::parse(text)).flatten();
        own.map(Self::Own).ok_or_else(|| format!("Color `{text}` is not recognized. Use a hex code like `#1e2030`, or one of {} with or without `bright` in front.", NAMES.join(", ")))
    }

    fn color(self, palette: &Palette) -> Option<Rgb> {
        match self {
            Self::Of(slot) => palette.get(slot),
            Self::Own(color) => Some(color),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    pattern: String,
    text: Option<String>,
    back: Option<String>,
}

pub struct Rule {
    name: String,
    find: Find,
    text: Option<Tint>,
    back: Option<Tint>,
}

impl Rule {
    fn new(name: &str, given: Written) -> Result<Self, String> {
        // A small letter in a pattern stands for both, as in a search.
        let find = Find::new(&given.pattern, true, Case::Smart)?.ok_or("Text color rule has an empty regular expression. Enter one to match text.")?;
        let tint = |text: Option<String>| text.map(|t| Tint::read(&t)).transpose();
        let (text, back) = (tint(given.text)?, tint(given.back)?);
        if text.is_none() && back.is_none() {
            return Err("Text color rule has no color. Set `back` for the background, `text` for the letters, or both.".into());
        }
        Ok(Self { name: name.into(), find, text, back })
    }
}

/// Those in the settings, and by their names what is wrong with the others.
pub fn read(given: &Values) -> (Arc<[Rule]>, Vec<(String, String)>) {
    let (mut rules, mut wrong) = (Vec::new(), Vec::new());
    for (name, value) in given {
        match Written::deserialize(value).map_err(|e| e.to_string()).and_then(|w| Rule::new(name, w)) {
            Ok(rule) => rules.push(rule),
            Err(what) => wrong.push((name.clone(), what)),
        }
    }
    (rules.into(), wrong)
}

/// What the matches were looked for in.
type Seen = (u64, u64, usize, usize);

/// The rules of one pane, and where they fit now.
#[derive(Default)]
pub struct Highlights {
    /// Those in the settings, for every pane.
    all: Arc<[Rule]>,
    own: Vec<Rule>,
    seen: Option<Seen>,
    /// A line, its columns, and which of the rules.
    fits: Vec<(u64, Range<usize>, usize)>,
}

impl Highlights {
    pub fn set(&mut self, all: Arc<[Rule]>) {
        (self.all, self.seen) = (all, None);
    }

    /// Adds one for this pane, or takes it away. A later one goes over those before it.
    fn change(&mut self, name: &str, rule: Option<Rule>) -> Result<(), String> {
        self.own.retain(|r| r.name != name);
        self.seen = None;
        if self.own.len() == MOST && rule.is_some() {
            return Err(format!("This pane already has {MOST} text color rules, which is the limit. Remove one before adding another."));
        }
        self.own.extend(rule);
        Ok(())
    }

    /// The marks on the rows on show. Programs that fill the screen colour it themselves.
    pub fn marks(&mut self, terminal: &Terminal, runs: &[Range<u64>]) -> Vec<Mark> {
        if self.all.is_empty() && self.own.is_empty() || terminal.is_alternate() {
            return Vec::new();
        }
        let grid = terminal.grid();
        let width = grid.size().columns;
        let rows = runs.iter().map(|r| (r.end - r.start) as usize).sum();
        let seen = (runs.first().map_or(0, |r| r.start), grid.revision(), width, rows);
        if self.seen != Some(seen) {
            self.seen = Some(seen);
            self.fits.clear();
            for (which, rule) in self.all.iter().chain(&self.own).enumerate() {
                for run in runs {
                    let found = rule.find.on(grid, run.clone());
                    let parts = found.iter().flat_map(|m| (m.start.line.max(run.start)..(m.end.line + 1).min(run.end)).map(move |line| (line, m.columns(line, width), which)));
                    self.fits.extend(parts.take(MOST_SHOWN.saturating_sub(self.fits.len())));
                }
            }
        }
        let rule = |which: usize| self.all.get(which).or_else(|| self.own.get(which - self.all.len()));
        let palette = terminal.palette();
        let mark = |(line, columns, which): &(u64, Range<usize>, usize)| {
            let rule = rule(*which)?;
            let color = |tint: Option<Tint>| tint.and_then(|t| t.color(palette));
            let (text, back) = (color(rule.text), color(rule.back));
            // One without either would exchange the colours of the text.
            (text.is_some() || back.is_some()).then(|| Mark { line: *line, columns: columns.clone(), text, back, under: None })
        };
        self.fits.iter().filter_map(mark).collect()
    }
}

pub fn commands() -> [Declared; 1] {
    let text = |schema: Schema, name: &str, help: &str| schema.with_default(name, Kind::Text.optional(), Value::Null, help);
    let given = Schema::default().required("name", Kind::Text, "Name of the rule. Replaces any existing rule with the same name.");
    let given = text(given, "pattern", "Regular expression matching the text to color. Omit to remove the rule.");
    let given = text(text(given, "text", "Text color, such as `green`, `bright green`, or `#33aa55`."), "back", "Background color, using the same formats as the text color.");
    [act("pane.highlight", "Colors matching text in one pane, or stops coloring it", "Scripting", Effect::Arranges, naming_pane(given), |app, _, at, given| {
        let words = |name: &str| given.get(name).and_then(Value::as_str).map(String::from);
        let name = words("name").unwrap_or_default();
        let rule = match words("pattern") {
            Some(pattern) => Some(Rule::new(&name, Written { pattern, text: words("text"), back: words("back") }).map_err(|e| anyhow!(e))?),
            None => None,
        };
        let content = app.pane_meant(at, given)?.content;
        let Some(console) = app.consoles.get_mut(&content) else { bail!("The pane was not found. It may have been closed.") };
        console.pane.highlights.change(&name, rule).map_err(|e| anyhow!(e))?;
        app.windows.iter().for_each(|w| w.handle.request_redraw());
        Ok(Outcome::DONE)
    })]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::grid::Size;
    use serde_json::json;

    fn rules(given: Value) -> (Arc<[Rule]>, Vec<(String, String)>) {
        read(given.as_object().unwrap())
    }

    fn marked(highlights: &mut Highlights, t: &Terminal) -> Vec<(u64, Range<usize>)> {
        let first = t.grid().number(0);
        highlights.marks(t, std::slice::from_ref(&(first..first + t.grid().size().rows as u64))).into_iter().map(|m| (m.line, m.columns)).collect()
    }

    #[test]
    fn what_fits_is_marked_wherever_it_goes() {
        let (all, wrong) = rules(json!({ "bad": { "pattern": "error|fail(ed)?", "text": "red" }, "wide": { "pattern": "世界", "back": "#102030" } }));
        assert_eq!(wrong, []);
        let mut h = Highlights { all, ..Highlights::default() };
        let mut t = Terminal::new(Size { rows: 4, columns: 10 }, 100);
        t.advance("an ERROR\r\nテ世界\r\nit is failed".as_bytes());
        let red = t.palette().get(Slot::Indexed(1));
        let first = t.grid().number(0);
        assert_eq!(h.marks(&t, std::slice::from_ref(&(first..first + 4)))[0].text, red);
        // One that the width cuts is one, and a wide letter takes two columns.
        assert_eq!(marked(&mut h, &t), [(0, 3..8), (2, 6..10), (3, 0..2), (1, 2..6)]);
        // It holds in another width, and goes with its text.
        t.resize(Size { rows: 4, columns: 20 }, (8, 16));
        assert_eq!(marked(&mut h, &t)[1].1, 6..12);
        t.advance(b"\x1b[2J\x1b[H");
        assert_eq!(marked(&mut h, &t), []);
        t.advance(b"error\x1b[?1049h\x1b[Herror");
        assert_eq!(marked(&mut h, &t), []);
    }

    #[test]
    fn a_pattern_that_fits_everything_stays_small() {
        let mut h = Highlights { all: rules(json!({ "all": { "pattern": ".", "text": "red" }, "none": { "pattern": "x*", "text": "red" } })).0, ..Highlights::default() };
        let mut t = Terminal::new(Size { rows: 100, columns: 200 }, 100);
        t.advance("a".repeat(20_000).as_bytes());
        assert!(marked(&mut h, &t).len() <= MOST_SHOWN);
        for n in 0..MOST {
            h.change(&n.to_string(), Some(Rule::new("n", Written { pattern: "b".into(), text: Some("blue".into()), back: None }).unwrap())).unwrap();
        }
        assert!(h.own.len() <= MOST);
    }

    #[test]
    fn what_is_wrong_is_said() {
        let (rules, wrong) = rules(json!({
            "a": { "pattern": "(", "text": "red" }, "b": { "pattern": "x" }, "c": { "pattern": "x", "text": "reddish" },
            "d": { "pattern": "", "text": "red" }, "e": "x", "f": { "pattern": "x", "text": "bright blue" }, "g": { "pattern": "x", "color": "red" },
        }));
        assert_eq!((rules.len(), wrong.len()), (1, 6), "{wrong:?}");
        assert!(wrong[1].1.contains("has no color") && wrong[2].1.contains("bright"), "{wrong:?}");
    }
}
