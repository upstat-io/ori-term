//! Both sides of the talk with tmux: what was asked, what came of it, and what goes next.

use crate::command::{self, Arrangement, Side, Turn};
use crate::layout::{Shape, Titles};
use crate::lines::{Found, Lines};
use crate::notes::{self, Mark, Note, id, word};
use crate::pane;
use std::collections::{HashMap, VecDeque};

/// The oldest that can hold back the output of one pane.
const OLDEST: (u32, u32) = (3, 2);
/// More than all history that is asked for at once. The rest of a longer answer is dropped.
const LONGEST_ANSWER: usize = 64 << 20;
const MOST_WINDOWS: usize = 500;

/// Hears what comes of the bytes, in their order.
pub trait Hear {
    /// What a pane printed, or bytes that bring its terminal to where it is.
    fn output(&mut self, pane: u64, bytes: &[u8]);
    fn news(&mut self, news: News);
}

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub window: u64,
    pub active: bool,
    /// The one of its panes that is active.
    pub pane: u64,
    /// What the person called it, or tmux by what runs there.

    pub name: Option<String>,
    pub shape: Shape,
}

#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// All that there are, in the order that tmux has them.
    Windows(Vec<Window>),
    Shape(u64, Shape),
    Closed(u64),
    /// Somebody else, or a program, chose another one.
    ActiveWindow(u64),
    ActivePane(u64),
    /// What runs in a pane, unless it is the shell.
    Runs(u64, Option<String>),
    Session(String),
    /// Words of tmux for the person.
    Said(String),
    /// tmux owes nothing any more. See [`crate::Link::waits_since`].
    Answered,
    /// Something came that tmux would not say, so its line may have broken.
    Doubt(String),
    /// Nothing comes after this. The reason, if it was not wanted.
    Over(Option<String>),
}

/// What an answer is for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ask {
    Version,
    Windows,
    /// One part of what a pane is.
    Fill,
    WindowSize,
    PaneSize,
    /// It makes another window or pane the active one, which tmux then tells of.
    Select,
    /// The person did it and wants to know if it failed.
    Act,
    /// Nobody minds.
    Quiet,
}

struct Block {
    mark: Mark,
    /// With whether it is the last of its line.
    ask: Option<(Ask, bool)>,
    text: Vec<u8>,
}

struct Filling {
    pane: u64,
    parts: Vec<Vec<u8>>,
}

pub struct Talk {
    lines: Lines,
    block: Option<Block>,
    /// What was asked for and not answered, with whether it is the last of its line: after
    /// one that fails, the rest of its line is never answered.
    asked: VecDeque<(Ask, bool)>,
    /// Lines that were not sent yet.
    out: Vec<u8>,
    /// Whether tmux is known to be there. Only then something is sent.
    there: bool,
    /// It was asked to let go, and a shell may be there next.
    leaving: bool,
    begun: bool,
    /// It was asked to wait for an empty line at its end.
    waits: bool,
    over: bool,
    /// Lines of history to ask for.
    history: usize,
    size: (u16, u16),
    /// The size that each window was given, where it is not that of all.
    sizes: HashMap<u64, (u16, u16)>,
    /// Those whose size changed while another change is under way. tmux redraws all at each.
    unsized_yet: VecDeque<u64>,
    /// The size that a pane is to have once the last one was taken.
    next_size: Option<(u64, Turn, u16)>,
    /// By what the first answer is known, where somebody else spoke before.
    joins: Option<u32>,
    /// Whether windows can have sizes of their own.
    each: bool,
    /// The panes that are shown, and whether their output is wanted yet.
    shown: HashMap<u64, bool>,
    to_fill: VecDeque<(u64, bool)>,
    filling: Option<Filling>,
    /// What of each window its layout does not tell: its titles, and the columns of a scrollbar.
    edges: HashMap<u64, (Titles, u16)>,
    /// The windows changed since they were last asked for.
    stale: bool,
    text: Vec<u8>,
}

fn clean(words: &str) -> String {
    const MOST: usize = 300;
    words.chars().filter(|c| !c.is_control()).take(MOST).collect()
}

/// Whether this can be used. One that is built from its source has words around the number.
fn is_recent(version: &str) -> bool {
    let mut numbers = version.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap_or(u32::MAX));
    // One of OpenBSD tells the number of that system.
    version.contains("openbsd") || numbers.next().zip(numbers.next()).is_none_or(|v| v >= OLDEST)
}

impl Talk {
    /// `size` is that of a window that has one pane, and `history` how many lines above the
    /// screen are wanted of each pane.
    pub fn new(size: (u16, u16), history: usize) -> Self {
        Self {
            lines: Lines::default(),
            block: None,
            asked: VecDeque::new(),
            out: Vec::new(),
            there: false,
            leaving: false,
            begun: false,
            waits: false,
            over: false,
            history: history.max(1),
            size,
            sizes: HashMap::new(),
            unsized_yet: VecDeque::new(),
            next_size: None,
            joins: None,
            each: true,
            shown: HashMap::new(),
            to_fill: VecDeque::new(),
            filling: None,
            edges: HashMap::new(),
            stale: false,
            text: Vec::new(),
        }
    }

    /// Goes on with one that somebody began who is gone. Nothing is sent before `join`, as a
    /// shell may be there by now.
    pub fn resumed(size: (u16, u16), history: usize) -> Self {
        Self { begun: true, joins: Some(0), ..Self::new(size, history) }
    }

    /// Asks tmux to answer with this number. All that comes before that is for the one before.
    pub fn join(&mut self, number: u32) {
        if self.joins.is_some() {
            (self.joins, self.there) = (Some(number), true);
            self.say(&command::mark(number), &[]);
        }
    }

    /// Whether there is anything that tmux has not answered yet.
    pub fn waits(&self) -> bool {
        !self.over && (!self.asked.is_empty() || self.block.is_some() || self.joins.is_some())
    }

    /// Takes what came. Once the talk is over it gives what belongs to the terminal again.
    pub fn feed(&mut self, bytes: &[u8], hear: &mut impl Hear) -> Option<Vec<u8>> {
        let mut rest = bytes;
        // Taken out, as a line is part of it while it is looked at.
        let mut lines = std::mem::take(&mut self.lines);
        while !self.over {
            match lines.next(rest, self.block.is_some()) {
                Found::Nothing => {
                    self.lines = lines;
                    return None;
                }
                Found::Aside(taken) => rest = &rest[taken..],
                Found::Line(line, taken) => {
                    rest = &rest[taken..];
                    self.line(line, hear);
                }
                Found::End(kept, taken) => {
                    self.end(None, hear);
                    return Some([&kept, &rest[taken..]].concat());
                }
            }
        }
        // It said that it ends, and that is all that is still to come of it.
        let whole = [lines.rest(), rest.to_vec()].concat();
        Some(whole.strip_prefix(b"\x1b\\").map_or(whole.clone(), <[u8]>::to_vec))
    }

    /// Tells that a console stands between tmux and us that asks where the cursor is, and where
    /// it stands. See [`Talk::take_answer`].
    pub fn between(&mut self, cursor: (usize, usize)) {
        self.lines.between(cursor);
    }

    /// What that console is to be told now, whether tmux is there or not.
    pub fn take_answer(&mut self) -> Vec<u8> {
        self.lines.answer()
    }

    /// What is to be sent now.
    pub fn take_lines(&mut self) -> Vec<u8> {
        if self.there || self.over { std::mem::take(&mut self.out) } else { Vec::new() }
    }

    pub fn is_over(&self) -> bool {
        self.over
    }

    /// Asks tmux to let go of us, after all that was asked before. False if it is not known to
    /// be there, or was asked already.
    pub fn detach(&mut self) -> bool {
        if !self.there || self.leaving || self.over {
            return false;
        }
        self.say("", &[]);
        self.leaving = true;
        true
    }

    /// Leaves tmux to itself, whether it is still there or not. Gives what tells it so, and
    /// what came of a line that has no end.
    pub fn leave(&mut self) -> (&'static [u8], Vec<u8>) {
        let was = std::mem::replace(&mut self.over, true);
        self.forget();
        // An empty line does no harm to a shell either. If tmux is there after all, it says that
        // it ends and waits for one more, which is up to the person.
        (if was { b"" } else { b"\n" }, self.lines.rest())
    }

    fn forget(&mut self) {
        self.out = Vec::new();
        self.asked.clear();
        self.to_fill.clear();
        (self.block, self.filling) = (None, None);
    }

    fn end(&mut self, why: Option<String>, hear: &mut impl Hear) {
        self.over = true;
        self.forget();
        hear.news(News::Over(why));
    }

    fn say(&mut self, line: &str, asks: &[Ask]) {
        // Nobody would ever read them.
        const MOST: usize = 4 << 20;
        if self.over || self.leaving || self.out.len() > MOST {
            return;
        }
        self.out.extend_from_slice(line.as_bytes());
        self.out.push(b'\n');
        self.asked.extend(asks.iter().enumerate().map(|(i, ask)| (*ask, i + 1 == asks.len())));
    }

    /// Shows a pane: its state comes first, as output, and then what it prints.
    pub fn show(&mut self, pane: u64) {
        self.shown.insert(pane, false);
        self.to_fill.push_back((pane, false));
        self.fill_next();
    }

    pub fn hide(&mut self, pane: u64) {
        self.shown.remove(&pane);
        self.to_fill.retain(|f| f.0 != pane);
    }

    /// One after the other, as tmux holds all in memory that was not read.
    fn fill_next(&mut self) {
        if self.filling.is_some() {
            return;
        }
        let Some((pane, paused)) = self.to_fill.pop_front() else { return };
        let (line, asks) = (pane::command(pane, self.history), [Ask::Fill; pane::PARTS]);
        self.filling = Some(Filling { pane, parts: Vec::new() });
        if paused {
            self.say(&format!("{} ; {line}", pane::go_on(pane)), &[&[Ask::Quiet][..], &asks].concat());
        } else {
            self.say(&line, &asks);
        }
    }

    pub fn typed(&mut self, pane: u64, bytes: &[u8]) {
        command::keys(pane, bytes).for_each(|line| self.say(&line, &[Ask::Quiet]));
    }

    /// The size of a window in cells, which is asked for only if it is another one.
    pub fn resize(&mut self, window: u64, size: (u16, u16)) {
        let size = (size.0.max(1), size.1.max(1));
        if self.each {
            if self.sizes.insert(window, size) != Some(size) && !self.unsized_yet.contains(&window) {
                self.unsized_yet.push_back(window);
                self.size_next();
            }
        } else if self.size != size {
            self.size = size;
            self.say(&command::size(None, size), &[Ask::Quiet]);
        }
    }

    /// The last size that is wanted is all that counts by the time the one before was taken.
    fn size_next(&mut self) {
        if self.asked.iter().any(|a| a.0 == Ask::WindowSize) {
            return;
        }
        while let Some(window) = self.unsized_yet.pop_front() {
            if let Some(size) = self.sizes.get(&window) {
                return self.say(&command::size(Some(window), *size), &[Ask::WindowSize]);
            }
        }
    }

    pub fn split(&mut self, pane: u64, side: Side) {
        self.say(&command::split(pane, side), &[Ask::Act]);
    }

    /// Opens a window after another one.
    pub fn new_window(&mut self, beside: u64) {
        self.say(&command::new_window(beside), &[Ask::Act]);
    }

    pub fn rename(&mut self, window: u64, name: &str) {
        self.say(&command::rename(window, name), &[Ask::Act]);
        self.ask_windows();
    }

    pub fn resize_pane(&mut self, pane: u64, turn: Turn, cells: u16) {
        if self.asked.iter().any(|a| a.0 == Ask::PaneSize) {
            self.next_size = Some((pane, turn, cells));
        } else {
            self.say(&command::resize(pane, turn, cells.max(1)), &[Ask::PaneSize]);
        }
    }

    /// Moves an edge of a pane outwards.
    pub fn stretch(&mut self, pane: u64, side: Side, cells: u16) {
        self.say(&command::stretch(pane, side, cells), &[Ask::Act]);
    }

    pub fn join_pane(&mut self, pane: u64, beside: u64, side: Side) {
        self.say(&command::join(pane, beside, side), &[Ask::Act]);
    }

    /// Gives a pane a window of its own.
    pub fn part_pane(&mut self, pane: u64) {
        self.say(&command::part(pane), &[Ask::Act]);
    }

    pub fn swap(&mut self, pane: u64, other: u64) {
        self.say(&command::swap(pane, other), &[Ask::Act]);
    }

    /// Shares the room out evenly where that pane is.
    pub fn even(&mut self, pane: u64) {
        self.say(&command::even(pane), &[Ask::Act]);
    }

    pub fn arrange(&mut self, pane: u64, arrangement: Arrangement) {
        self.say(&command::arrange(pane, arrangement), &[Ask::Act]);
    }

    pub fn zoom(&mut self, pane: u64) {
        self.say(&command::zoom(pane), &[Ask::Act]);
    }

    pub fn kill_pane(&mut self, pane: u64) {
        self.say(&command::kill_pane(pane), &[Ask::Act]);
    }

    pub fn kill_window(&mut self, window: u64) {
        self.say(&command::kill_window(window), &[Ask::Act]);
    }

    pub fn select_window(&mut self, window: u64) {
        self.say(&command::select_window(window), &[Ask::Select]);
    }

    pub fn select_pane(&mut self, pane: u64) {
        self.say(&command::select_pane(pane), &[Ask::Select]);
    }

    /// The colours that programs in a pane hear of when they ask.
    pub fn colours(&mut self, pane: u64, text: [u8; 3], back: [u8; 3]) {
        command::colours(pane, text, back).iter().for_each(|line| self.say(line, &[Ask::Quiet]));
    }

    fn ask_windows(&mut self) {
        if self.asked.iter().any(|a| a.0 == Ask::Windows) || self.block.as_ref().is_some_and(|b| matches!(b.ask, Some((Ask::Windows, _)))) {
            self.stale = true;
        } else {
            self.say(command::WINDOWS, &[Ask::Windows]);
        }
    }

    fn line(&mut self, line: &[u8], hear: &mut impl Hear) {
        if let Some(block) = &mut self.block {
            let Some(well) = block.mark.is_ended_by(line) else {
                if (block.ask.is_some_and(|a| a.0 != Ask::Quiet) || self.joins.is_some()) && block.text.len() + line.len() < LONGEST_ANSWER {
                    block.text.extend_from_slice(line);
                    block.text.push(b'\n');
                }
                return;
            };
            if let Some(block) = self.block.take() {
                if let Some(number) = self.joins {
                    let name = block.text.strip_suffix(b"\n").and_then(|t| t.strip_prefix(command::marked(number).as_bytes()));
                    if let Some(name) = name.filter(|_| well) {
                        hear.news(News::Session(clean(&String::from_utf8_lossy(name))));
                        self.joins = None;
                        self.begin();
                    }
                    return;
                }
                self.answered(&block, well, hear);
            }
            return;
        }
        let note = notes::read(line);
        if self.joins.is_some() && !matches!(note, Note::Begin(_) | Note::Exit(_)) {
            return;
        }
        if note != Note::Stray && self.begun {
            self.there = true;
        }
        match note {
            Note::Output { pane, text } => {
                if self.shown.get(&pane) == Some(&true) {
                    self.text.clear();
                    notes::plain(text, &mut self.text);
                    hear.output(pane, &self.text);
                }
            }
            Note::Begin(mark) => {
                let ask = if mark.ours { self.asked.pop_front() } else { None };
                self.block = Some(Block { mark, ask, text: Vec::new() });
            }
            Note::Layout { window, whole, shown } => {
                let (titles, bar) = self.edges.get(&window).copied().unwrap_or_default();
                if let Some(shape) = Shape::read(whole, shown, titles) {
                    hear.news(News::Shape(window, Shape { bar, ..shape }));
                }
            }
            Note::Windows => self.ask_windows(),
            Note::Closed(window) => {
                self.edges.remove(&window);
                self.sizes.remove(&window);
                hear.news(News::Closed(window));
            }
            Note::Session(name) => {
                hear.news(News::Session(clean(name)));
                // It may be another session, with windows of its own.
                self.ask_windows();
            }
            Note::ActiveWindow(window) if !self.selects() => hear.news(News::ActiveWindow(window)),
            Note::ActivePane { pane, .. } if !self.selects() => hear.news(News::ActivePane(pane)),
            Note::Paused(pane) => {
                if let Some(wanted) = self.shown.get_mut(&pane) {
                    *wanted = false;
                    // Said again and again, it is still one thing to do.
                    self.to_fill.retain(|f| f.0 != pane);
                    self.to_fill.push_back((pane, true));
                    self.fill_next();
                }
            }
            Note::Runs { pane, name } if self.shown.contains_key(&pane) => hear.news(News::Runs(pane, Some(clean(name)).filter(|n| !n.is_empty()))),
            Note::Message(words) => hear.news(News::Said(clean(words))),
            Note::Exit(why) => {
                let why = clean(why);
                self.end(Some(why).filter(|w| !w.is_empty() && !w.starts_with("detached")), hear);
                // If it ended before it heard the wish, a shell gets an empty line, which does no harm.
                self.out.extend(self.waits.then_some(b'\n'));
            }
            Note::Stray if !line.is_empty() => {
                self.there = false;
                hear.news(News::Doubt(clean(&String::from_utf8_lossy(line))));
            }
            _ => {}
        }
    }

    /// Whether a choice of ours is on its way, so that what tmux tells of is older.
    fn selects(&self) -> bool {
        self.asked.iter().any(|a| a.0 == Ask::Select)
    }

    /// What is asked first, before all that was wished for already.
    fn begin(&mut self) {
        let (begun, asked) = (std::mem::take(&mut self.out), std::mem::take(&mut self.asked));
        self.say(command::VERSION, &[Ask::Version]);
        self.say(&command::begin(), &[Ask::Quiet]);
        self.waits = true;
        self.say(command::NEW_LAYOUTS, &[Ask::Quiet]);
        self.say(command::RUNS, &[Ask::Quiet]);
        self.say(command::EDGES, &[Ask::Quiet]);
        self.say(&command::size(None, self.size), &[Ask::Quiet]);
        self.say(command::WINDOWS, &[Ask::Windows]);
        self.out.extend(begun);
        self.asked.extend(asked);
    }

    fn answered(&mut self, block: &Block, well: bool, hear: &mut impl Hear) {
        if !self.begun {
            // The first is for what started it. Whoever only prints a file does not get here.
            self.begun = true;
            self.there = true;
            self.begin();
            return;
        }
        let Some((ask, last)) = block.ask else { return };
        if !well && !last {
            while self.asked.pop_front().is_some_and(|a| !a.1) {}
        }
        match ask {
            Ask::Fill => self.filled(block, well, hear),
            Ask::Version => {
                let version = clean(&String::from_utf8_lossy(&block.text));
                if well && !is_recent(&version) {
                    self.out = b"\n".to_vec();
                    self.asked.clear();
                    hear.news(News::Said(format!("Cannot show tmux windows as tabs because version {version} is too old. Update tmux to {}.{} or newer.", OLDEST.0, OLDEST.1)));
                }
            }
            Ask::Windows => {
                if well {
                    let windows: Vec<_> = block.text.split(|&b| b == b'\n').take(MOST_WINDOWS).filter_map(|line| self.window(line)).collect();
                    hear.news(News::Windows(windows));
                }
                if std::mem::take(&mut self.stale) {
                    self.ask_windows();
                }
            }
            Ask::WindowSize if !well && self.each => {
                // An older one gives all windows one size.
                self.each = false;
                if let Some(size) = self.sizes.values().next().copied() {
                    self.size = size;
                    self.say(&command::size(None, size), &[Ask::Quiet]);
                }
                self.sizes.clear();
                self.unsized_yet.clear();
            }
            Ask::WindowSize => self.size_next(),
            Ask::PaneSize => {
                if let Some((pane, turn, cells)) = self.next_size.take() {
                    self.resize_pane(pane, turn, cells);
                }
            }
            Ask::Act | Ask::Select if !well => hear.news(News::Said(clean(&String::from_utf8_lossy(&block.text)))),
            _ => {}
        }
    }

    fn filled(&mut self, block: &Block, well: bool, hear: &mut impl Hear) {
        let Some(filling) = &mut self.filling else { return };
        if well {
            filling.parts.push(block.text.clone());
            if filling.parts.len() < pane::PARTS {
                return;
            }
        }
        let Some(Filling { pane, parts }) = self.filling.take() else { return };
        // It may be gone, or paused again, and then it is asked for once more.
        let again = self.to_fill.iter().any(|f| f.0 == pane);
        if let (Ok(parts), Some(wanted)) = (parts.try_into(), self.shown.get_mut(&pane)) {
            *wanted = !again;
            hear.output(pane, &pane::bytes(&parts));
        }
        self.fill_next();
    }

    fn window(&mut self, line: &[u8]) -> Option<Window> {
        let (window, rest) = word(line);
        let (active, rest) = word(rest);
        let (pane, rest) = word(rest);
        let (titles, rest) = word(rest);
        let (width, rest) = word(rest);
        let (whole, rest) = word(rest);
        let (shown, name) = word(rest);
        let window = id(b'@', window)?;
        let titles = match titles {
            b"top" => Titles::Top,
            b"bottom" => Titles::Bottom,
            _ => Titles::None,
        };
        let pane = id(b'%', pane)?;
        let mut shape = Shape::read(std::str::from_utf8(whole).ok()?, std::str::from_utf8(shown).ok()?, titles)?;
        // All panes have the same, so what the active one lacks of its cell tells it.
        let cell = shape.sizes().into_iter().find(|p| p.0 == pane && shape.floats.iter().all(|f| f.pane != pane));
        shape.bar = cell.zip(notes::number(width)).map_or(0, |(cell, width)| u64::from(cell.1).saturating_sub(width) as u16);
        self.edges.insert(window, (titles, shape.bar));
        let name = Some(clean(&String::from_utf8_lossy(name))).filter(|n| !n.is_empty());
        Some(Window { window, active: active == b"1", pane, name, shape })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Deaf;

    impl Hear for Deaf {
        fn output(&mut self, _: u64, _: &[u8]) {}
        fn news(&mut self, _: News) {}
    }

    #[test]
    fn many_pauses_are_one_thing_to_do() {
        let mut talk = Talk::new((80, 24), 10);
        talk.show(1);
        talk.feed(b"%begin 1 1 0\r\n%end 1 1 0\r\n", &mut Deaf);
        let before = talk.take_lines().len();
        talk.feed(&b"%pause %1\r\n".repeat(10_000), &mut Deaf);
        assert_eq!((talk.to_fill.len(), talk.take_lines().len()), (1, 0));
        assert!(before > 0);
    }
}
