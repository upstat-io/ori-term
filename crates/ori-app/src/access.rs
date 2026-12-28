//! What screen readers, magnifiers and dictation programs are told of a window.
//! Nothing here costs anything until one of them asks.

use crate::app::{App, Signal};
use crate::chrome::{self, Area, News, Notice};
use crate::commands::Handler;
use crate::flags;
use crate::overlay::Overlay;
use crate::finding::Finding;
use crate::picker::Picker;
use crate::screen::{Screen, Spot};
use crate::themes::live::Making;
use crate::system::Adapter;
use crate::views::{self, Shown};
use crate::window::Scene;
use accesskit::{Action, ActionData, Affine, ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler};
use accesskit::{Live, Node, NodeId, Rect, Role, TextPosition, TextSelection, TreeId, TreeInfo, TreeUpdate};
use ori_core::{Registry, Values};
use ori_mux::{PaneId, TabId, WindowId};
use ori_render::quad;
use ori_ui::Field;
use ori_vt::Terminal;
use ori_vt::cell::{Flags, Row};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};

/// Lines above the screen that are told too, so that what was printed can be
/// gone through. A reader compares the whole text at every change.
const PAST: u64 = 100;
/// Readers fall behind, and some never recover, if they are told of every frame.
const PAUSE: Duration = Duration::from_millis(100);
/// Text runs count words in bytes.
const RUN: usize = 255;

#[derive(Debug)]
pub enum Word {
    Wanted,
    Unwanted,
    Asked(ActionRequest),
}

/// Called on whatever thread the system likes.
#[derive(Clone)]
struct Relay {
    window: WindowId,
    proxy: EventLoopProxy<Signal>,
    /// Set while the system holds what it knows of the window, so before it is told again.
    knows_nothing: Arc<AtomicBool>,
}

impl Relay {
    fn say(&self, word: Word) {
        // The loop is gone only when the app is ending.
        let _ = self.proxy.send_event(Signal::Access(self.window, word));
    }
}

impl ActivationHandler for Relay {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.knows_nothing.store(true, Ordering::Release);
        self.say(Word::Wanted);
        None
    }
}

impl ActionHandler for Relay {
    fn do_action(&mut self, request: ActionRequest) {
        self.say(Word::Asked(request));
    }
}

impl DeactivationHandler for Relay {
    fn deactivate_accessibility(&mut self) {
        self.say(Word::Unwanted);
    }
}

pub struct Access {
    adapter: Adapter,
    wanted: bool,
    told: Option<Instant>,
    /// The first line that was told of each pane. It stays while more is printed,
    /// so that only what is new is new to the reader.
    from: HashMap<PaneId, u64>,
    lines: Lines,
    knows_nothing: Arc<AtomicBool>,
}

/// The lines that were told last, by the first node of each, with the number of its nodes.
/// The system still has them, so those that look the same are not made again.
type Lines = HashMap<NodeId, (Look, usize)>;

/// All that what is told of a line depends on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    stamp: u64,
    /// The column of the cursor, if it is there.
    cursor: Option<usize>,
    /// Rows from the first line there ever was.
    down: i64,
    last: bool,
    left: i32,
    cell: (i32, i32),
    columns: usize,
}

impl Access {
    pub fn new(event_loop: &ActiveEventLoop, window: &winit::window::Window, id: WindowId, proxy: EventLoopProxy<Signal>) -> Self {
        let knows_nothing = Arc::new(AtomicBool::new(false));
        let relay = Relay { window: id, proxy, knows_nothing: knows_nothing.clone() };
        Self { adapter: Adapter::new(event_loop, window, relay), wanted: false, told: None, from: HashMap::new(), lines: Lines::new(), knows_nothing }
    }

    pub fn focus(&mut self, focused: bool) {
        self.adapter.focus(focused);
    }

    pub fn event(&mut self, window: &winit::window::Window, event: &winit::event::WindowEvent) {
        self.adapter.event(window, event);
    }

    pub fn wanted(&self) -> bool {
        self.wanted
    }

    /// When the next change may be told, if that is not now.
    pub fn waits(&self, now: Instant) -> Option<Instant> {
        self.told.map(|t| t + PAUSE).filter(|t| *t > now)
    }

    pub fn tell(&mut self, sight: &Sight, scene: &Scene, now: Instant) {
        self.told = Some(now);
        self.from.retain(|id, _| sight.panes.iter().any(|p| p.0 == *id));
        let mut from = HashMap::new();
        let mut kept = HashMap::new();
        for (id, content) in &sight.panes {
            let Some(console) = scene.consoles.get(content) else { continue };
            console.pane.with(|t| {
                let start = first(t);
                if t.is_alternate() {
                    // The shell's own start is kept for when it is back.
                    from.insert(*id, start);
                    return;
                }
                let grid = t.grid();
                // Beyond that nobody could follow.
                let least = end(t).saturating_sub(2 * PAST + grid.size().rows as u64).max(grid.numbers().start);
                let own = self.from.entry(*id).or_insert(start);
                *own = (*own).max(least).min(grid.number(0));
                from.insert(*id, *own);
                if start.saturating_sub(*own) > PAST / 2 {
                    *own = start;
                }
                kept.insert(*id, *own);
            });
        }
        self.update(sight, scene, &from);
        // Old lines go in a step of their own, or all that stays would seem new.
        if kept.iter().any(|(id, own)| from.insert(*id, *own) != Some(*own)) {
            self.update(sight, scene, &from);
        }
    }

    fn update(&mut self, sight: &Sight, scene: &Scene, from: &HashMap<PaneId, u64>) {
        let (lines, knows_nothing) = (&mut self.lines, &self.knows_nothing);
        self.adapter.update(|| {
            // Asked in here, as nobody begins or ends listening meanwhile. A line left out
            // that the system has not got would end the app.
            if knows_nothing.swap(false, Ordering::Acquire) {
                lines.clear();
            }
            tree(sight, scene, from, lines)
        });
    }
}

/// What is told of a window beside what its panes show.
pub struct Sight<'a> {
    pub title: String,
    pub tabs: Vec<(TabId, String, bool)>,
    pub panes: Vec<(PaneId, ori_mux::ContentId)>,
    pub focused: PaneId,
    pub areas: Vec<(Area, quad::Rect)>,
    pub size: (u32, u32),
    pub picker: Option<&'a Picker>,
    pub finding: Option<&'a Finding>,
    pub screen: Option<&'a Screen>,
    pub theme: Option<&'a Making>,
    pub views: Vec<&'a Shown>,
    pub registry: &'a Registry<Handler>,
}

/// The kinds of nodes, in the highest byte of their numbers.
const WINDOW: u8 = 0;
const TABS: u8 = 1;
const TAB: u8 = 2;
const BUTTON: u8 = 3;
const PANE: u8 = 4;
const LINE: u8 = 5;
const PICKER: u8 = 6;
const FIELD: u8 = 7;
const FIELD_TEXT: u8 = 8;
const LIST: u8 = 9;
const ROW: u8 = 10;
const SCREEN: u8 = 11;
const SPOT: u8 = 12;
const VIEW: u8 = 13;
const PIECE: u8 = 14;
const FOUND: u8 = 15;
const SIGNS: u8 = 16;
const THEME: u8 = 17;
const COLOR: u8 = 18;
const GROUP: u8 = 19;

fn id(kind: u8, of: u64) -> NodeId {
    NodeId((kind as u64) << 56 | of & ((1 << 56) - 1))
}

/// Lines keep their numbers while they scroll. Those that repeat, after very
/// many lines, are never told together.
fn line_id(pane: PaneId, alternate: bool, line: u64, part: usize) -> NodeId {
    id(LINE, (pane.0 & 0xff_ffff) << 32 | (alternate as u64) << 31 | (line & 0x3ff_ffff) << 5 | part as u64 & 0x1f)
}

fn rect(r: quad::Rect) -> Rect {
    Rect { x0: r.x as f64, y0: r.y as f64, x1: (r.x + r.width) as f64, y1: (r.y + r.height) as f64 }
}

/// The first line to tell of when nothing was told yet.
fn first(t: &Terminal) -> u64 {
    let grid = t.grid();
    if t.is_alternate() { grid.number(0) } else { grid.number(0).saturating_sub(PAST).max(grid.numbers().start) }
}

/// The line after the last that has text or the cursor.
fn end(t: &Terminal) -> u64 {
    let grid = t.grid();
    let last = (t.cursor().row..grid.size().rows).rev().find(|r| grid.row(*r).used() > 0);
    grid.number(last.unwrap_or(t.cursor().row)) + 1
}

/// The characters of a line, each with its column. It ends with its text, or at
/// the cursor: blanks that were typed are there too.
fn characters(row: &Row, cursor: Option<usize>) -> Vec<(String, usize)> {
    let end = if row.wrapped { row.len() } else { row.used().max(cursor.unwrap_or(0)) };
    let shown = |column: &usize| {
        let flags = row.cells()[*column].flags;
        !flags.has(Flags::SPACER) && !flags.has(Flags::WRAP_SPACER)
    };
    let text = |column: usize| match row.extra(column).and_then(|e| e.cluster.as_deref()) {
        Some(cluster) if cluster.len() <= u8::MAX as usize => cluster.to_string(),
        _ => row.cells()[column].ch.to_string(),
    };
    // What large letters leave no room for is not there to be read.
    (0..end.min(row.size().columns(row.len()))).filter(shown).map(|c| (text(c), c)).collect()
}

/// Words begin after blanks.
fn words(characters: &[(String, usize)]) -> Vec<u8> {
    let blank = |i: usize| characters[i].0.trim().is_empty();
    (0..characters.len()).filter(|&i| !blank(i) && (i == 0 || blank(i - 1))).map(|i| i as u8).collect()
}

/// One pane and those of its lines that are not known as they are. What is known by now goes into `lines`.
fn pane(nodes: &mut Vec<(NodeId, Node)>, of: PaneId, console: &crate::console::Console, from: u64, known: &Lines, lines: &mut Lines) {
    let (cells, (left, top)) = (console.site.cells, console.site.origin());
    let mut node = Node::new(Role::Terminal);
    node.set_label(console.title());
    let area = console.site.area;
    node.add_action(Action::Focus);
    node.add_action(Action::ReplaceSelectedText);
    console.pane.with(|t| {
        let (grid, cursor, view) = (t.grid(), t.cursor(), console.pane.first_line(t));
        // Lines have their places below the first there ever was, and the pane says how far all
        // of them have moved. So one that scrolls stays as it was told.
        let moved = (top - console.shift()) as f64 - console.pane.folds(t).rows(0, view) as f64 * cells.height as f64;
        node.set_transform(Affine::translate((0.0, moved)));
        let above = area.y as f64 - moved;
        node.set_bounds(Rect { x0: area.x as f64, y0: above, x1: area.x as f64 + area.width as f64, y1: above + area.height as f64 });
        // Where keys select, their caret is what one follows.
        let (at, column) = console.pane.caret.map_or((grid.number(cursor.row), cursor.column), |c| (c.at.line, c.at.column));
        let end = end(t);
        for number in from..end {
            // What is put away is told by the row that stands for it.
            let folds = console.pane.folds(t);
            if folds.shown(number) != number {
                continue;
            }
            let fold = folds.at(number);
            let here = (number == at).then_some(column);
            let (whole, down) = (line_id(of, t.is_alternate(), number, 0), folds.rows(0, number));
            // What stands for a fold is no line of the grid, and the caret needs the letters.
            let stamp = grid.stamp(number).filter(|_| fold.is_none());
            let look = stamp.map(|stamp| Look { stamp, cursor: here, down, last: number + 1 == end, left, cell: (cells.width, cells.height), columns: grid.size().columns });
            if let (None, Some(told)) = (here, known.get(&whole).filter(|told| Some(told.0) == look)) {
                lines.insert(whole, *told);
                (0..told.1).for_each(|part| node.push_child(line_id(of, t.is_alternate(), number, part)));
                continue;
            }
            let summary = fold.map(|f| std::borrow::Cow::Owned(ori_render::screen::summary(f, grid.size().columns)));
            let Some(row) = summary.or_else(|| grid.line(number)) else { continue };
            let (mut line, width) = (characters(&row, here), cells.large(row.size()).width);
            // Where the cursor is, or the last before it if it is past the end.
            let caret = here.map(|column| line.iter().position(|c| c.1 >= column).unwrap_or(line.len()));
            if !row.wrapped && number + 1 < end {
                line.push(("\n".into(), line.last().map_or(0, |c| c.1 + 1)));
            }
            let y = down as f64 * cells.height as f64;
            let parts = line.len().div_ceil(RUN).max(1);
            if let Some(look) = look {
                lines.insert(whole, (look, parts));
            }
            for part in 0..parts {
                let run = &line[(part * RUN).min(line.len())..((part + 1) * RUN).min(line.len())];
                let start = run.first().map_or(0, |c| c.1);
                let past = line.get((part + 1) * RUN).map_or(run.last().map_or(start, |c| c.1 + 1), |c| c.1);
                let mut text = Node::new(Role::TextRun);
                let x = |column: usize| (left + column as i32 * width) as f64;
                text.set_bounds(Rect { x0: x(start), y0: y, x1: x(past), y1: y + cells.height as f64 });
                text.set_value(run.iter().map(|c| c.0.as_str()).collect::<String>());
                text.set_character_lengths(run.iter().map(|c| c.0.len() as u8).collect::<Vec<_>>());
                text.set_character_positions(run.iter().map(|c| ((c.1 - start) as i32 * width) as f32).collect::<Vec<_>>());
                let after = run.iter().skip(1).map(|c| c.1).chain([past]);
                text.set_character_widths(run.iter().zip(after).map(|(c, next)| (next.saturating_sub(c.1) as i32 * width) as f32).collect::<Vec<_>>());
                text.set_word_starts(words(run));
                if part > 0 {
                    text.set_previous_on_line(line_id(of, t.is_alternate(), number, part - 1));
                }
                if part + 1 < parts {
                    text.set_next_on_line(line_id(of, t.is_alternate(), number, part + 1));
                }
                let run = line_id(of, t.is_alternate(), number, part);
                node.push_child(run);
                nodes.push((run, text));
            }
            if let Some(caret) = caret {
                let part = (caret / RUN).min(parts - 1);
                let position = TextPosition { node: line_id(of, t.is_alternate(), number, part), character_index: caret - part * RUN };
                node.set_text_selection(TextSelection { anchor: position, focus: position });
            }
        }
    });
    nodes.push((id(PANE, of.0), node));
}

/// A line that is typed into.
fn field(nodes: &mut Vec<(NodeId, Node)>, field: &Field, label: &str, bounds: Option<Rect>) -> Node {
    // Of what is longer, the end counts.
    let all: Vec<_> = field.text().grapheme_indices(true).filter(|g| g.1.len() <= u8::MAX as usize).collect();
    let shown = &all[all.len().saturating_sub(RUN)..];
    let at = |byte: usize| TextPosition { node: id(FIELD_TEXT, 0), character_index: shown.iter().position(|g| g.0 >= byte).unwrap_or(shown.len()) };
    let mut text = Node::new(Role::TextRun);
    text.set_value(shown.iter().map(|g| g.1).collect::<String>());
    text.set_character_lengths(shown.iter().map(|g| g.1.len() as u8).collect::<Vec<_>>());
    text.set_word_starts(words(&shown.iter().map(|g| (g.1.to_string(), 0)).collect::<Vec<_>>()));
    let mut node = Node::new(Role::SearchInput);
    node.set_label(label);
    let (selection, cursor) = (field.selection(), field.cursor());
    let anchor = if cursor == selection.start { selection.end } else { selection.start };
    node.set_text_selection(TextSelection { anchor: at(anchor), focus: at(cursor) });
    node.set_children(vec![id(FIELD_TEXT, 0)]);
    node.add_action(Action::ReplaceSelectedText);
    if let Some(bounds) = bounds {
        text.set_bounds(bounds);
        node.set_bounds(bounds);
    }
    nodes.push((id(FIELD_TEXT, 0), text));
    node
}

fn picker(nodes: &mut Vec<(NodeId, Node)>, picker: &Picker, areas: &[(Area, quad::Rect)]) {
    let place = |area: Area| areas.iter().find(|a| a.0 == area).map(|a| rect(a.1));
    let mut list = Node::new(Role::ListBox);
    list.set_size_of_set(picker.count());
    let mut selected = None;
    for (row, item, chosen) in picker.shown() {
        let mut node = Node::new(Role::ListBoxOption);
        node.set_label(item.title.as_str());
        let more: Vec<_> = [item.detail.as_str(), item.keys.as_str()].into_iter().filter(|t| !t.is_empty()).collect();
        node.set_description(more.join(", "));
        node.set_position_in_set(row);
        node.set_selected(chosen);
        node.add_action(Action::Click);
        place(Area::Row(row)).into_iter().for_each(|r| node.set_bounds(r));
        selected = selected.or(chosen.then_some(id(ROW, row as u64)));
        list.push_child(id(ROW, row as u64));
        nodes.push((id(ROW, row as u64), node));
    }
    let whole = place(Area::Panel);
    let mut input = field(nodes, &picker.line(), &picker.hint, whole);
    input.set_controls(vec![id(LIST, 0)]);
    selected.into_iter().for_each(|row| input.set_active_descendant(row));
    let mut dialog = Node::new(Role::Dialog);
    dialog.set_label(picker.hint.as_str());
    dialog.set_description(picker.told());
    dialog.set_children(vec![id(FIELD, 0), id(LIST, 0)]);
    whole.into_iter().for_each(|r| dialog.set_bounds(r));
    nodes.extend([(id(FIELD, 0), input), (id(LIST, 0), list), (id(PICKER, 0), dialog)]);
}

/// The settings screen. Gives which of its nodes has the keyboard.
fn settings(nodes: &mut Vec<(NodeId, Node)>, screen: &Screen, areas: &[(Area, quad::Rect)], typed: bool) -> NodeId {
    let mut dialog = Node::new(Role::Dialog);
    dialog.set_label("Settings");
    let mut focus = id(SCREEN, 0);
    for (n, (spot, name, more, on)) in screen.told().into_iter().enumerate() {
        let place = areas.iter().find(|a| a.0 == Area::Setting(spot)).map(|a| rect(a.1));
        let (number, focused) = (id(SPOT, n as u64), screen.focus() == spot);
        // The line that is typed into is told like any other.
        let mut node = if focused && typed && screen.types() {
            field(nodes, screen.field(), &name, place)
        } else {
            let mut node = Node::new(match spot {
                Spot::Page(_) | Spot::Half(_) => Role::Tab,
                Spot::Option(..) => Role::RadioButton,
                _ if on.is_some() => Role::Switch,
                _ => Role::Button,
            });
            node.set_label(name);
            node
        };
        node.set_description(more);
        match (on, spot) {
            (Some(on), Spot::Page(_) | Spot::Half(_)) => node.set_selected(on),
            (Some(on), _) => node.set_toggled(on.into()),
            _ => {}
        }
        node.add_action(Action::Click);
        place.into_iter().for_each(|r| node.set_bounds(r));
        if focused {
            focus = number;
        }
        dialog.push_child(number);
        nodes.push((number, node));
    }
    areas.iter().find(|a| a.0 == Area::Panel).into_iter().for_each(|a| dialog.set_bounds(rect(a.1)));
    nodes.push((id(SCREEN, 0), dialog));
    focus
}

/// The panel of a theme that is being made. Gives which of its nodes has the keyboard.
fn theme(nodes: &mut Vec<(NodeId, Node)>, making: &Making, areas: &[(Area, quad::Rect)]) -> NodeId {
    let mut dialog = Node::new(Role::Dialog);
    dialog.set_label("Theme");
    let mut focus = id(THEME, 0);
    for (n, told) in making.told().into_iter().enumerate() {
        let place = areas.iter().find(|a| a.0 == Area::Theme(told.spot)).map(|a| rect(a.1));
        let (number, focused) = (id(COLOR, n as u64), making.at == told.spot);
        let mut node = if focused && making.types() { field(nodes, making.field(), &told.name, place) } else { Node::new(told.role) };
        node.set_label(told.name);
        node.set_description(told.more);
        if let Some(on) = told.on {
            node.set_toggled(on.into());
        }
        node.add_action(Action::Click);
        place.into_iter().for_each(|r| node.set_bounds(r));
        if focused {
            focus = number;
        }
        dialog.push_child(number);
        nodes.push((number, node));
    }
    nodes.push((id(THEME, 0), dialog));
    focus
}

/// What runs a command where it is clicked, with that, and which notice it is if it is one.
fn buttons(areas: &[(Area, quad::Rect)]) -> impl Iterator<Item = (&'static str, Option<Notice>, quad::Rect)> {
    areas.iter().filter_map(|(area, r)| match area {
        Area::Button(command) => Some((*command, None, *r)),
        Area::Notice(notice) => Some((notice.leads(), Some(*notice), *r)),
        _ => None,
    })
}

/// One that shows words is called by them, as whoever sees it would call it, and what a click
/// does is told beside that. A drawing is called by what it does.
fn button(title: &str, says: Option<&str>) -> Node {
    let mut node = Node::new(Role::Button);
    node.set_label(says.unwrap_or(title));
    if says.is_some_and(|says| says != title) {
        node.set_description(title);
    }
    node.add_action(Action::Click);
    node
}

/// Words that are read out whenever they change, as nothing else tells of them.
fn said(words: String) -> Node {
    let mut node = Node::new(Role::Status);
    node.set_live(Live::Polite);
    node.set_label(words);
    node
}

/// What the bars say for the person to answer.
fn notices(scene: &Scene) -> Vec<(Notice, String)> {
    let problem = scene.problem.clone().map(|p| (Notice::Problem, p));
    let signs = scene.signs.iter().map(|s| (Notice::Sign(s.leads), s.says.clone()));
    let together = Some(scene.together.len()).filter(|n| *n > 0).map(|n| (Notice::Together, chrome::together(n)));
    let mode = scene.mode.map(|m| (Notice::Mode, m.to_string()));
    problem.into_iter().chain(signs).chain(together).chain(mode).collect()
}

fn tree(sight: &Sight, scene: &Scene, from: &HashMap<PaneId, u64>, lines: &mut Lines) -> TreeUpdate {
    let mut nodes = Vec::new();
    // Only what is told now stays known: the system lets go of the rest.
    let known = std::mem::take(lines);
    let mut root = Node::new(Role::Window);
    root.set_label(sight.title.as_str());
    root.set_bounds(Rect { x0: 0.0, y0: 0.0, x1: sight.size.0 as f64, y1: sight.size.1 as f64 });
    let mut tabs = Node::new(Role::TabList);
    tabs.set_size_of_set(sight.tabs.len());
    let chosen = |tab| scene.session.windows().iter().any(|w| w.is_chosen(tab));
    if sight.tabs.iter().any(|t| chosen(t.0)) {
        tabs.set_multiselectable();
    }
    for (position, (tab, title, active)) in sight.tabs.iter().enumerate() {
        let mut node = Node::new(Role::Tab);
        node.set_label(title.as_str());
        let panes = scene.session.tab(*tab).map(ori_mux::Tab::panes).unwrap_or_default();
        let flags = flags::shown(panes.iter().filter_map(|p| scene.consoles.get(&p.content))).into_iter().map(views::Preview::words);
        let news = scene.session.tab(*tab).and_then(|t| News::of(t, scene.consoles)).map(|n| n.words().to_string());
        let more: Vec<_> = chrome::together_in(scene.session.tab(*tab).into_iter(), scene.together).into_iter().chain(news).chain(flags).collect();
        if !more.is_empty() {
            node.set_description(more.join(", "));
        }
        node.set_selected(*active || chosen(*tab));
        node.set_position_in_set(position);
        node.add_action(Action::Click);
        // Those the bar has no room for have no place.
        if let Some((_, r)) = sight.areas.iter().find(|a| a.0 == Area::Tab(*tab)) {
            node.set_bounds(rect(*r));
        }
        tabs.push_child(id(TAB, tab.0));
        nodes.push((id(TAB, tab.0), node));
    }
    root.push_child(id(TABS, 0));
    nodes.push((id(TABS, 0), tabs));
    for (area, r) in &sight.areas {
        let Area::Group(group) = *area else { continue };
        let Some((window, group)) = scene.session.home_of(group).and_then(|w| Some((w, w.group(group)?))) else { continue };
        let mut node = button(chrome::groups::called(group.name()), None);
        node.set_expanded(!group.is_folded());
        let hidden: Vec<_> = window.members(group.id()).iter().filter(|t| !window.shows(t)).collect();
        if !hidden.is_empty() {
            let news = hidden.iter().filter_map(|t| News::of(t, scene.consoles)).max();
            let told = [chrome::hidden(hidden.len(), news)].into_iter().chain(chrome::together_in(hidden.into_iter(), scene.together));
            node.set_description(told.collect::<Vec<_>>().join(", "));
        }
        node.set_bounds(rect(*r));
        root.push_child(id(GROUP, group.id().0));
        nodes.push((id(GROUP, group.id().0), node));
    }
    let notices = notices(scene);
    for (number, (command, notice, r)) in buttons(&sight.areas).enumerate() {
        let says = notices.iter().find(|n| Some(n.0) == notice).map(|n| n.1.as_str());
        let mut node = button(sight.registry.command(command).map_or(command, |c| c.title.as_str()), says);
        if command == "tab.list" {
            let hidden: Vec<_> = sight.tabs.iter().filter(|t| !sight.areas.iter().any(|a| a.0 == Area::Tab(t.0))).filter_map(|t| scene.session.tab(t.0)).collect();
            let news = hidden.iter().filter_map(|t| News::of(t, scene.consoles)).max();
            let told = [chrome::hidden(hidden.len(), news)].into_iter().chain(chrome::together_in(hidden.into_iter(), scene.together));
            node.set_description(told.collect::<Vec<_>>().join(", "));
        }
        node.set_bounds(rect(r));
        root.push_child(id(BUTTON, number as u64));
        nodes.push((id(BUTTON, number as u64), node));
    }
    for shown in &sight.views {
        let (words, clicks) = shown.told();
        let mut group = Node::new(Role::Group);
        group.set_label(words);
        let place = |area| sight.areas.iter().find(|a| a.0 == area).map(|a| rect(a.1));
        place(Area::Side(shown.number)).into_iter().for_each(|r| group.set_bounds(r));
        for (piece, words) in clicks {
            let number = id(PIECE, (shown.number as u64) << 16 | piece as u64);
            let mut node = Node::new(Role::Button);
            node.set_label(words);
            node.add_action(Action::Click);
            place(Area::Piece(shown.number, piece)).into_iter().for_each(|r| node.set_bounds(r));
            group.push_child(number);
            nodes.push((number, node));
        }
        root.push_child(id(VIEW, shown.number as u64));
        nodes.push((id(VIEW, shown.number as u64), group));
    }
    if !notices.is_empty() {
        root.push_child(id(SIGNS, 0));
        nodes.push((id(SIGNS, 0), said(notices.into_iter().map(|n| n.1).collect::<Vec<_>>().join(", "))));
    }
    let mut focus = id(WINDOW, 0);
    for (of, content) in &sight.panes {
        let Some(console) = scene.consoles.get(content) else { continue };
        pane(&mut nodes, *of, console, from.get(of).copied().unwrap_or_default(), &known, lines);
        root.push_child(id(PANE, of.0));
        if *of == sight.focused {
            focus = id(PANE, of.0);
        }
    }
    if let Some(finding) = sight.finding.filter(|_| sight.picker.is_none() && sight.screen.is_none()) {
        let place = sight.areas.iter().find(|a| a.0 == Area::Button("find.open")).map(|a| rect(a.1));
        let line = field(&mut nodes, &finding.field, "Search pane", place);
        nodes.extend([(id(FIELD, 0), line), (id(FOUND, 0), said(finding.told().0))]);
        [FIELD, FOUND].into_iter().for_each(|n| root.push_child(id(n, 0)));
        if finding.typing {
            focus = id(FIELD, 0);
        }
    }
    if let Some(screen) = sight.screen {
        focus = settings(&mut nodes, screen, &sight.areas, sight.picker.is_none());
        root.push_child(id(SCREEN, 0));
    }
    if let Some(making) = sight.theme {
        focus = theme(&mut nodes, making, &sight.areas);
        root.push_child(id(THEME, 0));
    }
    if let Some(open) = sight.picker {
        picker(&mut nodes, open, &sight.areas);
        root.push_child(id(PICKER, 0));
        focus = id(FIELD, 0);
    }
    nodes.push((id(WINDOW, 0), root));
    let tree = TreeInfo { root: id(WINDOW, 0), toolkit_name: Some("ori-term".into()), toolkit_version: Some(env!("CARGO_PKG_VERSION").into()) };
    TreeUpdate { nodes, tree: Some(tree), tree_id: TreeId::ROOT, focus }
}

impl App {
    pub fn accessed(&mut self, event_loop: &ActiveEventLoop, window: WindowId, word: Word) {
        let Some(at) = self.windows.iter().position(|w| w.id == window) else { return };
        match word {
            Word::Wanted | Word::Unwanted => {
                let wanted = matches!(word, Word::Wanted);
                if let Some(access) = &mut self.windows[at].access {
                    (access.wanted, access.told) = (wanted, None);
                    access.from.clear();
                    access.lines = Lines::new();
                }
                self.windows[at].refresh();
            }
            Word::Asked(request) => self.asked(event_loop, at, request),
        }
    }

    /// Does what the person asked for through another program.
    fn asked(&mut self, event_loop: &ActiveEventLoop, at: usize, request: ActionRequest) {
        let (kind, of) = ((request.target_node.0 >> 56) as u8, request.target_node.0 & ((1 << 56) - 1));
        match (kind, request.action, request.data) {
            (TAB, Action::Click, _) => self.command(event_loop, at, "tab.show", Values::from_iter([("tab".to_string(), json!(of))])),
            (GROUP, Action::Click, _) => self.command(event_loop, at, "group.fold", Values::from_iter([("group".to_string(), json!(of))])),
            (BUTTON, Action::Click, _) => {
                let command = buttons(&self.windows[at].areas()).nth(of as usize).map(|b| b.0);
                if let Some(command) = command {
                    self.command(event_loop, at, command, Values::new());
                }
            }
            (PANE, Action::Focus, _) if self.session.focus_pane(PaneId(of)).is_ok() => self.settle(event_loop),
            (PANE, Action::ReplaceSelectedText, Some(ActionData::Value(text))) => {
                // Pasted, so that a line break in it runs nothing by itself.
                if let Some(content) = self.content(PaneId(of)) {
                    self.paste(at, Some(content), &text);
                }
            }
            (FIELD, Action::ReplaceSelectedText, Some(ActionData::Value(text))) => drop(self.type_over(at, &text) || self.type_find(at, &text)),
            (ROW, Action::Click, _) => {
                if let Some(picker) = self.windows[at].overlay.as_mut().and_then(Overlay::picker_mut) {
                    picker.select(of as usize);
                    self.choose(event_loop, at);
                }
            }
            (PIECE, Action::Click, _) => self.click_view(event_loop, at, (of >> 16) as u32, (of & 0xffff) as u32),
            (COLOR, Action::ReplaceSelectedText, Some(ActionData::Value(text))) => drop(self.type_over(at, &text)),
            (COLOR, Action::Click, _) => {
                let spot = self.windows[at].overlay.as_ref().and_then(Overlay::making).and_then(|m| m.told().get(of as usize).map(|t| t.spot));
                spot.into_iter().for_each(|s| self.click_theme(at, s));
            }
            (SPOT, Action::ReplaceSelectedText, Some(ActionData::Value(text))) => drop(self.type_over(at, &text)),
            (SPOT, Action::Click, _) => {
                let spot = self.windows[at].overlay.as_ref().and_then(Overlay::screen).and_then(|s| s.told().get(of as usize).map(|t| t.0));
                spot.into_iter().for_each(|s| self.click_setting(event_loop, at, s));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::grid::Size;

    fn terminal(input: &str) -> Terminal {
        let mut t = Terminal::new(Size { columns: 10, rows: 3 }, 1000);
        t.advance(input.as_bytes());
        t
    }

    fn text(t: &Terminal, row: usize) -> String {
        characters(t.grid().row(row), (t.cursor().row == row).then_some(t.cursor().column)).into_iter().map(|c| c.0).collect()
    }

    #[test]
    fn lines_end_with_their_text_or_at_the_cursor() {
        let t = terminal("ab  \x1b[K\r\n$ x  ");
        assert_eq!((text(&t, 0).trim_end(), text(&t, 1).as_str()), ("ab", "$ x  "));
        assert_eq!(end(&t), t.grid().number(1) + 1);
        let t = terminal("\r\nlow\x1b[H");
        assert_eq!(end(&t), t.grid().number(1) + 1, "text below the cursor counts");
    }

    #[test]
    fn wide_characters_and_clusters_are_one_each() {
        let t = terminal("a漢e\u{301}b");
        let found = characters(t.grid().row(0), None);
        assert_eq!(found, [("a".into(), 0), ("漢".into(), 1), ("e\u{301}".into(), 3), ("b".into(), 4)]);
    }

    #[test]
    fn large_letters_are_told_where_they_are_and_as_far_as_they_show() {
        for (size, wide, shown) in [("#3", 20, "abcde"), ("#4", 20, "abcde"), ("#5", 10, "abcdefghij"), ("#6", 20, "abcde")] {
            let (console, _read) = crate::console::mouse::console(&format!("abcdefghij\x1b{size}"));
            let mut nodes = Vec::new();
            pane(&mut nodes, PaneId(1), &console, 0, &Lines::new(), &mut Lines::new());
            let line = &nodes[0].1;
            assert_eq!((line.value(), line.bounds()), (Some(shown), Some(Rect { x0: 0.0, y0: 0.0, x1: 100.0, y1: 20.0 })), "{size}");
            let place = |n: usize| (n * wide) as f32;
            assert_eq!((line.character_positions(), line.character_widths()), (Some(&*(0..shown.len()).map(place).collect::<Vec<_>>()), Some(&*vec![place(1); shown.len()])));
        }
    }

    /// What a pane is told as, and what is known of it after that.
    fn told(console: &crate::console::Console, known: &Lines) -> (HashMap<NodeId, Node>, Lines) {
        let (mut nodes, mut lines) = (Vec::new(), Lines::new());
        let from = console.pane.with(first);
        pane(&mut nodes, PaneId(1), console, from, known, &mut lines);
        (nodes.into_iter().collect(), lines)
    }

    #[test]
    fn what_is_left_out_is_as_it_would_be_told_now() {
        let (console, _read) = crate::console::mouse::console("one\r\ntwo\r\n");
        let (mut has, mut known) = told(&console, &Lines::new());
        let steps = [
            "three", "\r\n", "\x1b[A\x1b[2C!", "\r\n\r\n\r\n\r\nfour\r\n", "long enough to be wrapped", "\r\x1b[K", "\x1b[2;4r\x1b[4H\n\n\x1b[r", "\x1b[H\x1b[L", "\x1b[4H\x1b#6wide",
            "\x1b[?1049h\x1b[Hfull", "\x1b[H\x1b[M", "\x1b[?1049l", "\x1b[2J", "\r\nmany\r\n\r\n\r\n\r\n\r\nmore", "\x1b[3J", "\x1b[H", "",
        ];
        for step in steps {
            console.pane.tell(|t| t.advance(step.as_bytes()));
            let (new, lines) = told(&console, &known);
            has.extend(new);
            known = lines;
            let (all, _) = told(&console, &Lines::new());
            // The system lets go of what is no longer a child.
            has.retain(|id, _| all.contains_key(id));
            assert_eq!(has, all, "after {step:?}");
        }
    }

    #[test]
    fn a_line_that_only_scrolls_is_not_told_again() {
        let (console, _read) = crate::console::mouse::console(&"some\r\n".repeat(50));
        let (all, known) = told(&console, &Lines::new());
        assert!(all.len() > 50, "{}", all.len());
        console.pane.tell(|t| t.advance(b"new\r\n"));
        let (new, _) = told(&console, &known);
        // The pane, the new line and the one the cursor went to.
        assert_eq!(new.len(), 3);
        assert_eq!(told(&console, &Lines::new()).0[&id(PANE, 1)], new[&id(PANE, 1)]);
    }

    #[test]
    fn a_line_is_where_it_shows() {
        let (console, _read) = crate::console::mouse::console(&"some\r\n".repeat(50));
        let (all, _) = told(&console, &Lines::new());
        let (pane, last) = (&all[&id(PANE, 1)], line_id(PaneId(1), false, console.pane.with(|t| t.grid().number(t.cursor().row)), 0));
        let shown = |node: &Node| pane.transform().unwrap().transform_rect_bbox(node.bounds().unwrap());
        let row = console.pane.with(|t| t.cursor().row) as f64;
        assert_eq!((shown(pane), shown(&all[&last]).y0), (Rect { x0: 0.0, y0: 0.0, x1: 100.0, y1: 100.0 }, row * 20.0));
    }

    #[test]
    fn a_full_screen_program_has_no_past() {
        let mut t = terminal(&"x\r\n".repeat(500));
        assert_eq!(first(&t), t.grid().number(0) - PAST);
        t.advance(b"\x1b[?1049h");
        assert_eq!(first(&t), t.grid().number(0));
    }

    #[test]
    fn words_begin_after_blanks() {
        let line: Vec<_> = "  ls -la x".chars().enumerate().map(|(i, c)| (c.to_string(), i)).collect();
        assert_eq!(words(&line), [2, 5, 9]);
    }

    #[test]
    fn a_button_with_words_is_called_by_them_and_a_drawing_by_what_it_does() {
        let at = quad::Rect { x: 0, y: 0, width: 1, height: 1 };
        // The first is a drawing, and the others lead to the same as it does.
        let areas = [Area::Button("settings.open"), Area::Bar, Area::Notice(Notice::Problem), Area::Notice(Notice::Sign("settings.open"))].map(|a| (a, at));
        let found: Vec<_> = buttons(&areas).map(|b| (b.0, b.1)).collect();
        assert_eq!(found, [("settings.open", None), ("settings.open", Some(Notice::Problem)), ("settings.open", Some(Notice::Sign("settings.open")))]);
        let told = |title, says| { let node = button(title, says); (node.label().map(String::from), node.description().map(String::from)) };
        assert_eq!(told("Open settings", None), (Some("Open settings".into()), None));
        assert_eq!(told("Show version and updates", Some("Turn on automatic updates?")), (Some("Turn on automatic updates?".into()), Some("Show version and updates".into())));
        assert_eq!(told("Same", Some("Same")), (Some("Same".into()), None), "nothing is said twice");
    }

    #[test]
    fn what_is_read_out_is_in_the_label() {
        // Of a status, no system reads the value.
        let node = said("2 of 5".into());
        assert_eq!((node.label(), node.live()), (Some("2 of 5"), Some(Live::Polite)));
    }

    #[test]
    fn numbers_of_nodes_never_meet() {
        let lines = [line_id(PaneId(1), false, 7, 0), line_id(PaneId(1), true, 7, 0), line_id(PaneId(1), false, 7, 1), line_id(PaneId(1), false, 8, 0), line_id(PaneId(2), false, 7, 0), id(PANE, 1), id(TAB, 1)];
        assert_eq!(lines.iter().collect::<std::collections::HashSet<_>>().len(), lines.len());
    }
}
