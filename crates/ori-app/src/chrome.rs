//! What is drawn around the panes, as views made from plain data.

pub use crate::system::{BAR, Buttons};
use crate::buttons::{Button, Controls, Ink, Layer};
use crate::console::Consoles;
use crate::screen::Spot;
use crate::theme::Chrome;
use ori_mux::{ContentId, Side, Tab, TabId};
use ori_render::quad::{Rgba, opaque};
use ori_render::text::Text;
use ori_vt::palette::Rgb;
use ori_ui::{Border, Icon, Length, Sketch, View};
use ori_vt::terminal::{Progress, ProgressState};
use std::collections::BTreeSet;
use std::ops::Range;

pub const STATUS: f64 = 22.0;
pub const LINE: f64 = 2.0;
const TAB: f64 = 200.0;
/// Tabs shrink to this, where a short name can still be read, and then the bar shows only as
/// many as it has room for and how many others there are.
const SMALLEST_TAB: f64 = 80.0;
const COUNT: f64 = 40.0;
/// A narrower one shows its name without the mark before it and without flags.
const ROOMY: f64 = 120.0;
/// What lies free at both ends of a tab, and between its parts.
const ENDS: f64 = 23.0;
const BETWEEN: f64 = 8.0;
/// The cross of a tab, a little smaller than the signs of the buttons beside the tabs, and the
/// room in which a click counts for it.
const CROSS: f64 = 10.0;
const TO_CLOSE: f64 = 24.0;
const ACTION: f64 = 36.0;
const CONTROL: f64 = 46.0;
/// Of a tab that has a colour of its own.
const STRIPE: f64 = 4.0;
/// A tab in a list at the side.
const LISTED: f64 = 30.0;

/// What the pointer can be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    Tab(TabId),
    CloseTab(TabId),
    /// Runs a command.
    Button(&'static str),
    /// Says something, and runs a command.
    Notice(Notice),
    /// The empty part of the bar, by which the window is moved.
    Bar,
    /// A row of what is open over the panes, by its place in the whole list.
    Row(usize),
    /// A place on the settings screen.
    Setting(Spot),
    /// The list of pages beside the settings, where it has none.
    Pages,
    /// A place in the panel of the theme that is being made.
    Theme(crate::themes::live::Spot),
    /// The rest of those.
    Panel,
    /// What can be clicked in something shown around the panes: the number of the
    /// view, and which of its pieces.
    Piece(u32, u32),
    /// A panel beside the panes.
    Side(u32),
}

impl Area {
    pub fn name(self) -> String {
        match self {
            Self::Tab(id) => format!("tab {}", id.0),
            Self::CloseTab(id) => format!("close {}", id.0),
            Self::Button(command) => command.into(),
            Self::Notice(notice) => notice.leads().into(),
            Self::Bar => "bar".into(),
            Self::Row(row) => format!("row {row}"),
            Self::Setting(spot) => crate::screen::name(spot),
            Self::Pages => "pages".into(),
            Self::Theme(spot) => crate::themes::live::name(spot),
            Self::Panel => "panel".into(),
            Self::Piece(view, piece) => format!("view {view} piece {piece}"),
            Self::Side(view) => format!("view {view}"),
        }
    }
}

/// What stands in words in the status bar for a click to answer. Several may lead to the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// One of a part of the app, by the command that it leads to.
    Sign(&'static str),
    Together,
    Mode,
    /// What is wrong with the settings.
    Problem,
}

impl Notice {
    pub fn leads(self) -> &'static str {
        match self {
            Self::Sign(command) => command,
            Self::Together => "pane.broadcast",
            Self::Mode => "keys.leave",
            Self::Problem => "settings.open",
        }
    }
}

pub struct TabLook {
    pub id: TabId,
    pub title: String,
    pub active: bool,
    pub news: bool,
    /// A long command failed there while nobody looked.
    pub failed: bool,
    /// How far a program in it says it is.
    pub progress: Option<Progress>,
    /// The colour that the person or its program gave it.
    pub color: Option<Rgb>,
    pub zoomed: bool,
    /// Words that others put on its panes.
    pub flags: Vec<View<Area>>,
    /// Keys typed elsewhere go to it too.
    pub receives: bool,
    /// The digit of the key that leads to it, if it is to be seen and there is one.
    pub number: Option<usize>,
}

pub struct Look<'a> {
    pub colors: &'a Chrome,
    pub hover: Option<Area>,
    /// The width of the bar, or of the list at the side, in logical pixels.
    pub width: f64,
    pub buttons: Buttons,
    /// Which they are and what they look like, if we draw them.
    pub controls: &'a Controls,
    /// What others show there, with its width.
    pub more: (Vec<View<Area>>, f64),
    /// What `numbered` says.
    pub numbered: [f64; 2],
}

/// The least width of a tab that shows its number, and of one that tells of progress besides.
/// Among many tabs a number helps the most, so it gives way only when a few letters of the
/// name would not fit beside it.
pub fn numbered(scale: f64, text: &mut Text) -> [f64; 2] {
    let mut wide = |view: View<Area>| ori_ui::width(&view, scale, text) + BETWEEN;
    let ink = [0; 4];
    let least = ENDS - BETWEEN + wide(View::text("8 ", 11.0, ink).fixed()) + wide(View::text("abcde", 12.0, ink));
    [least, least + wide(View::text("100%", 11.0, ink))]
}

fn line(width: f64, color: Rgba) -> Option<Border> {
    Some(Border { width, color })
}

/// The page with the active one, of tabs of which so many show at a time. Whole pages keep
/// them in their places while one goes from tab to tab. The last one may be shorter: filled up
/// with tabs of the one before, it would turn when one of those is clicked.
fn page(count: usize, active: usize, most: usize) -> Range<usize> {
    let first = active / most * most;
    first..(first + most).min(count)
}

/// The digit of the key that leads to the tab at this place. The last digit is for the last tab,
/// however many there are, so some before that have none.
pub fn digit(count: usize, index: usize) -> Option<usize> {
    if index < 8 { Some(index + 1) } else { (index + 1 == count).then_some(9) }
}

/// The place that a dragged tab gets on the page after the one that shows, or before it: the
/// last there. Once the pointer moves on into the bar the tab is under it.
pub fn turned(count: usize, shown: &Range<usize>, onwards: bool) -> usize {
    if onwards { (shown.end + shown.len()).min(count) - 1 } else { shown.start.saturating_sub(1) }
}

/// The part of the tabs there is room for, always with the active one, and how wide each is.
fn fitting(count: usize, active: usize, room: f64) -> (Range<usize>, f64) {
    let fits = |room: f64| ((room / SMALLEST_TAB) as usize).clamp(1, count.max(1));
    let room = if fits(room) < count { room - COUNT } else { room };
    let most = fits(room);
    (page(count, active, most), (room / most as f64).floor().clamp(0.0, TAB))
}

/// How many tabs are not in sight, with the mark of news if one of them has some.
fn others(look: &Look, tabs: &[TabLook], shown: &Range<usize>, side: Side) -> Option<View<Area>> {
    let hidden = || tabs[..shown.start].iter().chain(&tabs[shown.end..]);
    let count = hidden().count();
    let ink = if look.hover == Some(Area::Button("tab.list")) { look.colors.text } else { look.colors.text_muted };
    // The sign keeps it apart from the digits that lead to tabs.
    let number = View::text(format!("+{count}"), 12.0, ink).length(Length::Share(1.0));
    // In a list it begins where the rows above it do.
    let (number, padding) = match side {
        Side::Top | Side::Bottom => (number.centered(), [0.0, 6.0, 0.0, 4.0]),
        Side::Left | Side::Right => (number, [0.0, 9.0, 0.0, 14.0]),
    };
    // Without it, it would seem that only the tabs in sight get what is typed.
    let mut row = vec![if hidden().any(|t| t.receives) { receiving(number, look.colors) } else { number }];
    if hidden().any(|t| t.news) {
        row.push(news(look.colors, hidden().any(|t| t.news && t.failed)));
    }
    (count > 0).then(|| button(look, "tab.list", View::row(row).padding(padding), COUNT, look.colors.hover))
}

/// Marks what gets the keys typed elsewhere. Red alone would say nothing to who cannot tell
/// it from the rest.
fn receiving(name: View<Area>, c: &Chrome) -> View<Area> {
    name.padding([LINE, 0.0, 0.0, 0.0]).borders([None, None, line(LINE, c.danger), None])
}

fn news(c: &Chrome, failed: bool) -> View<Area> {
    View::icon(Icon::Dot, 6.0, if failed { c.danger } else { c.accent })
}

/// Room between those that others show.
pub const GAP: f64 = 12.0;

fn button(look: &Look, command: &'static str, body: View<Area>, width: f64, hover: Rgba) -> View<Area> {
    let hovered = look.hover == Some(Area::Button(command));
    body.id(Area::Button(command)).length(Length::Fixed(width)).fill(if hovered { hover } else { look.colors.surface })
}

fn icon(look: &Look, command: &'static str, icon: Icon, width: f64) -> View<Area> {
    let c = look.colors;
    let ink = if look.hover == Some(Area::Button(command)) { c.text } else { c.text_muted };
    button(look, command, View::icon(icon, 11.0, ink), width, c.hover)
}

/// What the bar offers beside the tabs.
const OFFERS: [(&str, Icon); 3] = [("tab.new", Icon::Plus), ("pane.split", Icon::Split), ("settings.open", Icon::Adjust)];

fn offers(look: &Look, width: f64) -> impl Iterator<Item = View<Area>> {
    OFFERS.into_iter().map(move |(command, drawing)| icon(look, command, drawing, width))
}

/// The buttons at the left end and at the right end, if we draw them, with their widths.
fn controls(look: &Look) -> [(Vec<View<Area>>, f64); 2] {
    let Buttons::Ours { maximized } = look.buttons else { return [(Vec::new(), 0.0), (Vec::new(), 0.0)] };
    [look.controls.order.left, look.controls.order.right].map(|end| {
        let buttons = end.into_iter().flatten().map(|button| control(look, button, maximized));
        let mut row: Vec<_> = buttons.collect();
        let mut width = row.len() as f64 * look.controls.faces.as_ref().map_or(CONTROL, |f| f.width);
        let margin = look.controls.faces.as_ref().map_or(0.0, |f| f.margin);
        if margin > 0.0 && !row.is_empty() {
            let free = || View::empty().length(Length::Fixed(margin));
            row.insert(0, free());
            row.push(free());
            width += 2.0 * margin;
        }
        (row, width)
    })
}

fn control(look: &Look, which: Button, maximized: bool) -> View<Area> {
    let c = look.colors;
    let command = match which {
        Button::Minimize => "window.minimize",
        Button::Maximize => "window.maximize",
        Button::Close => "window.close",
    };
    let hovered = look.hover == Some(Area::Button(command));
    if let Some(faces) = &look.controls.faces {
        let face = match which {
            Button::Minimize => &faces.minimize,
            Button::Maximize if maximized => &faces.restore,
            Button::Maximize => &faces.maximize,
            Button::Close => &faces.close,
        };
        let layers = if hovered { &face.hovered } else { &face.plain };
        let sketches = layers.iter().map(|l| Sketch { drawing: l.drawing.clone(), side: l.side, tint: tint(l, c) }).collect();
        let behind = face.behind.and_then(|ink| ink_color(ink, c)).unwrap_or(c.surface);
        return button(look, command, View::sketches(sketches), faces.width, over(behind, c.surface));
    }
    match which {
        Button::Minimize => icon(look, command, Icon::Minus, CONTROL),
        Button::Maximize => icon(look, command, if maximized { Icon::Restore } else { Icon::Frame }, CONTROL),
        Button::Close => button(look, command, View::icon(Icon::Cross, 11.0, if hovered { c.text_bright } else { c.text_muted }), CONTROL, c.danger),
    }
}

/// The one colour that a drawing gets, if it does not keep its own. Those of a desktop are
/// made for its own bar, and one of a single colour may be lost on ours.
fn tint(layer: &Layer, c: &Chrome) -> Option<Rgba> {
    /// What a sign needs to be seen, as the guidelines for the web have it.
    const LEAST: f64 = 3.0;
    let lost = |own: &Rgba| ori_vt::palette::contrast(rgb(*own), rgb(c.surface)) < LEAST;
    ink_color(layer.ink, c).or_else(|| layer.drawing.color().filter(lost).map(|_| c.text))
}

fn rgb([r, g, b, _]: Rgba) -> [u8; 3] {
    [r, g, b]
}

fn ink_color(ink: Ink, c: &Chrome) -> Option<Rgba> {
    let [r, g, b] = rgb(c.text);
    match ink {
        Ink::Own => None,
        Ink::Text(much) => Some([r, g, b, much]),
        Ink::Exactly(color) => Some(color),
    }
}

/// What is seen of a colour that lets another through. Fills are whole.
fn over(color: Rgba, under: Rgba) -> Rgba {
    let part = color[3] as u32;
    let mix = |i: usize| ((color[i] as u32 * part + under[i] as u32 * (255 - part) + 127) / 255) as u8;
    [mix(0), mix(1), mix(2), 255]
}

/// The top of a window whose tabs are elsewhere: its name and its buttons.
pub fn title(look: &Look, name: &str) -> View<Area> {
    let c = look.colors;
    let (left, right) = if let Buttons::Native { left, right } = look.buttons { (left, right) } else { (0.0, 0.0) };
    let mut row = vec![View::text(name, 12.0, c.text_muted).padding([0.0, 14.0, 0.0, 14.0]).length(Length::Share(1.0))];
    if !look.more.0.is_empty() {
        row.push(View::row(look.more.0.clone()).gap(GAP).padding([0.0, GAP / 2.0, 0.0, GAP / 2.0]));
    }
    let [(before, _), (after, _)] = controls(look);
    let row = before.into_iter().chain(row).chain(after).collect();
    View::row(row).id(Area::Bar).fill(c.surface).padding([0.0, right, 0.0, left]).borders([None, None, line(LINE, c.border), None])
}

/// The tabs one below the other, for the left or right side, as many as this height has
/// room for, and always the active one.
pub fn list(look: &Look, tabs: &[TabLook], height: f64, side: Side) -> View<Area> {
    let c = look.colors;
    let most = (((height - ACTION) / LISTED) as usize).max(1);
    // The count of the others is a row as well.
    let most = if most < tabs.len() { (most - 1).max(1) } else { most };
    let shown = page(tabs.len(), tabs.iter().position(|t| t.active).unwrap_or(0), most);
    let numbers = tabs[shown.clone()].iter().any(|t| t.number.is_some());
    let mut rows: Vec<_> = tabs[shown.clone()].iter().map(|t| tab(look, t, side, look.width, numbers).length(Length::Fixed(LISTED))).collect();
    rows.extend(others(look, tabs, &shown, side).map(|view| view.length(Length::Fixed(LISTED))));
    // The narrowest list has no room for whole buttons.
    let mut under: Vec<_> = offers(look, (look.width / OFFERS.len() as f64).floor().min(ACTION)).collect();
    if !look.more.0.is_empty() {
        under.push(View::row(look.more.0.clone()).gap(GAP).padding([0.0, GAP / 2.0, 0.0, GAP / 2.0]));
    }
    rows.push(View::row(under).length(Length::Fixed(ACTION)));
    let edge = line(LINE, c.border);
    View::column(rows).id(Area::Bar).fill(c.surface).borders([None, edge.filter(|_| side == Side::Left), None, edge.filter(|_| side == Side::Right)])
}

/// The tabs one beside the other, for the top, with the window's buttons, or the bottom.
pub fn bar(look: &Look, tabs: &[TabLook], side: Side) -> View<Area> {
    let c = look.colors;
    let (left, right) = match look.buttons {
        Buttons::Ours { .. } => (0.0, 0.0),
        Buttons::Native { left, right } => (left, right),
    };
    let [(before, wide), (after, broad)] = controls(look);
    let taken = wide + broad;
    let room = look.width - OFFERS.len() as f64 * ACTION - taken - left - right - look.more.1;
    let (range, width) = fitting(tabs.len(), tabs.iter().position(|t| t.active).unwrap_or(0), room);
    let edge = line(LINE, c.border);
    let under = if side == Side::Bottom { [edge, None, None, None] } else { [None, None, edge, None] };
    let free = |width| (width > 0.0).then(|| View::empty().length(Length::Fixed(width)).borders(under));
    let mut row: Vec<_> = free(left).into_iter().chain(before.into_iter().map(|b| b.borders(under))).collect();
    let numbers = tabs[range.clone()].iter().any(|t| t.number.is_some());
    row.extend(tabs[range.clone()].iter().map(|t| tab(look, t, side, width, numbers).length(Length::Fixed(width))));
    row.extend(others(look, tabs, &range, side).map(|view| view.borders(under)));
    row.extend(offers(look, ACTION).map(|b| b.borders(under)));
    if !look.more.0.is_empty() {
        row.push(View::row(look.more.0.clone()).gap(GAP).padding([0.0, GAP / 2.0, 0.0, GAP / 2.0]).borders(under));
    }
    row.push(View::empty().length(Length::Share(1.0)).borders(under));
    row.extend(after.into_iter().map(|b| b.borders(under)));
    row.extend(free(right));
    View::row(row).id(Area::Bar).fill(c.surface).length(Length::Fixed(BAR))
}

/// One tab. `numbers` says whether one of those in sight has a number.
fn tab(look: &Look, tab: &TabLook, side: Side, width: f64, numbers: bool) -> View<Area> {
    let c = look.colors;
    let hovered = matches!(look.hover, Some(Area::Tab(id) | Area::CloseTab(id)) if id == tab.id);
    let (fill, ink) = match (tab.active, hovered) {
        (true, _) => (c.base, c.text_bright),
        (false, true) => (c.hover, c.text),
        (false, false) => (c.surface, c.text_muted),
    };
    let title = View::text(tab.title.clone(), 12.0, ink).ending(tab.title.starts_with(['/', '~'])).length(Length::Share(1.0));
    let mut row = vec![if tab.receives { receiving(title, c) } else { title }];
    // The name is what tells tabs apart, so the mark goes first where room is short.
    // All that may stand there is equally wide, blanks too, so that names stand in line.
    let counted = width >= ROOMY || width >= look.numbered[tab.progress.is_some() as usize];
    let mark = match tab.number {
        Some(number) if counted => Some(format!("{number:<2}")),
        _ if width >= ROOMY => Some(">_".into()),
        None if counted && numbers => Some("  ".into()),
        _ => None,
    };
    if let Some(mark) = mark {
        row.insert(0, View::text(mark, 11.0, if tab.receives { c.danger } else if tab.active { c.accent } else { c.text_muted }).fixed());
    }
    if let Some(Progress { state, percent }) = tab.progress {
        let (words, ink) = match state {
            ProgressState::Normal => (format!("{percent}%"), c.accent),
            ProgressState::Error => (format!("{percent}%"), c.danger),
            ProgressState::Paused => (format!("{percent}%"), c.text_muted),
            // Nothing moves, since what moves draws the eye and costs power.
            ProgressState::Indeterminate => ("...".into(), c.accent),
        };
        row.push(View::text(words, 11.0, ink));
    }
    if width >= ROOMY {
        row.extend(tab.flags.iter().cloned());
    }
    if tab.zoomed {
        row.push(View::icon(Icon::Frame, 7.0, c.accent));
    }
    if tab.news {
        row.push(news(c, tab.failed));
    }
    let close = if look.hover == Some(Area::CloseTab(tab.id)) { c.danger } else { c.text_muted };
    // Its place is kept free, or the rest would move when the pointer comes. In a narrow tab
    // the name needs it, above all that of the active one, which people look for first.
    if hovered || width >= ROOMY {
        let cross = if tab.active || hovered { View::icon(Icon::Cross, CROSS, close) } else { View::empty() };
        let room = if width >= ROOMY { TO_CLOSE } else { 16.0 };
        row.push(cross.id(Area::CloseTab(tab.id)).length(Length::Fixed(room)));
    }
    let (lit, edge) = (line(LINE, c.accent).filter(|_| tab.active), line(LINE, c.border).filter(|_| !tab.active));
    // The lines come out of the padding, so the text stays where it is.
    let gap = |line: Option<Border>| if line.is_some() { 0.0 } else { LINE };
    let view = View::row(row).id(Area::Tab(tab.id)).fill(fill).gap(BETWEEN);
    // A stripe where no other line is, so that the active one stays as plain as ever.
    let stripe = tab.color.and_then(|color| line(STRIPE, opaque(color)));
    let room = if stripe.is_some() { STRIPE } else { 0.0 };
    let across = |top, bottom| ([gap(top), 9.0, gap(bottom), 14.0 - room], [top, line(1.0, c.border), bottom, stripe]);
    let (padding, borders) = match side {
        Side::Top => across(lit, edge),
        Side::Bottom => across(edge, lit),
        Side::Left | Side::Right => ([0.0, 9.0 - room, 0.0, 12.0 + gap(lit)], [None, stripe, None, lit]),
    };
    view.padding(padding).borders(borders)
}

pub struct Status {
    pub program: String,
    pub panes: usize,
    pub size: (u16, u16),
    pub zoomed: bool,
    /// How many panes are typed into together.
    pub together: usize,
    /// What keys mean now, if not the usual.
    pub mode: Option<String>,
    pub signs: Vec<Sign>,
    pub directory: Option<String>,
    /// What is wrong with the settings, which a click opens.
    pub problem: Option<String>,
    /// What others show at both ends.
    pub start: Vec<View<Area>>,
    pub end: Vec<View<Area>>,
    /// Where what is under the pointer leads.
    pub link: Option<String>,
}

/// That what is typed goes to several panes.
pub fn together(panes: usize) -> String {
    if panes == 1 { "Input broadcast: 1 pane".into() } else { format!("Input broadcast: {panes} panes") }
}

/// The same for the panes of some tabs, if any of them is among those.
pub fn together_in<'a>(tabs: impl Iterator<Item = &'a Tab>, all: &BTreeSet<ContentId>) -> Option<String> {
    let panes = tabs.flat_map(Tab::panes).filter(|p| all.contains(&p.content)).count();
    (panes > 0).then(|| together(panes))
}

/// What happened in a tab while nobody looked, or waits there for the person. The later one
/// counts for more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum News {
    Activity,
    /// A long command failed.
    Failed,
}

impl News {
    pub fn of(tab: &Tab, consoles: &Consoles) -> Option<Self> {
        let panes = tab.panes();
        let all = || panes.iter().filter_map(|p| consoles.get(&p.content));
        let is_new = all().any(|c| c.news || c.asked.first().is_some());
        is_new.then(|| if all().any(|c| c.done == Some(false)) { Self::Failed } else { Self::Activity })
    }

    /// What the dot in the tab says by its colour alone.
    pub fn words(self) -> &'static str {
        match self {
            Self::Activity => "New activity",
            Self::Failed => "Failed command",
        }
    }
}

/// How many tabs the bar has no room for, and the most that is new in them.
pub fn hidden(count: usize, news: Option<News>) -> String {
    let count = if count == 1 { "1 hidden tab".into() } else { format!("{count} hidden tabs") };
    match news {
        None => count,
        Some(News::Activity) => count + ", with new activity",
        Some(News::Failed) => count + ", with a failed command",
    }
}

/// Something that the person has to know of or to decide, wherever they are.
#[derive(Debug, Clone, PartialEq)]
pub struct Sign {
    pub says: String,
    pub warns: bool,
    /// The command that a click runs.
    pub leads: &'static str,
}

pub fn sign(c: &Chrome, sign: &Sign) -> View<Area> {
    View::text(sign.says.clone(), 11.0, if sign.warns { c.danger } else { c.accent }).id(Area::Notice(Notice::Sign(sign.leads)))
}

pub fn status(c: &Chrome, status: &Status) -> View<Area> {
    let item = |text: String, color| View::text(text, 11.0, color);
    let framed = |row| View::row(row).fill(c.surface).gap(16.0).padding([0.0, 10.0, 0.0, 10.0]).borders([line(LINE, c.border), None, None, None]).length(Length::Fixed(STATUS));
    if let Some(link) = &status.link {
        // It gets all the room, since the end of a long address may matter.
        let signs = status.signs.iter().map(|s| sign(c, s));
        return framed([item(link.clone(), c.text_bright).length(Length::Share(1.0))].into_iter().chain(signs).collect());
    }
    let mut row = vec![item(status.program.clone(), c.accent)];
    if status.panes > 1 {
        row.push(item(format!("{} panes", status.panes), c.text_muted));
    }
    row.push(item(format!("{}×{}", status.size.0, status.size.1), c.text_muted));
    if status.zoomed {
        row.push(item("expanded".into(), c.accent));
    }
    if status.together > 0 {
        row.push(item(together(status.together), c.danger).id(Area::Notice(Notice::Together)));
    }
    if let Some(mode) = &status.mode {
        row.push(item(mode.clone(), c.accent).id(Area::Notice(Notice::Mode)));
    }
    row.extend(status.signs.iter().map(|s| sign(c, s)));
    row.extend(status.start.iter().cloned());
    row.push(View::empty().length(Length::Share(1.0)));
    match &status.problem {
        Some(problem) => row.push(item(problem.clone(), c.danger).id(Area::Notice(Notice::Problem))),
        None => row.extend(status.directory.clone().map(|d| item(d, c.text_muted))),
    }
    row.extend(status.end.iter().cloned());
    framed(row)
}

/// What the bar of a search shows.
pub struct Finding<'a> {
    /// The line, or only its text while the keyboard is elsewhere.
    pub field: Result<ori_ui::Line, &'a str>,
    pub told: (String, bool),
    pub exact: bool,
    pub pattern: bool,
    pub signs: Vec<Sign>,
    pub mode: Option<&'a str>,
}

const FIND_BUTTON: f64 = 30.0;

/// The bar of a search, which takes the place of the status bar.
pub fn find(c: &Chrome, hover: Option<Area>, finding: Finding) -> View<Area> {
    let button = |command, body: View<Area>| {
        let fill = if hover == Some(Area::Button(command)) { c.hover } else { c.surface };
        body.id(Area::Button(command)).length(Length::Fixed(FIND_BUTTON)).fill(fill)
    };
    let ink = |command| if hover == Some(Area::Button(command)) { c.text } else { c.text_muted };
    let choice = |command, says: &str, on| button(command, View::text(says, 11.0, if on { c.accent } else { ink(command) }).centered());
    let field = match finding.field {
        Ok(line) => View::line(line),
        Err(text) => View::text(text, 12.0, c.text),
    };
    let mut row = vec![View::text("find", 11.0, c.accent).padding([0.0, 10.0, 0.0, 10.0])];
    row.push(View::row(vec![field.length(Length::Share(1.0))]).id(Area::Button("find.open")).length(Length::Share(1.0)));
    let aside: Vec<_> = finding.signs.iter().map(|s| sign(c, s)).chain(finding.mode.map(|m| View::text(m, 11.0, c.accent).id(Area::Notice(Notice::Mode)))).collect();
    row.extend(aside.into_iter().map(|v| v.padding([0.0, 8.0, 0.0, 8.0])));
    let (told, bad) = finding.told;
    row.push(View::text(told, 11.0, if bad { c.danger } else { c.text_muted }).padding([0.0, 8.0, 0.0, 8.0]));
    row.push(choice("find.exact", "Aa", finding.exact));
    row.push(choice("find.pattern", ".*", finding.pattern));
    row.push(button("find.older", View::icon(Icon::Up, 9.0, ink("find.older"))));
    row.push(button("find.newer", View::icon(Icon::Down, 9.0, ink("find.newer"))));
    row.push(button("find.close", View::text("×", 14.0, ink("find.close")).centered()));
    View::row(row).fill(c.surface).borders([line(LINE, c.accent), None, None, None]).length(Length::Fixed(STATUS))
}

/// The frame of a picture of a tab, with what the tab is under it. `height` is
/// that of the picture.
pub fn card(c: &Chrome, height: f64, title: &str, detail: &str) -> View<Area> {
    let label = |text: &str, size, color| View::text(text, size, color).padding([0.0, 8.0, 0.0, 8.0]);
    let border = line(LINE, c.border_strong);
    let words = vec![label(title, 12.0, c.text_bright), label(detail, 11.0, c.text_muted)];
    let words = View::column(words).padding([6.0, 0.0, 6.0, 0.0]).borders([line(1.0, c.border), None, None, None]);
    View::column(vec![View::empty().length(Length::Fixed(height)), words]).fill(c.surface).borders([border; 4])
}

/// How tall a card is beyond its picture.
pub const CARD: f64 = 52.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use ori_render::quad::Rect;
    use ori_render::text::TextOptions;
    use ori_ui::{Painted, paint};

    #[test]
    fn the_active_tab_always_has_a_place_in_the_bar() {
        assert_eq!(fitting(2, 0, 700.0), (0..2, 200.0));
        assert_eq!(fitting(5, 4, 700.0), (0..5, 140.0));
        // The count of the others has its room beside them.
        assert_eq!(fitting(30, 29, 700.0), (24..30, 82.0));
        assert_eq!(fitting(30, 3, 700.0), (0..8, 82.0));
        assert_eq!(fitting(3, 2, -50.0), (2..3, 0.0));
        for (count, most) in [(1, 1), (7, 3), (8, 8), (40, 11), (40, 1)] {
            let pages: Vec<_> = (0..count).map(|active| page(count, active, most)).collect();
            assert!(pages.iter().enumerate().all(|(active, p)| p.contains(&active) && p.len() <= most), "{count} tabs, {most} at a time");
            assert!(pages.iter().all(|p| p.clone().all(|clicked| pages[clicked] == *p)), "no click on a tab in sight turns the page");
        }
    }

    #[test]
    fn a_dragged_tab_comes_to_every_page_and_back() {
        for (count, most) in [(40, 11), (40, 3), (12, 11), (22, 11), (3, 1)] {
            let (mut shown, mut seen) = (page(count, 0, most), vec![0]);
            while shown.end < count {
                let to = turned(count, &shown, true);
                shown = page(count, to, most);
                assert_eq!(to, shown.end - 1);
                seen.push(shown.start);
            }
            assert_eq!(seen.len(), count.div_ceil(most));
            while shown.start > 0 {
                let to = turned(count, &shown, false);
                shown = page(count, to, most);
                assert_eq!((to, shown.len()), (shown.end - 1, most));
                seen.pop();
            }
            assert_eq!(seen, [0], "as many back as onwards");
        }
    }

    fn looks(count: usize, active: usize) -> Vec<TabLook> {
        let one = |id| TabLook { id: TabId(id as u64), title: "a name".into(), active: id == active, news: false, failed: false, progress: None, color: None, zoomed: false, flags: vec![], receives: false, number: None };
        (0..count).map(one).collect()
    }

    fn painted(tabs: &[TabLook], side: Side, width: i32, height: i32) -> Painted<Area> {
        let (theme, controls) = (Theme::built_in(), Controls::default());
        let mut text = Text::new(TextOptions::default(), 2048);
        let look = Look { colors: &theme.chrome, hover: None, width: width as f64, buttons: Buttons::Ours { maximized: false }, controls: &controls, more: (vec![], 0.0), numbered: numbered(1.0, &mut text) };
        let view = if matches!(side, Side::Left | Side::Right) { list(&look, tabs, height as f64, side) } else { bar(&look, tabs, side) };
        let mut out = Painted::default();
        paint(&view, Rect { x: 0, y: 0, width, height }, theme.chrome.base, 1.0, &mut text, &mut out);
        out
    }

    /// What is drawn from within an area on.
    fn within(out: &Painted<Area>, area: Area) -> impl Iterator<Item = &ori_render::quad::Quad> {
        let r = out.areas.iter().find(|a| a.0 == area).unwrap().1;
        out.quads.iter().filter(move |q| (r.x..r.x + r.width).contains(&(q.x as i32)) && (r.y..r.y + r.height).contains(&(q.y as i32)))
    }

    #[test]
    fn what_is_out_of_sight_is_told_in_words() {
        let told = |count, news: &[Option<News>]| hidden(count, news.iter().flatten().copied().max());
        assert_eq!(told(1, &[None]), "1 hidden tab");
        assert_eq!(told(29, &[None, Some(News::Activity)]), "29 hidden tabs, with new activity");
        assert_eq!(told(3, &[Some(News::Failed), Some(News::Activity)]), "3 hidden tabs, with a failed command");
    }

    #[test]
    fn tabs_out_of_sight_are_counted_and_tell_of_news() {
        let places = [(Side::Top, 920, 36), (Side::Bottom, 480, 36), (Side::Left, 200, 400), (Side::Left, 80, 400)];
        let accent = Theme::built_in().chrome.accent;
        for (side, width, height) in places {
            let listed = |out: &Painted<Area>| out.areas.iter().any(|a| a.0 == Area::Button("tab.list"));
            let dots = |out: &Painted<Area>| {
                within(out, Area::Button("tab.list")).filter(|q| q.color == accent).count()
            };
            assert!(!listed(&painted(&looks(2, 0), side, width, height)), "{side:?}: all are in sight");
            let mut tabs = looks(40, 39);
            assert_eq!(dots(&painted(&tabs, side, width, height)), 0, "{side:?}");
            tabs[38].news = true;
            assert_eq!(dots(&painted(&tabs, side, width, height)), 0, "{side:?}: it says so itself");
            tabs[0].news = true;
            assert_eq!(dots(&painted(&tabs, side, width, height)), 1, "{side:?}");
        }
    }

    #[test]
    fn a_name_is_left_where_room_is_short() {
        // Only what has soft edges is told of the ground it stands on.
        let letters = |tabs: &[TabLook], width| within(&painted(tabs, Side::Top, width, 36), Area::Tab(TabId(1))).filter(|q| q.under != q.color).count();
        // "a name" has five letters that are drawn, and the mark has two.
        assert_eq!((letters(&looks(2, 0), 920), letters(&looks(40, 0), 920), letters(&looks(40, 0), 480)), (7, 5, 5));
        // The name of the active one gives no room to its cross either.
        assert_eq!((letters(&looks(40, 1), 920), letters(&looks(40, 1), 480)), (5, 5));
        let closes = |tabs: &[TabLook]| painted(tabs, Side::Top, 920, 36).areas.iter().filter(|a| matches!(a.0, Area::CloseTab(_))).count();
        assert_eq!((closes(&looks(2, 1)), closes(&looks(40, 1))), (2, 0));
        let numbered: Vec<_> = looks(2, 0).into_iter().map(|tab| TabLook { number: Some(2), ..tab }).collect();
        assert_eq!(letters(&numbered, 920), 6);
        let ends = |tabs: &[TabLook]| within(&painted(tabs, Side::Top, 920, 36), Area::Tab(TabId(1))).filter(|q| q.under != q.color).map(|q| i32::from(q.x) + i32::from(q.width)).max();
        assert_eq!(ends(&numbered), ends(&looks(2, 0)), "the name stays where it is");
    }

    #[test]
    fn a_number_gives_way_only_to_the_first_letters_of_the_name() {
        let [least, telling] = numbered(1.0, &mut Text::new(TextOptions::default(), 2048)).map(|width| width.ceil() as i32);
        assert!(least < telling && telling < ROOMY as i32, "{least} {telling}");
        // Where the first sign of each of three tabs stands: one with a number, one that no key
        // leads to, and one that tells of progress.
        let first = |width, number| {
            let mut tabs = looks(3, 0);
            tabs[0].number = number;
            tabs[2].number = number;
            tabs[2].progress = Some(Progress { state: ProgressState::Normal, percent: 100 });
            let out = painted(&tabs, Side::Left, width, 400);
            [0, 1, 2].map(|id| within(&out, Area::Tab(TabId(id))).filter(|q| q.under != q.color).map(|q| q.x).min().unwrap())
        };
        let [plain, _, _] = first(least, None);
        let near = |a: i16, b: i16| (a - b).abs() <= 2;
        let [number, name, busy] = first(least, Some(1));
        assert!(near(number, plain) && name > plain + 15 && near(busy, plain), "{number} {name} {busy}, without any {plain}");
        let [number, name, busy] = first(telling, Some(1));
        assert!(near(number, busy) && name > plain + 15, "{number} {name} {busy}");
        // One narrower, all names begin where they do without numbers.
        assert_eq!(first(least - 1, Some(1)), first(least - 1, None));
        assert_eq!(first(telling - 1, Some(1))[2], first(telling - 1, None)[2]);
    }

    #[test]
    fn a_tab_has_the_digit_of_its_key() {
        let all = |count| (0..count).map(|i| digit(count, i)).collect::<Vec<_>>();
        assert_eq!(all(3), [Some(1), Some(2), Some(3)]);
        assert_eq!(all(9)[7..], [Some(8), Some(9)]);
        assert_eq!(all(11)[7..], [Some(8), None, None, Some(9)]);
    }

    #[test]
    fn keys_that_go_to_other_tabs_are_told_by_more_than_red() {
        let danger = Theme::built_in().chrome.danger;
        for count in [2, 40] {
            let mut tabs = looks(count, 0);
            tabs[1].receives = true;
            let lines = painted(&tabs, Side::Top, 920, 36).quads.iter().filter(|q| q.color == danger && q.height == 2 && q.width > 20).count();
            assert_eq!(lines, 1, "{count} tabs");
        }
        // One on another page is told of by the count, or it would seem that none there gets them.
        for (side, width, height) in [(Side::Top, 920, 36), (Side::Bottom, 480, 36), (Side::Left, 200, 400), (Side::Right, 80, 400)] {
            let mut tabs = looks(40, 0);
            let told = |tabs: &[TabLook]| within(&painted(tabs, side, width, height), Area::Button("tab.list")).filter(|q| q.color == danger && q.height == 2 && q.width > 10).count();
            tabs[1].receives = true;
            assert_eq!(told(&tabs), 0, "{side:?}: that one is in sight");
            tabs[39].receives = true;
            assert_eq!(told(&tabs), 1, "{side:?}");
        }
    }

    #[test]
    fn a_button_of_the_desktop_is_never_lost_on_our_bar() {
        use ori_render::ori_font::Drawing;
        let c = &Theme::built_in().chrome;
        let layer = |colors: [&str; 2], ink| {
            let [a, b] = colors.map(|c| format!("<path fill=\"{c}\" d=\"M0 0h9v9z\"/>"));
            Layer { drawing: Drawing::parse(&format!("<svg viewBox=\"0 0 9 9\">{a}{b}</svg>")).unwrap().into(), side: 9.0, ink }
        };
        assert_eq!(tint(&layer(["#fcfcfc"; 2], Ink::Own), c), None, "it is made for a dark bar as this is");
        assert_eq!(tint(&layer(["#232629"; 2], Ink::Own), c), Some(c.text));
        assert_eq!(tint(&layer(["#ff0000", "#232629"], Ink::Own), c), None, "one part shows on the other");
        assert_eq!(tint(&layer(["#ff0000"; 2], Ink::Text(26)), c).map(|t| t[3]), Some(26));
    }

    #[test]
    fn a_tab_shows_the_colour_that_its_program_gave_it() {
        let (theme, controls) = (Theme::built_in(), Controls::default());
        let colors = &theme.chrome;
        let look = Look { colors, hover: None, width: 600.0, buttons: Buttons::Native { left: 0.0, right: 0.0 }, controls: &controls, more: (vec![], 0.0), numbered: Default::default() };
        let tabs = |color| [true, false].map(|active| TabLook { id: TabId(active as u64), title: "a".into(), active, news: false, failed: false, progress: None, color, zoomed: false, flags: vec![], receives: false, number: None });
        let quads = |tabs: &[TabLook], side| {
            let mut out = Painted::default();
            let (view, height) = if side == Side::Left { (list(&look, tabs, 400.0, side), 400) } else { (bar(&look, tabs, side), 36) };
            paint(&view, Rect { x: 0, y: 0, width: 600, height }, colors.base, 1.0, &mut Text::new(TextOptions::default(), 2048), &mut out);
            out.quads
        };
        for side in [Side::Top, Side::Bottom, Side::Left] {
            let (plain, colored) = (quads(&tabs(None), side), quads(&tabs(Some([9, 200, 9])), side));
            let of = |color| move |q: &&ori_render::quad::Quad| q.color == color;
            assert_eq!((plain.iter().filter(of([9, 200, 9, 255])).count(), colored.iter().filter(of([9, 200, 9, 255])).count()), (0, 2), "{side:?}");
            // What is active is as plain to see as before, and no text has moved.
            assert_eq!(plain.iter().filter(of(colors.accent)).collect::<Vec<_>>(), colored.iter().filter(of(colors.accent)).collect::<Vec<_>>());
        }
    }

    #[test]
    fn every_part_of_the_bar_can_be_reached_with_the_pointer() {
        let (theme, controls) = (Theme::built_in(), Controls::default());
        let tab = |id, active| TabLook { id: TabId(id), title: "a title that is far too long".into(), active, news: true, failed: false, progress: None, color: None, zoomed: true, flags: vec![], receives: false, number: None };
        let look = Look { colors: &theme.chrome, hover: None, width: 920.0, buttons: Buttons::Ours { maximized: false }, controls: &controls, more: (vec![], 0.0), numbered: Default::default() };
        let mut out = Painted::default();
        let area = Rect { x: 0, y: 0, width: 1380, height: 54 };
        paint(&bar(&look, &[tab(1, true), tab(2, false)], Side::Top), area, theme.chrome.base, 1.5, &mut Text::new(TextOptions::default(), 2048), &mut out);
        let at = |x| out.at(x, 30).copied();
        assert_eq!([at(10), at(270), at(310), at(570)], [Area::Tab(TabId(1)), Area::CloseTab(TabId(1)), Area::Tab(TabId(2)), Area::CloseTab(TabId(2))].map(Some));
        assert_eq!([at(620), at(680), at(730), at(900), at(1379)], [Area::Button("tab.new"), Area::Button("pane.split"), Area::Button("settings.open"), Area::Bar, Area::Button("window.close")].map(Some));

        // A desktop may have them at the left, and not all three.
        let controls = Controls { order: crate::buttons::Order::parse("close:minimize"), faces: None };
        let mut out = Painted::default();
        paint(&bar(&Look { controls: &controls, more: (vec![], 0.0), ..look }, &[tab(1, true)], Side::Top), area, theme.chrome.base, 1.5, &mut Text::new(TextOptions::default(), 2048), &mut out);
        let at = |x| out.at(x, 30).copied();
        assert_eq!([at(10), at(80), at(1379)], [Area::Button("window.close"), Area::Tab(TabId(1)), Area::Button("window.minimize")].map(Some));
        assert!(!out.areas.iter().any(|a| a.0 == Area::Button("window.maximize")));

        // The system's buttons are over the ends, so nothing of ours is there.
        let look = Look { buttons: Buttons::Native { left: 80.0, right: 40.0 }, ..look };
        let mut out = Painted::default();
        paint(&bar(&look, &[tab(1, true)], Side::Top), area, theme.chrome.base, 1.5, &mut Text::new(TextOptions::default(), 2048), &mut out);
        let at = |x| out.at(x, 30).copied();
        assert_eq!([at(10), at(119), at(121), at(1379)], [Area::Bar, Area::Bar, Area::Tab(TabId(1)), Area::Bar].map(Some));

        // The narrowest list has all of them too, one beside the other.
        let mut out = Painted::default();
        let narrow = Look { width: 80.0, more: (vec![], 0.0), ..look };
        paint(&list(&narrow, &[tab(1, true)], 400.0, Side::Left), Rect { x: 0, y: 0, width: 80, height: 400 }, theme.chrome.base, 1.0, &mut Text::new(TextOptions::default(), 2048), &mut out);
        assert_eq!([5, 31, 57].map(|x| out.at(x, 45).copied()), OFFERS.map(|o| Some(Area::Button(o.0))));
    }
}
