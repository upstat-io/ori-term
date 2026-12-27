//! What was printed, written down so that it can be printed again.

use super::direction;
use super::{Machine, Mark, Redraws, Screen, Terminal};
use crate::bidi::Path;
use crate::cell::{Cell, Extra, Flags, Hyperlink, LineSize, Own, Pen, Row};
use crate::loaded::Loaded;
use crate::sgr;
use crate::width::{columns_of_letter, is_ambiguous};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::ops::Range;
use std::sync::Arc;

const RESET: &str = "\x1b[m";
/// The usual letters are in force as it is, so this does nothing but part two characters.
const APART: char = '\x0f';

/// What only who takes over is told, as no text of a program says it. It is no control sequence,
/// as those keep the next letter from joining the last.
pub(super) const TOLD: &str = "9110";
/// The next letter goes to the next row, though the cursor is not after one that ends there.
pub(super) const WAITS: &str = "\x1b]9110;w\x07";

/// What a program loaded, by the numbers that it had there.
pub(super) type Told = BTreeMap<u64, Arc<Loaded>>;

impl Machine {
    /// Tells of all that a program loaded, before anything that shows it.
    pub(super) fn loaded_again(&self, out: &mut dyn Write) {
        let Some(store) = &self.loaded else { return };
        let mut told = BTreeSet::new();
        let mut tell = |loaded: &Arc<Loaded>| {
            if told.insert(loaded.id) {
                let _ = write!(out, "\x1b]{TOLD};d{};{}\x07", loaded.id, loaded.told());
            }
            loaded.id as usize
        };
        let places = store.told(&mut tell);
        for screen in self.screens() {
            for line in screen.grid.numbers().filter_map(|n| screen.grid.line(n)) {
                (0..line.len()).filter_map(|c| line.loaded(c)).for_each(|loaded| {
                    tell(loaded);
                });
            }
        }
        let _ = write!(out, "\x1b]{TOLD};p{places}\x07");
    }

    /// What only who takes over is told.
    pub(super) fn hear_told(&mut self, rest: &str) {
        let number = |text: &str| text.parse::<u64>().ok();
        match rest.split_at_checked(1) {
            Some(("w", "")) => self.cursor().pending_wrap = true,
            Some(("s", set)) => self.cursor().letters.designate_told(set),
            Some(("d", what)) => {
                let Some((id, what)) = what.split_once(';') else { return };
                if let Some((id, loaded)) = number(id).zip(Loaded::from_told(&mut self.loaded, what)) {
                    self.told.get_or_insert_default().insert(id, loaded);
                }
            }
            Some(("p", places)) => {
                let told = self.told.as_deref();
                if let Some(store) = &mut self.loaded {
                    store.hear_told(places, |id| told?.get(&(id as u64)).cloned());
                }
            }
            Some(("c", what)) => {
                let Some((id, c)) = what.split_once(';') else { return };
                let Some(c) = c.chars().next() else { return };
                match number(id).and_then(|id| self.told.as_ref()?.get(&id).cloned()) {
                    Some(loaded) => self.put_loaded(c, loaded),
                    None => self.put(c),
                }
            }
            _ => (self.ambiguous_wide, self.keeps_width) = (rest == "2", rest == "0"),
        }
    }
}

/// How the letters that follow count.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Counts {
    /// As ever, and one column for what is ambiguous in width.
    One,
    /// Two for what is ambiguous.
    Two,
    /// What joins a letter leaves it as wide as it is, as when there was no room for more.
    Kept,
}

impl Counts {
    pub(super) fn told(self) -> &'static str {
        match self {
            Self::One => "\x1b]9110;1\x07",
            Self::Two => "\x1b]9110;2\x07",
            Self::Kept => "\x1b]9110;0\x07",
        }
    }

    /// How a letter has to count to become as wide as it is. For most it does not matter.
    pub(super) fn of(cell: &Cell, extra: Option<&Extra>) -> Option<Self> {
        let wide = cell.flags.has(Flags::WIDE);
        let ambiguous = is_ambiguous(cell.ch);
        // What was joined to it may have changed that, or would now.
        let joined = extra.and_then(|e| e.cluster.as_deref()).map(|text| columns_of_letter(text, false) > 1);
        match joined {
            None | Some(false) if ambiguous => Some(if wide { Self::Two } else { Self::One }),
            Some(two) if two != wide => Some(Self::Kept),
            _ => None,
        }
    }
}

impl Terminal {
    /// The last lines of the usual screen, as bytes that print them again at any width, with
    /// their looks, links and marks. The prompt that waits is left out, as a shell prints its own.
    pub fn written(&self, most: usize) -> Vec<u8> {
        let screen = self.state.first();
        let grid = &screen.grid;
        let all = grid.numbers();
        let row = grid.number(screen.cursor.point.row);
        let prompt = if self.state.is_at_prompt() { (all.start..=row).rev().find(|&n| grid.mark(n) == Some(Mark::Prompt)) } else { None };
        let end = prompt.unwrap_or_else(|| {
            let used = |n: &u64| grid.line(*n).is_some_and(|r| r.used() > 0);
            (row..all.end).rev().find(used).map_or(if screen.cursor.point.column > 0 { row + 1 } else { row }, |n| n + 1)
        });
        let mut start = end.saturating_sub(most as u64).max(all.start);
        // Half a line would look like a whole one.
        while start > all.start && start < end && grid.goes_on(start - 1) {
            start += 1;
        }

        screen.write(start..end, false).into_bytes()
    }

    /// Prints what was written down before any program runs. Nobody is told of it, and what
    /// it says of commands is not taken for that of the shell that comes.
    pub fn print_again(&mut self, written: &[u8]) {
        let wide = std::mem::replace(&mut self.state.ambiguous_wide, false);
        self.state.printing_again = true;
        self.advance(written);
        self.state.printing_again = false;
        self.state.mind_status_line();
        self.state.ambiguous_wide = wide;
        self.advance(b"\x1b]8;;\x1b\\\x1b[m");
        self.take_events();
        self.take_replies();
        self.state.shell.tells_commands = false;
        self.state.before = None;
        self.state.manner = None;
        self.state.primary_mut().prompt_open = false;
    }
}

impl Screen {
    /// Lines as bytes that print them again. If it is `exact`, each row stands where it did
    /// at the same width, and the last is not ended.
    pub(super) fn write(&self, lines: Range<u64>, exact: bool) -> String {
        let end = lines.end;
        let grid = &self.grid;
        let mut out = String::new();
        let mut pen = Pen::default();
        // The cells of a line that came before this row, and where typing begins in it.
        let (mut before, mut typed) = (0, None);
        let mut protected = false;
        let mut path = Path::default();
        let mut counts = Counts::One;
        // How the last command ended, if there was a prompt for one.
        let mut open: Option<Option<i32>> = None;
        for number in lines {
            let Some(line) = grid.line(number) else { continue };
            if before == 0 {
                typed = line.typed.map(usize::from);
                direction::change(path, line.path, &mut out);
                path = line.path;
            }
            match line.mark {
                Mark::Prompt => {
                    end_of(open, &mut out);
                    out.push_str(match self.redraws {
                        Redraws::Last if exact => "\x1b]133;A;redraw=last\x07",
                        Redraws::All if exact => "\x1b]133;A;redraw=1\x07",
                        _ => "\x1b]133;A;redraw=0\x07",
                    });
                    open = Some(line.exit);
                }
                Mark::Output => out.push_str("\x1b]133;C\x07"),
                // Its place is told with the text, if it is known.
                Mark::Input if exact && typed.is_none() => out.push_str("\x1b]133;B\x07"),
                Mark::Further => out.push_str("\x1b]133;P;k=s\x07"),
                Mark::Place => out.push_str("\x1b]1337;SetMark\x07"),
                Mark::Input | Mark::None => {}
            }
            let mut width = if line.wrapped { line.len() } else { line.used() };
            let size = match line.size() {
                LineSize::Ordinary => "",
                LineSize::Wide => "\x1b#6",
                LineSize::Upper => "\x1b#3",
                LineSize::Lower => "\x1b#4",
            };
            // At another width it breaks where it is large, so that comes first and only what
            // shows is printed. Else all of it is there, and shows if it becomes ordinary.
            if !exact && !size.is_empty() {
                out.push_str(size);
                width = width.min(line.size().columns(line.len()));
                width -= usize::from(width > 0 && line.cells()[width - 1].flags.has(Flags::WIDE));
            }
            // An accent on nothing is no letter, but it is there.
            while exact && width < line.len() && (width..line.len()).any(|c| line.extra(c).is_some()) {
                width += 1;
            }
            // A wide letter that went to the next row left these free. Others that something moved
            // from the end are blanks like any.
            let free = line.cells()[..width].iter().rev().take_while(|c| c.flags.has(Flags::WRAP_SPACER)).count();
            for (column, cell) in line.cells()[..width].iter().enumerate() {
                if typed == Some(before + column) {
                    out.push_str("\x1b]133;B\x07");
                    typed = None;
                }
                let bit = line.bit(column).filter(|_| line.piece(column).start == column);
                if bit.is_none() && (cell.flags.has(Flags::SPACER) || column >= width - free) {
                    continue;
                }
                let extra = line.extra(column);
                let link = extra.and_then(|e| e.link.clone());
                if link != pen.link {
                    out.push_str(&link.as_ref().map_or("\x1b]8;;\x1b\\".into(), |l| open_link(l)));
                    pen.link = link;
                }
                let look = looks(cell, extra);
                if look != (Pen { link: None, ..pen.clone() }) {
                    out.push_str(&if look == Pen::default() { RESET.into() } else { format!("\x1b[{}m", sgr::describe(&look)) });
                    pen = Pen { link: pen.link, ..look };
                }
                if exact && cell.flags.has(Flags::PROTECTED) != protected {
                    protected = !protected;
                    out.push_str(protect(protected));
                }
                if exact && before + column > 0 && !cell.ch.is_ascii() {
                    // Two that stand side by side may be one if they come together.
                    out.push(APART);
                }
                if exact && column > 0 && extra.is_some_and(|e| e.placed) {
                    out.push_str(&format!("\x1b[{}G", column + 1));
                }
                if let Some(bit) = bit {
                    // Row by row, so that each can stand in its own line.
                    out.push_str(&bit.describe(line.piece(column).len()));
                    continue;
                }
                // At another width there may be room for it.
                if let Some(needed) = Counts::of(cell, extra).filter(|n| *n != counts && (exact || *n != Counts::Kept)) {
                    out.push_str(needed.told());
                    counts = needed;
                }
                write_text(cell, extra, exact, &mut out);
            }
            out.push_str(if exact { size } else { "" });
            // A shell may begin its prompt in a row that the last line ran on into.
            let begins = matches!(grid.mark(number + 1), Some(Mark::Prompt | Mark::Output));
            if line.wrapped && number + 1 < end && (exact || !begins) {
                // It ran on, but what did is gone since, or a mark comes before it that has to
                // be put into the next row. Something has to run on for that.
                let marked = !matches!(grid.mark(number + 1), None | Some(Mark::None)) || typed == Some(before + line.len());
                if exact && (marked || !grid.line(number + 1).is_some_and(|next| follows(&line, &next))) {
                    let wide = line.cells().last().is_some_and(|c| c.flags.has(Flags::WRAP_SPACER));
                    out.push_str(RESET);
                    out.push_str(if wide { "\u{4e2d}" } else { " " });
                    out.push_str("\r\x1b[K");
                    pen = Pen { link: pen.link, ..Pen::default() };
                }
                before += line.len();
                continue;
            }
            if let Some(typed) = typed.take() {
                if exact && typed > before + width {
                    out.push_str(&format!("\x1b[{}C", typed - before - width));
                }
                out.push_str("\x1b]133;B\x07");
            }
            // The new row would take the colour that is in force.
            if pen.link.take().is_some() {
                out.push_str("\x1b]8;;\x1b\\");
            }
            if pen != Pen::default() {
                out.push_str(RESET);
                pen = Pen::default();
            }
            if std::mem::take(&mut protected) {
                out.push_str(protect(false));
            }
            before = 0;
            if exact && number + 1 == end {
                break;
            }
            out.push_str("\r\n");
        }
        direction::change(path, Path::default(), &mut out);
        out.push_str(if counts != Counts::One { Counts::One.told() } else { "" });
        // One that has not ended yet is none.
        if !exact || !self.prompt_open {
            end_of(open, &mut out);
        }
        out
    }
}

/// Whether what a row holds comes by itself after the one above it, which has run on.
fn follows(above: &Row, row: &Row) -> bool {
    let wide = row.cells().first().is_some_and(|c| c.flags.has(Flags::WIDE));
    row.used() > 0 && (wide || !above.cells().last().is_some_and(|c| c.flags.has(Flags::WRAP_SPACER)))
}

pub(super) fn open_link(link: &Hyperlink) -> String {
    let id = if link.id.is_empty() { "" } else { "id=" };
    format!("\x1b]8;{id}{};{}\x1b\\", link.id, link.uri)
}

pub(super) fn protect(on: bool) -> &'static str {
    if on { "\x1b[1\"q" } else { "\x1b[0\"q" }
}

/// `exact` is whether what a program loaded comes along too. Else only the character does.
pub(super) fn write_text(cell: &Cell, extra: Option<&Extra>, exact: bool, out: &mut String) {
    let cluster = extra.and_then(|e| e.cluster.as_deref());
    if exact && let Some(Own::Loaded(loaded)) = extra.and_then(|e| e.own.as_deref()) {
        out.push_str(&format!("\x1b]{TOLD};c{};{}\x07", loaded.id, cell.ch));
        return out.push_str(cluster.and_then(|c| c.strip_prefix(cell.ch)).unwrap_or_default());
    }
    match cluster {
        Some(cluster) => out.push_str(cluster),
        None => out.push(cell.ch),
    }
}

fn end_of(command: Option<Option<i32>>, out: &mut String) {
    match command {
        Some(Some(code)) => out.push_str(&format!("\x1b]133;D;{code}\x07")),
        Some(None) => out.push_str("\x1b]133;D\x07"),
        None => {}
    }
}

pub(super) fn looks(cell: &Cell, extra: Option<&Extra>) -> Pen {
    let (underline_color, rare) = extra.map_or_else(Default::default, |e| (e.underline_color, e.rare));
    let mut flags = cell.flags.style();
    flags.set(Flags::PROTECTED, false);
    Pen { fg: cell.fg, bg: cell.bg, underline_color, flags, rare, link: None }
}
