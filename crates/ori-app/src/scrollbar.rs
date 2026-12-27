//! The bar beside the text of a pane: how much there is above, where the view is in it, and
//! where commands began and something was found. It is only worked out while it shows, and
//! takes its room from the empty edge of the pane, which is there with it and without.

use crate::app::App;
use crate::choice::words;
use crate::console::Consoles;
use crate::finding::{BITE, Finding};
use crate::pace::sooner;
use crate::pane::Pane;
use crate::picture::{Hand, Hold, Under};
use crate::room::Room;
use crate::theme::{Chrome, Theme};
use ori_mux::PaneId;
use ori_render::folds::Folds;
use ori_render::quad::{Quad, Rect, Rgba};
use ori_vt::Terminal;
use ori_vt::cell::Mark;
use ori_vt::grid::Grid;
use ori_vt::input::Button;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::ops::Range;
use std::time::{Duration, Instant};

words! {
    /// When the bar shows.
    pub enum Shows {
        /// While the view is not at the end, the pointer is on it, or something is looked for.
        Scrolling = "scrolling",
        Always = "always",
        Never = "never",
    }
}

/// Logical pixels: the least height of the part that is dragged, the height of a mark, and
/// how far from a mark a press still means it.
const LEAST: f64 = 24.0;
const MARK: f64 = 2.0;
const NEAR: f64 = 2.0;
/// How far a pressed pointer goes before it drags.
const SHAKES: f64 = 4.0;

/// What a flood of output changes in the bar is shown this often. Nobody can follow more.
const OFTEN: Duration = Duration::from_millis(250);

/// Commands that are remembered, the newest. It takes thousands of them to fill the bar.
const MOST: usize = 10_000;

/// Lines that are looked at before the clock is.
const STEP: u64 = 4096;

/// How long the text is, in rows as they show, and where the view is in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent {
    all: u64,
    view: u64,
    above: f64,
}

impl Extent {
    /// Nothing if all of it is in view.
    pub fn of(pane: &Pane, terminal: &Terminal) -> Option<Self> {
        let (start, latest) = (terminal.grid().numbers().start, pane.latest(terminal));
        if terminal.is_alternate() || latest <= start {
            return None;
        }
        let (folds, view) = (pane.folds(terminal), terminal.grid().size().rows as u64);
        let rows = |line| folds.rows(start, line).max(0) as u64;
        Some(Self { all: rows(latest) + view, view, above: rows(pane.first_line(terminal)) as f64 + pane.part() })
    }

    /// The most rows that can be above the view.
    fn most(&self) -> u64 {
        self.all - self.view
    }
}

/// Where the bar is, in pixels of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    pub area: Rect,
    /// Pixels in a logical one.
    pub scale: f64,
}

impl Track {
    fn pixels(&self, length: f64) -> i32 {
        ((length * self.scale).round() as i32).max(1)
    }

    /// The part that stands for the view. It is never too small to be hit, and never beyond
    /// the ends.
    pub fn thumb(&self, extent: &Extent) -> Rect {
        let height = (self.area.height as f64 * extent.view as f64 / extent.all as f64).round() as i32;
        let height = height.max(self.pixels(LEAST)).min(self.area.height);
        let down = extent.above / extent.most().max(1) as f64;
        Rect { y: self.area.y + ((self.area.height - height) as f64 * down.clamp(0.0, 1.0)).round() as i32, height, ..self.area }
    }

    /// How many rows are above the view if that part begins at a height.
    fn above(&self, extent: &Extent, top: i32) -> u64 {
        let way = self.area.height - self.thumb(extent).height;
        if way <= 0 {
            return extent.most();
        }
        let down = (top - self.area.y) as f64 / way as f64;
        (down.clamp(0.0, 1.0) * extent.most() as f64).round() as u64
    }

    /// The parts that can be told apart: how many there are, not more than rows or pixels.
    fn slots(&self, extent: &Extent) -> u64 {
        extent.all.min(self.area.height.max(0) as u64)
    }

    fn slot_at(&self, extent: &Extent, slot: u64) -> i32 {
        self.area.y + (slot as f64 * self.area.height as f64 / self.slots(extent).max(1) as f64) as i32
    }

    /// The line that each of them begins with, and the one after all.
    fn lines(&self, extent: &Extent, start: u64, folds: &Folds) -> Vec<u64> {
        let slots = self.slots(extent);
        let row = |slot: u64| (slot as u128 * extent.all as u128 / slots.max(1) as u128) as u64;
        let mut line = start;
        (0..=slots).map(|slot| {
            if slot > 0 {
                line = folds.down(line, row(slot) - row(slot - 1));
            }
            line
        }).collect()
    }

    /// A stroke for every part that has something, those that touch in one piece.
    fn strokes(&self, extent: &Extent, lines: &[u64], x: Range<i32>, color: Rgba, mut has: impl FnMut(Range<u64>) -> bool, quads: &mut Vec<Quad>) {
        let (thick, end) = (self.pixels(MARK), self.area.y + self.area.height);
        let mut piece: Option<Range<i32>> = None;
        let mut put = |piece: Range<i32>| quads.push(Quad::solid(Rect { x: x.start, y: piece.start, width: x.end - x.start, height: piece.end - piece.start }, color));
        for slot in (0..lines.len().saturating_sub(1)).filter(|&slot| has(lines[slot]..lines[slot + 1])) {
            // The last ones stand on the end, not beyond it.
            let y = self.slot_at(extent, slot as u64).min(end - thick);
            match &mut piece {
                Some(piece) if y <= piece.end => piece.end = y + thick,
                _ => piece.replace(y..y + thick).into_iter().for_each(&mut put),
            }
        }
        piece.into_iter().for_each(put);
    }
}

/// Where commands began and which of them failed, by lines. Those of the scrollback are
/// looked for once; what is on the screen may still change.
#[derive(Debug, Default)]
struct Commands {
    columns: usize,
    /// The lines that were gone through.
    seen: Range<u64>,
    all: VecDeque<(u64, bool)>,
    /// Those after them.
    tail: Vec<(u64, bool)>,
}

impl Commands {
    /// Says whether there is more to go through when time is up.
    fn work(&mut self, grid: &Grid, until: Instant) -> bool {
        let failed = |line| grid.exit(line).is_some_and(|code| code != 0);
        let begins = |line: &u64| grid.mark(*line) == Some(Mark::Prompt);
        let (held, settled) = (grid.numbers(), grid.number(0));
        if self.columns != grid.size().columns || self.seen.end < held.start {
            // Rows are numbered anew, or none of those is left.
            *self = Self { columns: grid.size().columns, seen: settled..settled, ..Self::default() };
        }
        // Lines come back to the screen when that grows, and go when others come.
        self.seen = self.seen.start.max(held.start)..self.seen.end.min(settled);
        self.seen.start = self.seen.start.min(self.seen.end);
        while self.all.back().is_some_and(|c| c.0 >= self.seen.end) {
            self.all.pop_back();
        }
        while self.all.front().is_some_and(|c| c.0 < held.start) {
            self.all.pop_front();
        }
        // How the last one ends is written down later, but before the next one begins.
        if let Some(last) = self.all.back_mut() {
            last.1 = failed(last.0);
        }
        let mut late = false;
        while self.seen.end < settled && !late {
            let next = self.seen.end..settled.min(self.seen.end + STEP);
            self.seen.end = next.end;
            self.all.extend(next.filter(begins).map(|line| (line, failed(line))));
            self.all.drain(..self.all.len().saturating_sub(MOST));
            late = Instant::now() >= until;
        }
        // Older ones may come from the front too, while they are wrapped anew.
        while self.seen.end >= settled && self.seen.start > held.start && self.all.len() < MOST && !late {
            let next = held.start.max(self.seen.start.saturating_sub(STEP))..self.seen.start;
            self.seen.start = next.start;
            next.rev().filter(begins).for_each(|line| self.all.push_front((line, failed(line))));
            late = Instant::now() >= until;
        }
        self.tail.clear();
        self.tail.extend((settled..held.end).filter(begins).map(|line| (line, failed(line))));
        self.seen.end < settled || self.seen.start > held.start && self.all.len() < MOST
    }

    /// Those that began on some lines.
    fn on(&self, lines: Range<u64>) -> impl Iterator<Item = (u64, bool)> {
        let all = self.all.range(self.all.partition_point(|c| c.0 < lines.start)..);
        all.chain(&self.tail).copied().skip_while(move |c| c.0 < lines.start).take_while(move |c| c.0 < lines.end)
    }
}

/// What a press on the bar comes to.
#[derive(Debug, Clone, PartialEq)]
pub enum Press {
    /// It has hold of the part for the view, so far from its top.
    Thumb(i32),
    /// It goes there first: that part gets its middle, so far from its top, to the pointer.
    Track(i32),
    /// A command began on this line.
    Command(u64),
    /// Something was found on these.
    Found(Range<u64>),
}

/// What decides how the bar looks, but for the output.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    track: Track,
    lit: bool,
    first: (u64, u64),
    colors: [Rgba; 7],
    /// The search, by where it is.
    here: Option<u64>,
}

pub struct Bar {
    commands: Commands,
    look: Option<Look>,
    /// What the output was, and how much was found in it.
    seen: (Range<u64>, u64, usize),
    drawn: Instant,
    more: bool,
    extent: Option<Extent>,
    pub quads: Vec<Quad>,
}

impl Bar {
    pub fn new() -> Self {
        Self { commands: Commands::default(), look: None, seen: (0..0, 0, 0), drawn: Instant::now(), more: false, extent: None, quads: Vec::new() }
    }

    /// Brings it up to date. Says whether it looks different, and when to come again.
    /// `lit` is when the pointer is on it or has hold of it.
    pub fn update(&mut self, pane: &Pane, track: Track, lit: bool, chrome: &Chrome, now: Instant) -> (bool, Option<Instant>) {
        pane.with(|t| {
            let (grid, finding) = (t.grid(), pane.finding.as_deref());
            // At either end it is the output that moves the view, not the person.
            let first = match pane.first_line(t) {
                first if first == pane.latest(t) => u64::MAX,
                first if first == grid.numbers().start => 0,
                first => first,
            };
            let look = Look {
                track,
                lit,
                first: (first, pane.part().to_bits()),
                colors: [chrome.surface, chrome.border_strong, chrome.accent, chrome.text_muted, chrome.danger, chrome.accent, chrome.text],
                here: finding.and_then(Finding::here).map(|h| h.start.line),
            };
            let seen = (grid.numbers(), grid.revision(), finding.map_or(0, Finding::found));
            let same = self.look == Some(look);
            if same && seen == self.seen && !self.more {
                return (false, None);
            }
            // What the person does shows at once, and what is printed soon.
            if same && now < self.drawn + OFTEN && !self.more {
                return (false, Some(self.drawn + OFTEN));
            }
            (self.look, self.seen, self.drawn) = (Some(look), seen, now);
            self.more = self.commands.work(grid, now + BITE);
            self.extent = Extent::of(pane, t);
            let quads = self.paint(&look, grid.numbers().start, pane.folds(t), finding);
            let changed = quads != self.quads;
            self.quads = quads;
            (changed, self.more.then_some(now))
        })
    }

    fn paint(&self, look: &Look, start: u64, folds: &Folds, finding: Option<&Finding>) -> Vec<Quad> {
        let Some(extent) = &self.extent else { return Vec::new() };
        let (track, area) = (&look.track, look.track.area);
        let [ground, thumb, lit, command, failed, found, here] = look.colors;
        let mut quads = vec![Quad::solid(area, ground), Quad::solid(track.thumb(extent), if look.lit { lit } else { thumb })];
        let lines = track.lines(extent, start, folds);
        let whole = area.x..area.x + area.width;
        // Side by side, so that neither hides the other.
        let half = area.x + area.width / 2;
        let commands = if finding.is_some() { area.x..half } else { whole.clone() };
        track.strokes(extent, &lines, commands.clone(), command, |l| self.commands.on(l).next().is_some(), &mut quads);
        track.strokes(extent, &lines, commands, failed, |l| self.commands.on(l).any(|c| c.1), &mut quads);
        if let Some(finding) = finding {
            track.strokes(extent, &lines, half..whole.end, found, |l| finding.any(l), &mut quads);
            track.strokes(extent, &lines, whole, here, |l| look.here.is_some_and(|h| l.contains(&h)), &mut quads);
        }
        quads
    }

    /// What a press at a height means.
    pub fn press(&mut self, pane: &Pane, track: &Track, y: i32) -> Option<Press> {
        if self.extent.is_none() {
            // It was not drawn yet.
            self.extent = pane.with(|t| Extent::of(pane, t));
            pane.with(|t| self.commands.work(t.grid(), Instant::now() + BITE));
        }
        let extent = self.extent?;
        let thumb = track.thumb(&extent);
        if (thumb.y..thumb.y + thumb.height).contains(&y) {
            return Some(Press::Thumb(y - thumb.y));
        }
        let near = track.pixels(NEAR);
        let thick = track.pixels(MARK);
        let marked = pane.with(|t| {
            let lines = track.lines(&extent, t.grid().numbers().start, pane.folds(t));
            let on = lines.windows(2).enumerate().filter_map(|(slot, l)| {
                let top = track.slot_at(&extent, slot as u64).min(track.area.y + track.area.height - thick);
                let off = (top - y).max(y - (top + thick - 1)).max(0);
                (off <= near).then_some((off, l[0]..l[1]))
            });
            let found = |lines: &Range<u64>| pane.finding.as_ref().is_some_and(|f| f.any(lines.clone()));
            // What is looked for now is meant sooner than a command beside it.
            let means = |lines: Range<u64>| {
                let command = self.commands.on(lines.clone());
                if found(&lines) { Some(Press::Found(lines)) } else { command.max_by_key(|c| c.1).map(|c| Press::Command(c.0)) }
            };
            on.filter_map(|(off, lines)| Some((off, means(lines)?))).min_by_key(|(off, press)| (*off, matches!(press, Press::Command(_)))).map(|m| m.1)
        });
        Some(marked.unwrap_or(Press::Track(thumb.height / 2)))
    }

    pub fn state(&self) -> Value {
        let rect = |r: Rect| json!({ "x": r.x, "y": r.y, "width": r.width, "height": r.height });
        let commands = || self.commands.all.iter().chain(&self.commands.tail);
        match (self.extent, self.look) {
            (Some(extent), Some(look)) => json!({
                "track": rect(look.track.area), "thumb": rect(look.track.thumb(&extent)), "rows": extent.all, "above": extent.above,
                "commands": commands().count(), "failed": commands().filter(|c| c.1).count(), "lit": look.lit,
            }),
            _ => Value::Null,
        }
    }
}

impl Track {
    /// The part for the view goes to a height. Says whether the view moved.
    pub fn drag(&self, pane: &mut Pane, top: i32) -> bool {
        // As the text is now, not as it was drawn: output that goes on must not carry it off.
        let to = pane.with(|t| {
            let extent = Extent::of(pane, t)?;
            let above = self.above(&extent, top);
            let line = pane.folds(t).down(t.grid().numbers().start, above);
            Some((pane.first_line(t), (above < extent.most()).then_some(line)))
        });
        let Some((before, line)) = to else { return false };
        pane.show(line);
        pane.with(|t| pane.first_line(t)) != before
    }
}

/// What a held button has of the bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Grip {
    /// The part for the view, so far from its top.
    Held(i32),
    /// It went to a mark, pressed at this height. A hand that shakes does not leave it.
    Marked(i32),
}

/// The room beside the text of a pane that is on show.
pub struct Strip {
    pub pane: PaneId,
    pub rect: ori_mux::Rect,
    /// Whether there is anything to scroll. Else it belongs to the pane.
    pub live: bool,
    pub bar: Option<Bar>,
}

/// The pane whose bar the pointer has hold of or is on.
pub fn lit(hand: &Hand, covered: bool) -> Option<PaneId> {
    match (hand.hold, hand.under) {
        (Some(Hold::Scrollbar(pane, _)), _) => Some(pane),
        (None, Under::Scrollbar(pane)) if !covered => Some(pane),
        _ => None,
    }
}

/// Brings the bars up to date. Says whether one looks different, and when to look again.
pub fn follow(strips: &mut [Strip], (room, wanted, lit): (&Room, Shows, Option<PaneId>), shown: &[(&ori_mux::Pane, ori_mux::Rect)], consoles: &Consoles, theme: &Theme, now: Instant) -> (bool, Option<Instant>) {
    let (mut changed, mut again) = (false, None);
    for strip in strips {
        let Some(console) = shown.iter().find(|(p, _)| p.id == strip.pane).and_then(|(p, _)| consoles.get(&p.content)) else { continue };
        let (can, stands) = shows(wanted, &console.pane);
        strip.live = can;
        let lit = can && lit == Some(strip.pane);
        let Some(track) = room.track(strip.rect).filter(|_| stands || lit) else {
            changed |= strip.bar.take().is_some();
            continue;
        };
        let (new, due) = strip.bar.get_or_insert_with(Bar::new).update(&console.pane, track, lit, &theme.chrome, now);
        changed |= new;
        sooner(&mut again, due);
    }
    (changed, again)
}

/// The pane whose bar a point is on, if there is one to have hold of.
pub fn strip_at(strips: &[Strip], layout: &ori_mux::Layout, x: i32, y: i32) -> Option<PaneId> {
    let strip = strips.iter().find(|s| s.live && s.rect.contains(x, y))?;
    layout.panes.iter().any(|p| p.0 == strip.pane).then_some(strip.pane)
}

impl App {
    /// The left button went down on the bar of a pane.
    pub fn press_bar(&mut self, at: usize, pane: PaneId, y: i32) {
        let Some(console) = self.content(pane).and_then(|c| self.consoles.get_mut(&c)) else { return };
        let window = &mut self.windows[at];
        let room = window.room();
        let Some(strip) = window.strips.iter_mut().find(|s| s.pane == pane) else { return };
        let Some(track) = room.track(strip.rect) else { return };
        let Some(press) = strip.bar.get_or_insert_with(Bar::new).press(&console.pane, &track, y) else { return };
        let grip = match press {
            Press::Thumb(grip) => Grip::Held(grip),
            Press::Track(grip) => {
                track.drag(&mut console.pane, y - grip);
                Grip::Held(grip)
            }
            Press::Command(line) => {
                console.pane.show(Some(line));
                Grip::Marked(y)
            }
            Press::Found(lines) => {
                console.pane.finding.iter_mut().for_each(|f| f.go(lines.clone()));
                Grip::Marked(y)
            }
        };
        window.hold = Some((Button::Left, Hold::Scrollbar(pane, grip)));
        window.refresh();
    }

    /// The pointer moves with the bar in hold.
    pub fn drag_bar(&mut self, at: usize, pane: PaneId, grip: Grip, y: i32) {
        let Some(console) = self.content(pane).and_then(|c| self.consoles.get_mut(&c)) else { return };
        let window = &mut self.windows[at];
        let Some(track) = window.strips.iter().find(|s| s.pane == pane).and_then(|s| window.room().track(s.rect)) else { return };
        let held = match grip {
            Grip::Held(held) => held,
            Grip::Marked(from) if (y - from).abs() <= track.pixels(SHAKES) => return,
            Grip::Marked(from) => {
                let Some(extent) = console.pane.with(|t| Extent::of(&console.pane, t)) else { return };
                from - track.thumb(&extent).y
            }
        };
        window.hold = Some((Button::Left, Hold::Scrollbar(pane, Grip::Held(held))));
        if track.drag(&mut console.pane, y - held) {
            window.handle.request_redraw();
        }
    }
}

/// Whether a pane can have one, and whether it has it though the pointer is elsewhere.
pub fn shows(shows: Shows, pane: &Pane) -> (bool, bool) {
    if shows == Shows::Never {
        return (false, false);
    }
    pane.with(|t| {
        let (first, latest) = (pane.first_line(t), pane.latest(t));
        let can = !t.is_alternate() && latest > t.grid().numbers().start;
        (can, can && (shows == Shows::Always || pane.finding.is_some() || first < latest))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find::Case;
    use crate::finding::Wanted;
    use crate::pane::Begin;
    use ori_pty::{Host, Sink, Source, Spec, Writer};
    use std::sync::Mutex;

    /// A pane that is fed by hand.
    struct Hand(Mutex<Option<Box<dyn Sink>>>);
    struct Line(Writer);

    impl Source for Line {
        fn writer(&self) -> Writer {
            self.0.clone()
        }
        fn resize(&self, _: ori_pty::Size) -> anyhow::Result<()> {
            Ok(())
        }
        fn running(&self) -> Option<String> {
            None
        }
        fn directory(&self) -> Option<std::path::PathBuf> {
            None
        }
    }

    impl Host for Hand {
        fn start(&self, _: &Spec, _: ori_pty::Size, hear: ori_pty::Hear) -> anyhow::Result<Box<dyn Source>> {
            let writer = Writer::through(|_, _| ());
            *self.0.lock().unwrap() = Some(hear(writer.clone()));
            Ok(Box::new(Line(writer)))
        }
    }

    const SIZE: ori_pty::Size = ori_pty::Size { rows: 10, columns: 20, width: 200, height: 200 };
    const TRACK: Track = Track { area: Rect { x: 190, y: 10, width: 6, height: 200 }, scale: 1.0 };

    fn pane(scrollback: usize) -> (Pane, Box<dyn Sink>) {
        let host = Hand(Mutex::default());
        let pane = Pane::spawn(&host, &Begin::from(&Spec::default()), SIZE, crate::pane::Rules { scrollback, ..Default::default() }, &Theme::built_in(), |_| ()).unwrap();
        let sink = host.0.lock().unwrap().take().unwrap();
        (pane, sink)
    }

    fn lines(sink: &mut dyn Sink, range: Range<usize>) {
        range.for_each(|n| sink.output(format!("line {n}\r\n").as_bytes()));
    }

    /// One command with some lines of output.
    fn command(sink: &mut dyn Sink, lines: usize, code: i32) {
        sink.output(format!("\x1b]133;A\x07$ \x1b]133;B\x07run\r\n\x1b]133;C\x07{}\x1b]133;D;{code}\x07", "out\r\n".repeat(lines)).as_bytes());
    }

    fn drawn(bar: &mut Bar, pane: &Pane) -> Vec<Quad> {
        let theme = Theme::built_in();
        let mut now = Instant::now() + OFTEN;
        while let (_, Some(_)) = bar.update(pane, TRACK, false, &theme.chrome, now) {
            now += OFTEN;
        }
        bar.quads.clone()
    }

    fn of(quads: &[Quad], color: Rgba) -> Vec<(i16, u16)> {
        quads.iter().filter(|q| q.color == color).map(|q| (q.y, q.height)).collect()
    }

    fn first(pane: &Pane) -> u64 {
        pane.with(|t| pane.first_line(t))
    }

    #[test]
    fn the_part_for_the_view_is_never_too_small_nor_beyond_the_ends() {
        for all in [11, 12, 30, 1000, 10_000_000] {
            for above in [0, 1, (all - 10) / 2, all - 10] {
                let extent = Extent { all, view: 10, above: above as f64 };
                let thumb = TRACK.thumb(&extent);
                assert!(thumb.height >= 24 && thumb.y >= 10 && thumb.y + thumb.height <= 210, "{extent:?}: {thumb:?}");
                assert!((above > 0 || thumb.y == 10) && (above < all - 10 || thumb.y + thumb.height == 210), "{extent:?}: {thumb:?}");
            }
        }
        // A pane that is lower than that part still has it within itself.
        let low = Track { area: Rect { height: 9, ..TRACK.area }, ..TRACK };
        assert_eq!(low.thumb(&Extent { all: 100, view: 10, above: 40.0 }), low.area);
    }

    #[test]
    fn there_is_none_where_nothing_can_be_scrolled() {
        let (mut pane, mut sink) = pane(100);
        assert_eq!(shows(Shows::Always, &pane), (false, false));
        lines(&mut *sink, 0..50);
        assert_eq!((shows(Shows::Always, &pane), shows(Shows::Scrolling, &pane), shows(Shows::Never, &pane)), ((true, true), (true, false), (false, false)));
        pane.scroll(-1);
        assert_eq!(shows(Shows::Scrolling, &pane), (true, true));
        // A program that fills the screen has a screen of its own.
        sink.output(b"\x1b[?1049h");
        assert_eq!(shows(Shows::Always, &pane), (false, false));
        assert!(drawn(&mut Bar::new(), &pane).is_empty());
        sink.output(b"\x1b[?1049l\x1b[3J");
        assert_eq!(shows(Shows::Always, &pane), (false, false), "the scrollback was cleared");
        pane.start_finding(Wanted::default(), Case::Smart);
        lines(&mut *sink, 0..50);
        pane.scroll(1000);
        assert_eq!(shows(Shows::Scrolling, &pane), (true, true), "it shows where something was found");
    }

    #[test]
    fn a_press_does_not_move_the_part_and_a_drag_goes_with_the_pointer() {
        let (mut pane, mut sink) = pane(1000);
        lines(&mut *sink, 0..500);
        pane.scroll(-200);
        let mut bar = Bar::new();
        drawn(&mut bar, &pane);
        let (at, thumb) = (first(&pane), TRACK.thumb(&bar.extent.unwrap()));
        for y in [thumb.y, thumb.y + 7, thumb.y + thumb.height - 1] {
            assert_eq!(bar.press(&pane, &TRACK, y), Some(Press::Thumb(y - thumb.y)));
            // Rows are finer than pixels here, so that it may be off by less than one.
            TRACK.drag(&mut pane, y - (y - thumb.y));
            assert!(first(&pane).abs_diff(at) <= 2, "{} {at}", first(&pane));
        }
        TRACK.drag(&mut pane, -500);
        assert_eq!(first(&pane), pane.with(|t| t.grid().numbers().start));
        TRACK.drag(&mut pane, 5000);
        assert_eq!(shows(Shows::Scrolling, &pane), (true, false), "at the end it follows the output again");
        lines(&mut *sink, 0..5);
        assert_eq!(first(&pane), pane.with(|t| pane.latest(t)));
        // Beside that part it goes to the pointer at once.
        drawn(&mut bar, &pane);
        assert_eq!(bar.press(&pane, &TRACK, 60), Some(Press::Track(12)));
        TRACK.drag(&mut pane, 60 - 12);
        drawn(&mut bar, &pane);
        let thumb = TRACK.thumb(&bar.extent.unwrap());
        assert!((thumb.y + thumb.height / 2 - 60).abs() <= 1, "{thumb:?}");
    }

    #[test]
    fn a_drag_works_while_output_goes_on() {
        let (mut pane, mut sink) = pane(200);
        lines(&mut *sink, 0..1000);
        let mut bar = Bar::new();
        drawn(&mut bar, &pane);
        for y in [150, 100, 50, 20, 100] {
            lines(&mut *sink, 0..150);
            TRACK.drag(&mut pane, y);
            let above = pane.with(|t| pane.first_line(t) - t.grid().numbers().start) as i32;
            let wanted = (y - 10) * 200 / (200 - 24);
            assert!((above - wanted).abs() <= 1, "{y}: {above} rows above and not {wanted}");
        }
    }

    #[test]
    fn commands_are_marked_where_they_began_and_those_that_failed_apart() {
        let theme = Theme::built_in();
        let (muted, danger) = (theme.chrome.text_muted, theme.chrome.danger);
        let (mut pane, mut sink) = pane(1000);
        let mut bar = Bar::new();
        for code in [0, 1, 0] {
            command(&mut *sink, 38, code);
        }
        // Rows are 0, 40 and 80 of 121, on 200 pixels.
        let quads = drawn(&mut bar, &pane);
        let all = pane.with(|t| Extent::of(&pane, t)).unwrap().all as i32;
        let at = |row: i32| 10 + row * 200 / all;
        let near = |found: Vec<(i16, u16)>, rows: &[i32]| assert!(found.len() == rows.len() && found.iter().zip(rows).all(|(f, r)| (f.0 as i32 - at(*r)).abs() <= 2 && f.1 == 2), "{found:?} {all}");
        near(of(&quads, muted), &[0, 39, 78]);
        near(of(&quads, danger), &[39]);
        // One that is still running fails later, when its beginning is long in the scrollback.
        sink.output(b"\x1b]133;A\x07$ \x1b]133;B\x07run\r\n\x1b]133;C\x07");
        lines(&mut *sink, 0..40);
        assert_eq!(of(&drawn(&mut bar, &pane), danger).len(), 1);
        sink.output(b"\x1b]133;D;3\x07");
        assert_eq!(of(&drawn(&mut bar, &pane), danger).len(), 2);
        // A press on a mark goes to that command and not somewhere near it.
        let failed = bar.commands.all.iter().find(|c| c.1).unwrap().0;
        let y = of(&bar.quads, danger)[0].0 as i32;
        assert_eq!((bar.press(&pane, &TRACK, y), bar.press(&pane, &TRACK, y - 2)), (Some(Press::Command(failed)), Some(Press::Command(failed))));
        assert!(matches!(bar.press(&pane, &TRACK, y + 20), Some(Press::Track(_))));
        // Those that are gone from the scrollback are gone from the bar.
        lines(&mut *sink, 0..2000);
        assert!(of(&drawn(&mut bar, &pane), muted).is_empty() && bar.commands.all.is_empty());
        pane.scroll(0);
    }

    /// Whatever happens to the lines, it knows the same as one that begins anew.
    #[test]
    fn what_is_known_of_commands_stays_right() {
        let (mut pane, mut sink) = pane(300);
        let mut bar = Bar::new();
        let mut check = |pane: &Pane, what: &str| pane.with(|t| {
            // With no time to spare it still gets there, a step at a time.
            while bar.commands.work(t.grid(), Instant::now()) {}
            let mut fresh = Commands::default();
            while fresh.work(t.grid(), Instant::now() + OFTEN) {}
            let all = |c: &Commands| c.on(0..u64::MAX).collect::<Vec<_>>();
            assert_eq!(all(&bar.commands), all(&fresh), "{what}");
        });
        for n in 0..100 {
            command(&mut *sink, n % 7, (n % 3) as i32);
            if n % 5 == 0 {
                check(&pane, "output");
            }
        }
        for (rows, columns) in [(30, 20), (5, 20), (5, 3), (12, 40)] {
            pane.resize(ori_pty::Size { rows, columns, ..SIZE }, (10, 20)).unwrap();
            check(&pane, "another size");
            command(&mut *sink, 3, 1);
            check(&pane, "output after that");
        }
        sink.output(b"\x1b[H\x1b[2J");
        check(&pane, "a cleared screen");
        sink.output(b"\x1b[3J");
        check(&pane, "a cleared scrollback");
        command(&mut *sink, 50, 0);
        check(&pane, "output after all");
    }

    #[test]
    fn what_was_found_is_marked_and_a_press_on_it_goes_there() {
        let theme = Theme::built_in();
        let (mut pane, mut sink) = pane(5000);
        lines(&mut *sink, 0..1000);
        sink.output(b"needle\r\n");
        lines(&mut *sink, 0..1000);
        pane.start_finding(Wanted { text: "needle".into(), ..Wanted::default() }, Case::Smart);
        let look = crate::pane::Look { focused: true, preedit: "", blink: true, contrast: 1.0 };
        while pane.finding.as_ref().is_some_and(|f| f.wants()) || first(&pane) > 1000 {
            pane.copy(look, Instant::now());
        }
        pane.show(None);
        let mut bar = Bar::new();
        let quads = drawn(&mut bar, &pane);
        let here = of(&quads, theme.chrome.text);
        assert_eq!(here.len(), 1);
        assert_eq!(of(&quads, theme.chrome.accent), here, "the one they are at is among them");
        assert!((here[0].0 as i32 - 110).abs() <= 1, "{here:?}");
        let Some(Press::Found(rows)) = bar.press(&pane, &TRACK, here[0].0 as i32) else { panic!("it is not where it shows") };
        assert!(rows.contains(&1000));
        pane.finding.as_mut().unwrap().go(rows);
        pane.copy(look, Instant::now());
        let shown = first(&pane);
        assert!((shown..shown + 10).contains(&1000), "{shown}");
    }

    #[test]
    fn a_fold_is_one_row_of_it() {
        let (mut pane, mut sink) = pane(1000);
        command(&mut *sink, 400, 0);
        command(&mut *sink, 20, 0);
        let whole = pane.with(|t| Extent::of(&pane, t)).unwrap();
        pane.fold(&[1], true);
        let folded = pane.with(|t| Extent::of(&pane, t)).unwrap();
        assert_eq!(whole.all - folded.all, 399);
        let mut bar = Bar::new();
        drawn(&mut bar, &pane);
        TRACK.drag(&mut pane, 10);
        assert_eq!(first(&pane), 0);
        let marks = of(&bar.quads, Theme::built_in().chrome.text_muted);
        assert_eq!(marks.len(), 2, "{marks:?}");
    }

    #[test]
    fn a_flood_changes_it_seldom_and_what_the_person_does_at_once() {
        let theme = Theme::built_in();
        let (mut pane, mut sink) = pane(100_000);
        lines(&mut *sink, 0..100);
        pane.scroll(-20);
        let (mut bar, now) = (Bar::new(), Instant::now());
        assert!(bar.update(&pane, TRACK, false, &theme.chrome, now).0);
        assert_eq!(bar.update(&pane, TRACK, false, &theme.chrome, now), (false, None), "nothing wakes for it");
        lines(&mut *sink, 0..100);
        assert_eq!(bar.update(&pane, TRACK, false, &theme.chrome, now + OFTEN / 2), (false, Some(now + OFTEN)));
        assert_eq!(bar.update(&pane, TRACK, false, &theme.chrome, now + OFTEN), (true, None));
        assert!(bar.update(&pane, TRACK, true, &theme.chrome, now + OFTEN).0, "the pointer came");
        pane.scroll(-50);
        assert!(bar.update(&pane, TRACK, true, &theme.chrome, now + OFTEN).0);
        // Nor does it cost more when the view follows the output, or is at the oldest line
        // while those go.
        for (kept, line) in [(100_000, None), (50, Some(0))] {
            let (mut pane, mut sink) = self::pane(kept);
            lines(&mut *sink, 0..200);
            pane.show(line);
            let mut bar = Bar::new();
            bar.update(&pane, TRACK, false, &theme.chrome, now);
            let before = first(&pane);
            lines(&mut *sink, 0..100);
            assert_ne!(first(&pane), before);
            assert_eq!(bar.update(&pane, TRACK, false, &theme.chrome, now + OFTEN / 2), (false, Some(now + OFTEN)));
        }
        // However much there is, it is made of few pieces.
        (0..3000).for_each(|n| command(&mut *sink, 1, n % 2));
        assert!(drawn(&mut bar, &pane).len() < 250);
    }
}
