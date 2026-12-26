//! One window: where its panes are, and putting them and the chrome together
//! into a picture.

use crate::access::{Access, Sight};
use crate::backdrop::Behind;
use crate::buttons::Controls;
use crate::choice::words;
use crate::chrome::{self, Area, Sign};
use crate::commands::Handler;
use crate::effects::{self, Motion, Move};
use crate::floats::{self, Grip as Edges};
use crate::console::{Consoles, Site};
use crate::graphics::{Canvas, Graphics, Shown};
use crate::overlay::{Open, Overlay};
use crate::painting::{self, Front};
use crate::pace::{Rarely, Title};
use crate::pane::Look;
use crate::room::{Room, grown, quad_rect};
use crate::screen;
use crate::scrollbar::{Grip, Shows, Strip};
use crate::settings::{Bar, Edge, Full, LEAST_LIST, MOST_LIST, Now, Style};
use crate::system::{self, Native};
use crate::theme::Theme;
use crate::themes::look;
use crate::views::Views;
use anyhow::{Context, Result};
use ori_core::Registry;
use ori_mux::{Axis, Divider, FloatId, Frame, Layout, PaneId, Rect, Side, Tab, TabId, WindowId};
use ori_render::capture::Shot;
use ori_render::quad::{self, Quad};
use ori_render::software;
use ori_render::text::{Cells, Text};
use ori_ui::{Painted, Ruler, paint};
use ori_vt::input::{Button, Mods};
use ori_vt::palette::Slot;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{CursorIcon, Fullscreen, ResizeDirection, UserAttentionType, Window as Handle};

/// How far from a divider or the window's edge it can still be taken. Panes have
/// only padding there.
const REACH: f64 = 4.0;
/// How long a corner of a floating pane is along both of its edges.
const CORNER: f64 = 16.0;
/// Blinking ends this long after the person last did something, and with it
/// the last reason to draw.
const REST: Duration = Duration::from_secs(15);

/// How long the pointer rests on a tab before its picture comes. Once one is
/// open, those of other tabs come at once.
const REST_ON_TAB: Duration = Duration::from_millis(450);
/// The width of that picture in logical pixels.
const PICTURE: f64 = 320.0;

/// A window whose picture is not wanted for this long cannot be seen.
const UNWANTED: Duration = Duration::from_millis(900);
/// How long a pane that rings is lit up, how much of it that covers, of 255, and how far
/// apart two such moments are at least.
const FLASH: Duration = Duration::from_millis(120);
const FLASH_COVERS: u8 = 48;
const FLASHES: Duration = Duration::from_millis(500);

words! {
    /// How a new window comes up.
    pub enum Start {
        Normal = "normal",
        Maximized = "maximized",
        FullScreen = "full_screen",
    }
}

/// Where the first window comes up.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Spot {
    /// The desktop knows best.
    #[default]
    Any,
    Center,
    /// In pixels from the corner of the first screen.
    At(i32, i32),
}

impl Spot {
    pub fn read(text: &str) -> Option<Self> {
        match text.trim() {
            "" => Some(Self::Any),
            "center" => Some(Self::Center),
            text => {
                let (x, y) = text.split_once(',')?;
                Some(Self::At(x.trim().parse().ok()?, y.trim().parse().ok()?))
            }
        }
    }
}

/// The size that was asked for last. Wayland answers the first picture of a window with the size
/// of that picture, and would undo what was asked for in between.
#[derive(Debug, Default)]
struct Asked {
    /// The size of the first picture, until the system has named any.
    first: Option<PhysicalSize<u32>>,
    wanted: Option<PhysicalSize<u32>>,
}

impl Asked {
    /// A picture was shown, the `nth` from zero. The system lets the third be drawn once it has
    /// taken the second, and by then it has answered the first. A size it names later is meant.
    fn shown(&mut self, nth: u64, size: PhysicalSize<u32>) {
        match nth {
            0 => self.first = Some(size),
            2 => self.first = None,
            _ => {}
        }
    }

    /// The system names a size. Gives the one to ask for once more, if any. It is never more
    /// than once, as some desktops give no window the size that it wants.
    fn told(&mut self, size: PhysicalSize<u32>, full: bool) -> Option<PhysicalSize<u32>> {
        let late = self.first.take() == Some(size) && !full;
        self.wanted.take().filter(|wanted| late && *wanted != size)
    }
}

/// What the app has that a window draws from.
pub struct Scene<'a> {
    pub session: &'a ori_mux::Session,
    pub consoles: &'a mut Consoles,
    pub asleep: &'a std::collections::HashMap<ori_mux::ContentId, crate::restore::Was>,
    pub theme: &'a Theme,
    pub tab_colors: &'a crate::theme::TabColors,
    pub text: &'a mut Text,
    pub registry: &'a Registry<Handler>,
    /// What others show around the panes.
    pub views: &'a Views,
    /// The panes that are typed into together.
    pub together: &'a std::collections::BTreeSet<ori_mux::ContentId>,
    /// What keys mean now, if not the usual.
    pub mode: Option<&'a str>,
    /// What is wrong with the settings.
    pub problem: Option<String>,
    pub signs: Vec<Sign>,
    /// When effects may move.
    pub moves: Move,
    pub controls: &'a Controls,
}

/// What lies under the pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Under {
    Edge(ResizeDirection),
    /// Between a list of tabs and the panes.
    ListEdge,
    Area(Area),
    Divider(Divider),
    /// The edge of a floating pane.
    Float(FloatId, Edges),
    /// The mark that a pane is pulled by.
    Handle(ori_mux::PaneId),
    Pane(ori_mux::PaneId),
    /// The room of the scrollbar beside its text, whether that shows or not.
    Scrollbar(ori_mux::PaneId),
    Nothing,
}

impl Under {
    /// What to light once the bar is laid out anew and `there` lies under a pointer that did not
    /// move. A pane hears of the pointer when it moves, so none is entered by this.
    fn settled(self, there: Self) -> Self {
        match (self, there) {
            (Self::Area(_), Self::Area(_)) => there,
            (Self::Area(_), _) => Self::Nothing,
            _ => self,
        }
    }
}

/// What a pressed button has hold of until it is let go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hold {
    Area(Area),
    /// A part of the bar that the window can be moved by, and where it was pressed.
    Bar(Area, (f64, f64)),
    /// With the distance from the divider's start to the pointer.
    Divider(Divider, i32),
    /// The edge of the list of tabs, with the same distance.
    List(i32),
    /// The edge of a floating pane, with the same distance both ways.
    Float(FloatId, Edges, (i32, i32)),
    Pane(ori_mux::PaneId),
    Scrollbar(ori_mux::PaneId, Grip),
    /// Something in a pane that leads somewhere.
    Link(ori_mux::PaneId),
    /// A tab or pane to be dragged, and where it was pressed.
    Part(ori_mux::Part, (f64, f64)),
}

pub struct Window {
    pub id: WindowId,
    pub handle: Arc<Handle>,
    sought: Asked,
    /// In pixels. It stays while the window is minimized.
    pub size: PhysicalSize<u32>,
    /// The scale for which it was given the size of a new window, if it was.
    pub opened: Option<f64>,
    /// Whether the tabs show now.
    pub barred: bool,
    /// The edge whose bars show although they hide.
    revealed: Option<Side>,
    /// It goes to full screen once it is seen.
    pub fills: bool,
    pub canvas: Option<Canvas>,
    pub native: Native,
    pub cells: Cells,
    /// Logical pixels, before the screen's scale.
    pub font_size: f32,
    pub style: Style,
    /// Nothing shows through although the settings would have it so.
    pub solid: bool,
    /// It has to go before the window does.
    pub blur: Option<system::Blur>,
    pub behind: Behind,
    /// How far effects are, if there are any.
    pub motion: Option<Motion>,
    /// An effect is not at its end yet.
    pub moving: bool,
    /// How many of the quads are of the panes, and what is under them.
    paned: usize,
    /// Whether a tab shows its picture under the pointer.
    pub preview: bool,
    pub focused: bool,
    pub title: Title,
    /// It was marked for the person's attention and they have not looked since.
    pub calls: bool,
    /// The pane that is lit up, and until when.
    flash: Option<(PaneId, Instant)>,
    flashes: Rarely,
    pub preedit: String,
    /// The next frame is drawn even if no grid changed.
    stale: bool,
    /// Blinking is counted from here, so that typing shows the cursor.
    lit: Instant,
    /// When to look again although nothing happened.
    pub deadline: Option<Instant>,
    /// The system said that nobody can see it.
    pub covered: bool,
    /// The system takes no pictures of it.
    unwanted: bool,
    /// Since when a picture has been asked for that the system did not want yet.
    asked: Option<Instant>,
    pub layout: Layout,
    /// The room for the scrollbar of each pane on show, unless there is never one.
    pub strips: Vec<Strip>,
    pub pointer: (f64, f64),
    /// What it looks like.
    pub shape: Shape,
    /// It is out of sight until it moves.
    vanished: bool,
    pub under: Under,
    pub hold: Option<(Button, Hold)>,
    /// Where something dragged would go. Without width, it is between two tabs.
    pub mark: Option<Rect>,
    /// The tab that is dragged along this bar. It is already where letting go leaves it, and
    /// is outlined there.
    pub held: Option<TabId>,
    /// The last press, to tell a double click.
    pub pressed: Option<(Instant, Under)>,
    /// How many were shown so far.
    frames: u64,
    pub caret: Caret,
    /// How far down the screen the window begins, on systems that tell.
    top: Option<i32>,
    /// The hidden tab under the pointer, and since when.
    rests: Option<(TabId, Instant)>,
    /// The tab whose picture is open.
    pub pictured: Option<TabId>,
    /// Missing until screen readers can find the window.
    pub access: Option<Access>,
    /// What they were told is no longer so.
    untold: bool,
    /// What is open over the panes, and has the keyboard.
    pub overlay: Option<Overlay>,
    /// How wide the panels on the left and right are, in logical pixels.
    pub sides: [f64; 2],
    /// How far down each panel is.
    pub scrolled: HashMap<u32, f64>,
    chrome: Painted<Area>,
    /// The lines between the panes, and then those of each floating pane. They lie under
    /// the pane that floats over them.
    lines: Vec<Vec<Quad>>,
    over: Painted<Area>,
    /// The glyphs the chrome was painted with, unless it has to be done again.
    painted: Option<u64>,
    quads: Vec<Quad>,
}

/// Whether the tabs show, with so many of them.
fn shows_bar(style: &Style, tabs: usize) -> bool {
    let wanted = match style.bar {
        Bar::Always => true,
        Bar::Several => tabs > 1,
        Bar::Never => false,
    };
    // The system's buttons are in the bar at the top.
    wanted || !system::OWN_FRAME && style.side == Side::Top
}

/// The room of a window with one tab and nothing beside its panes, on a screen of that scale.
fn room(style: &Style, scale: f64, cells: Cells) -> Room {
    Room {
        scale: scale * style.interface,
        size: (0, 0),
        edged: system::OWN_FRAME && style.frame == Edge::Ours,
        side: style.side,
        barred: shows_bar(style, 1),
        titled: style.title(),
        status: style.status,
        hides: false,
        revealed: None,
        list: style.list,
        sides: [0.0; 2],
        drop: 0.0,
        // It goes with the text, not with what is around the panes.
        padding: (style.padding * scale).round() as i32,
        bar: (style.scrollbar != Shows::Never).then_some(style.scrollbar_width),
        grips: style.grips,
        cells,
    }
}

/// The size that a new window has on a screen of that scale. Cells are whole pixels there, so
/// that the size at another scale has room for more of them or fewer.
pub fn opening(now: &Now, text: &Text, scale: f64) -> LogicalSize<f64> {
    let cells = text.cells(now.text_size * scale as f32, now.style.line_height);
    LogicalSize::<u32>::from(room(&now.style, scale, cells).opening(now.opening, scale)).cast()
}

impl Window {
    pub fn new(id: WindowId, handle: Arc<Handle>, native: Native, settings: &Now, text: &Text) -> Self {
        let cells = text.cells(settings.text_size * handle.scale_factor() as f32, settings.style.line_height);
        Self {
            id,
            size: handle.inner_size(),
            sought: Asked::default(),
            opened: None,
            handle,
            barred: true,
            revealed: None,
            fills: false,
            canvas: None,
            native,
            cells,
            font_size: settings.text_size,
            style: settings.style,
            solid: false,
            blur: None,
            behind: Behind::new(settings.paper.clone()),
            motion: None,
            moving: false,
            paned: 0,
            preview: settings.preview,
            focused: false,
            title: Title::default(),
            calls: false,
            flash: None,
            flashes: Rarely::default(),
            preedit: String::new(),
            stale: true,
            lit: Instant::now(),
            deadline: None,
            covered: false,
            unwanted: false,
            asked: None,
            layout: Layout::default(),
            strips: Vec::new(),
            pointer: (-1.0, -1.0),
            shape: Shape::default(),
            vanished: false,
            under: Under::Nothing,
            hold: None,
            mark: None,
            held: None,
            pressed: None,
            frames: 0,
            caret: Caret::default(),
            top: None,
            rests: None,
            pictured: None,
            access: None,
            untold: false,
            overlay: None,
            sides: [0.0; 2],
            scrolled: HashMap::new(),
            chrome: Painted::default(),
            lines: Vec::new(),
            over: Painted::default(),
            painted: None,
            quads: Vec::new(),
        }
    }

    /// Takes on the size the system gave it. Windows makes a minimized window
    /// tiny, which programs must not be told: they would lose what they show.
    pub fn measure(&mut self) {
        if self.handle.is_minimized() != Some(true) {
            self.size = self.handle.inner_size();
        }
    }

    /// Asks the system for another size, and says whether the window has it at once: there is no
    /// event for it then.
    pub fn seek(&mut self, size: PhysicalSize<u32>) -> bool {
        self.sought.wanted = Some(size);
        self.handle.request_inner_size(size).is_some()
    }

    /// The system names a size, which may be older than what was asked for since.
    pub fn told(&mut self, size: PhysicalSize<u32>) {
        let full = self.handle.is_maximized() || self.handle.fullscreen().is_some();
        if let Some(wanted) = self.sought.told(size, full) {
            let _ = self.handle.request_inner_size(wanted);
        }
    }

    /// The size at another scale, if the window still has the one that it was opened with.
    pub fn reopening(&mut self, now: &Now, text: &Text, scale: f64) -> Option<PhysicalSize<u32>> {
        let before = self.opened?;
        if self.size != opening(now, text, before).to_physical(before) {
            return None;
        }
        self.opened = Some(scale);
        Some(opening(now, text, scale).to_physical(scale)).filter(|size| *size != self.size)
    }

    /// Draws everything anew, the chrome too.
    pub fn refresh(&mut self) {
        self.painted = None;
        self.stale = true;
        self.asked.get_or_insert_with(Instant::now);
        self.handle.request_redraw();
    }

    pub fn is_hidden(&self) -> bool {
        self.covered || self.unwanted
    }

    /// Not every system says that a window cannot be seen, but it asks for no pictures.
    pub fn look_if_hidden(&mut self) {
        // Windows says nothing either, and takes pictures of a minimized one all the same.
        self.unwanted |= self.asked.is_some_and(|a| a.elapsed() > UNWANTED) || system::is_minimized(&self.handle);
    }

    pub fn shape_pointer(&mut self, icon: CursorIcon) {
        if self.shape.changed(icon) {
            self.handle.set_cursor(icon);
        }
    }

    /// Has the system move the window with the pointer. It shows a shape of its own meanwhile.
    pub fn drag_away(&mut self) {
        self.shape.forget();
        self.lose_pointer();
        self.native.drag(&self.handle);
    }

    /// The window goes from under the pointer, which not every system tells of while the
    /// pointer lies still. A button would stay lit until it moves.
    pub fn lose_pointer(&mut self) {
        if self.hold.is_none() && matches!(self.under, Under::Area(_)) {
            self.under = Under::Nothing;
            self.refresh();
        }
    }

    pub fn drag_edge(&mut self, edge: ResizeDirection) {
        self.shape.forget();
        let _ = self.handle.drag_resize_window(edge);
    }

    /// Hides the pointer while the person types, until it moves.
    pub fn hide_pointer(&mut self, hidden: bool) {
        if std::mem::replace(&mut self.vanished, hidden) != hidden {
            self.shape.forget();
            self.handle.set_cursor_visible(!hidden);
        }
    }

    /// The person did something: the cursor starts its blink again.
    pub fn light(&mut self) {
        self.lit = Instant::now();
        self.handle.request_redraw();
    }

    /// How large everything around the panes is drawn.
    pub fn scale(&self) -> f64 {
        self.handle.scale_factor() * self.style.interface
    }

    /// Whether the tabs show, with so many of them.
    pub fn shows_bar(&self, tabs: usize) -> bool {
        shows_bar(&self.style, tabs)
    }

    /// Whether the window has no edge of ours, since it fills its screen or somebody
    /// else draws it and takes hold of it.
    pub fn filling(&self) -> bool {
        !system::OWN_FRAME || self.style.frame != Edge::Ours || self.handle.is_maximized() || self.handle.fullscreen().is_some()
    }

    /// Where everything is.
    pub fn room(&self) -> Room {
        Room {
            size: self.size.into(),
            edged: !self.filling(),
            barred: self.barred,
            hides: self.style.full != Full::Same && self.handle.fullscreen().is_some(),
            revealed: self.revealed,
            sides: self.sides,
            drop: self.native.covered(),
            ..room(&self.style, self.handle.scale_factor(), self.cells)
        }
    }

    /// Has the bars at an edge come and go as the pointer does.
    pub fn reveal(&mut self, pointer: Option<(i32, i32)>) {
        // What is open has the pointer, and may stand at a button of the bar.
        if self.overlay.is_some() {
            return;
        }
        let shown = if self.style.full == Full::Edge { self.room().reveals(pointer) } else { None };
        if shown != self.revealed {
            self.revealed = shown;
            self.refresh();
        }
    }

    /// Whether it was drawn, so that it is known where everything is.
    pub fn drawn(&self) -> bool {
        !self.chrome.areas.is_empty()
    }

    pub fn move_list_edge(&mut self, to: i32) {
        let inside = self.room().inside();
        let wide = if self.style.side == Side::Left { to - inside.x } else { inside.right() - to };
        self.style.list = (wide as f64 / self.scale()).clamp(LEAST_LIST, MOST_LIST);
    }

    pub fn frame(&self) -> Frame {
        self.room().frame()
    }

    pub fn site(&self, area: Rect) -> Site {
        Site { area, padding: self.room().padding, beside: self.room().beside(), centered: self.style.centered, cells: self.cells, given: None, past: (0, 0) }
    }

    pub fn entitle(&mut self, title: &str) {
        if let Some(title) = self.title.give(title, Instant::now()) {
            self.handle.set_title(title);
        }
    }

    /// Has the desktop mark the window, once until the person has looked.
    pub fn call(&mut self) {
        if !self.focused && !std::mem::replace(&mut self.calls, true) {
            self.handle.request_user_attention(Some(UserAttentionType::Informational));
        }
    }

    /// Lights up a pane. More than three times a second can give people a seizure.
    pub fn flash(&mut self, pane: PaneId) {
        let now = Instant::now();
        if self.flashes.may(FLASHES, now) {
            self.flash = Some((pane, now + FLASH));
            self.refresh();
        }
    }

    /// What programs hear of the window. Where it is on the screen stays untold: Wayland says
    /// it to nobody, and elsewhere it would be wrong after each move.
    fn around(&self) -> ori_vt::terminal::Window {
        let outside = self.handle.outer_size();
        ori_vt::terminal::Window { iconified: false, places: None, outside: Some(outside.into()), screen: self.handle.current_monitor().map(|m| m.size().into()) }
    }

    /// Puts the panes of the active tab in their places.
    pub fn arrange(&mut self, tab: &Tab, consoles: &mut Consoles, text: &Text) -> Result<()> {
        self.cells = text.cells(self.font_size * self.handle.scale_factor() as f32, self.style.line_height);
        self.layout = tab.layout(&self.frame());
        let shown = self.layout.shown().filter_map(|(id, area)| Some((tab.panes().into_iter().find(|p| p.id == id)?, area)));
        let (mut result, mut title) = (Ok(()), None);
        let mut strips = Vec::new();
        let around = self.around();
        for (pane, area) in shown {
            let Some(console) = consoles.get_mut(&pane.content) else { continue };
            let mut site = Site { given: tab.given(pane.id), ..self.site(area) };
            if console.steps != 0.0 {
                let size = crate::panecare::size(self.font_size, console.steps);
                site.cells = text.cells(size * self.handle.scale_factor() as f32, self.style.line_height);
            }
            (console.news, console.done) = (false, None);
            // One that fails must not keep the others from their places.
            result = result.and(console.settle(site));
            console.stand_in(around);
            if self.style.scrollbar != Shows::Never {
                let was = self.strips.iter_mut().find(|s| s.pane == pane.id);
                let (live, bar) = was.map_or((false, None), |s| (s.live, s.bar.take()));
                strips.push(Strip { pane: pane.id, rect: console.strip(), live, bar });
            }
            if pane.id == tab.focused() {
                title = Some(tab.name().unwrap_or(console.title()).to_string());
            }
        }
        if let Some(title) = title {
            self.entitle(&title);
        }
        self.strips = strips;
        self.refresh();
        result
    }

    /// Where a floating pane is, if it shows.
    pub fn float(&self, id: FloatId) -> Option<Rect> {
        self.layout.floats.iter().find(|f| f.id == id).map(|f| f.rect)
    }

    pub fn area(&self, area: Area) -> Option<quad::Rect> {
        self.chrome.areas.iter().find(|(a, _)| *a == area).map(|(_, r)| *r)
    }

    /// What is at a point of the window.
    pub fn at(&self, x: i32, y: i32) -> Under {
        let (size, room) = (self.size, self.room());
        let reach = room.pixels(REACH);
        if room.edged {
            // The bar at the edge is not to be missed for it.
            let bar = self.overlay.is_none() && self.strip_at(&self.layout, x, y).is_some();
            let reach = if bar { room.pixels(chrome::LINE) } else { reach };
            let near = |at: i32, length: u32| if at < reach { -1 } else { i32::from(at >= length as i32 - reach) };
            use ResizeDirection as D;
            let edge = match (near(x, size.width), near(y, size.height)) {
                (-1, -1) => Some(D::NorthWest),
                (0, -1) => Some(D::North),
                (1, -1) => Some(D::NorthEast),
                (-1, 0) => Some(D::West),
                (1, 0) => Some(D::East),
                (-1, 1) => Some(D::SouthWest),
                (0, 1) => Some(D::South),
                (1, 1) => Some(D::SouthEast),
                _ => None,
            };
            if let Some(edge) = edge {
                return Under::Edge(edge);
            }
        }
        if self.overlay.is_some() {
            // It has the pointer too, wherever that is.
            return self.over.at(x, y).map_or(Under::Nothing, |a| Under::Area(*a));
        }
        let tabs = room.bars().tabs;
        if room.along() == Axis::Column && room.barred && (tabs.y..tabs.bottom()).contains(&y) {
            // Most of its reach is over the panes, not over the crosses of the tabs.
            let (edge, line) = (room.list_edge(), room.pixels(chrome::LINE));
            let (before, after) = if room.side == Side::Left { (line, reach) } else { (reach, line) };
            if (edge - before..edge + after).contains(&x) {
                return Under::ListEdge;
            }
        }
        if let Some(area) = self.chrome.at(x, y) {
            return Under::Area(*area);
        }
        let (corner, mut layout) = (room.pixels(CORNER), &self.layout);
        for float in self.layout.floats.iter().rev() {
            if let Some(grip) = Edges::at(float.rect, reach, corner, (x, y)) {
                return Under::Float(float.id, grip);
            }
            if float.rect.contains(x, y) {
                layout = &float.layout;
                break;
            }
        }
        if layout.panes.len() > 1
            && let Some((id, _)) = layout.panes.iter().find(|(_, r)| room.grip(*r).is_some_and(|g| g.contains(x, y)))
        {
            return Under::Handle(*id);
        }
        // The nearer of two dividers that meet is the one that is hit itself.
        let divider = |by| layout.dividers.iter().find(|d| grown(d.rect, by).contains(x, y)).copied();
        if divider(0).is_none()
            && let Some(pane) = self.strip_at(layout, x, y)
        {
            return Under::Scrollbar(pane);
        }
        if let Some(divider) = divider(0).or_else(|| divider(reach)).filter(|_| room.frame().area.contains(x, y)) {
            return Under::Divider(divider);
        }
        layout.panes.iter().find(|(_, r)| r.contains(x, y)).map_or(Under::Nothing, |(id, _)| Under::Pane(*id))
    }

    fn paint_chrome(&mut self, scene: &mut Scene) {
        self.lay_chrome(scene);
        // A button may have gone from under a pointer that rests, as the one for a new tab
        // does with each tab. It would stay lit until the pointer moves.
        if self.hold.is_none() {
            let under = self.under.settled(self.at(self.pointer.0 as i32, self.pointer.1 as i32));
            if under != self.under {
                self.under = under;
                // Once only: what is lit does not decide where things are.
                self.lay_chrome(scene);
            }
        }
    }

    fn lay_chrome(&mut self, scene: &mut Scene) {
        let Some(window) = scene.session.window(self.id) else { return };
        let front = Front {
            window,
            room: self.room(),
            buttons: self.native.buttons(&self.handle, self.style.frame == Edge::Ours),
            layout: &self.layout,
            under: self.under,
            hold: self.hold.map(|h| h.1),
            mark: self.mark,
            pointer: self.pointer.1 as i32,
            preedit: &self.preedit,
            covered: self.overlay.is_some(),
            scrolled: &self.scrolled,
        };
        let lines = std::iter::once(None).chain(self.layout.floats.iter().map(Some)).map(|f| painting::plain(front.lines(scene, f)).collect()).collect();
        let (pieces, scale) = (front.pieces(scene), front.room.scale);
        self.lines = lines;
        self.chrome.quads.clear();
        self.chrome.areas.clear();
        self.chrome.cursor = None;
        painting::draw(&pieces, scale, scene.text, &mut self.scrolled, &mut self.chrome);
        // Only now is it known how wide the tabs are.
        let thick = 2 * self.room().frame().divider;
        outline_held(&mut self.chrome, self.held, thick as i32, scene.theme.chrome.accent);
        self.native.maximizes_at(self.chrome.areas.iter().find(|a| a.0 == Area::Button("window.maximize")).map(|a| a.1));
        self.paint_overlay(scene);
        self.painted = Some(scene.text.generation());
    }

    fn paint_overlay(&mut self, scene: &mut Scene) {
        self.over = Painted::default();
        let room = self.room();
        let (scale, inside, top) = (room.scale, room.inside(), room.frame().area.y);
        let Some(overlay) = &mut self.overlay else { return };
        let pixels = |length| room.pixels(length);
        let margin = pixels(painting::OVERLAY);
        let y = top + margin;
        let colors = &scene.theme.chrome;
        let centred = |width: i32, y, height| quad::Rect { x: inside.x + (inside.width as i32 - width) / 2, y, width, height };
        if let Open::Settings(screen) = &mut overlay.open {
            let full = pixels(screen::SIZE.0).min(inside.width as i32 - 2 * margin).max(1);
            let room = inside.bottom() - margin - y;
            let area = centred(full, y, pixels(screen::SIZE.1).min(room).max(1));
            let hover = if let Under::Area(area) = self.under { Some(area) } else { None };
            let view = screen.view(colors, hover, &self.preedit, full as f64 / scale, &mut Ruler { text: scene.text, scale });
            paint(&view, area, colors.surface, scale, scene.text, &mut self.over);
            screen.painted(self.over.offset);
        }
        let below = if overlay.screen().is_some() { y + 2 * margin } else { y };
        if let Open::Theme(making) = &mut overlay.open {
            // At the side, so that the panes and the tabs are seen in the colours.
            let area = inside.width.min(pixels(look::WIDTH) as u32);
            let area = quad::Rect { x: inside.right() - area as i32, y: top, width: area as i32, height: inside.bottom() - top };
            let hover = if let Under::Area(area) = self.under { Some(area) } else { None };
            let hover = if let Some(Area::Theme(spot)) = hover { Some(spot) } else { None };
            let view = making.view(colors, hover, &self.preedit, &|spot| spot.map_or(Area::Panel, Area::Theme), &mut Ruler { text: scene.text, scale });
            paint(&view, area, colors.surface, scale, scene.text, &mut self.over);
            return making.painted(self.over.offset);
        }
        let Some(picker) = overlay.picker_mut() else { return };
        let width = pixels(picker.width()).min(inside.width as i32 - 2 * margin).max(1);
        let height = picker.fit(inside.bottom() - margin - below, scale);
        let view = picker.view(colors, &self.preedit, &mut Ruler { text: scene.text, scale });
        let place = match picker.place {
            Some(place) => painting::beside(place, (width, height), inside),
            None => centred(width, below, height),
        };
        paint(&view, place, colors.surface, scale, scene.text, &mut self.over);
    }

    /// Opens and closes the picture of a tab as the pointer rests and moves on.
    /// Says whether that changed, and gives the time to look again.
    fn rest(&mut self, active: TabId, now: Instant) -> (bool, Option<Instant>) {
        let on = match self.under {
            // What is open over the panes, as the menu of that tab, is not to be covered.
            Under::Area(Area::Tab(id) | Area::CloseTab(id)) if self.preview && id != active && self.hold.is_none() && self.overlay.is_none() => Some(id),
            _ => None,
        };
        self.rests = on.map(|id| self.rests.filter(|r| r.0 == id).unwrap_or((id, now)));
        let ripe = |since: Instant| self.pictured.is_some() || now >= since + REST_ON_TAB;
        let pictured = self.rests.filter(|(_, since)| ripe(*since)).map(|(id, _)| id);
        let waits = self.rests.filter(|_| pictured.is_none()).map(|(_, since)| since + REST_ON_TAB);
        (std::mem::replace(&mut self.pictured, pictured) != pictured, waits)
    }

    /// Adds the picture of a tab, under its place in the bar: the same text, set
    /// as small as it has to be.
    fn picture(&mut self, tab: &Tab, scene: &mut Scene) {
        let (Some(at), scale) = (self.area(Area::Tab(tab.id())), self.scale()) else { return };
        let room = self.room();
        let (frame, inside) = (room.frame(), room.inside());
        let shrunk = (PICTURE * scale / frame.area.width as f64).min(0.5);
        let cells = scene.text.cells((self.font_size as f64 * scale * shrunk) as f32, self.style.line_height);
        // Cells are whole pixels, so the two directions shrink a little apart.
        let (across, down) = (cells.width as f64 / self.cells.width as f64, cells.height as f64 / self.cells.height as f64);
        let border = room.pixels(chrome::LINE);
        let (width, height) = ((frame.area.width as f64 * across) as i32, (frame.area.height as f64 * down) as i32);
        let (width_all, height_all) = (width + 2 * border, height + room.pixels(chrome::CARD));
        let (x, y) = match self.style.side {
            Side::Top => (at.x, at.y + at.height + border),
            Side::Bottom => (at.x, at.y - height_all - border),
            Side::Left => (at.x + at.width + 2 * border, at.y),
            Side::Right => (at.x - width_all - 2 * border, at.y),
        };
        let area = quad::Rect { x: x.min(inside.right() - width_all).max(inside.x), y: y.min(inside.bottom() - height_all).max(inside.y), width: width_all, height: height_all };
        let panes = tab.panes();
        let (mut title, mut detail) = (String::new(), String::new());
        if let Some(console) = panes.iter().find(|p| p.id == tab.focused()).and_then(|p| scene.consoles.get(&p.content)) {
            title = console.title().into();
            detail = console.whereabouts().map_or(console.program.clone(), |d| format!("{}  {}", console.program, d.display()));
        }
        let mut card = Painted::default();
        let colors = &scene.theme.chrome;
        paint(&chrome::card(colors, height as f64 / scale, &title, &detail), area, colors.surface, scale, scene.text, &mut card);
        self.quads.append(&mut card.quads);
        let whole = quad::Rect { x: area.x + border, y: area.y + border, width, height };
        self.quads.push(Quad::solid(whole, colors.border));
        let (x, y) = (|x: i32| whole.x + ((x - frame.area.x) as f64 * across) as i32, |y: i32| whole.y + ((y - frame.area.y) as f64 * down) as i32);
        let (shown, mut top) = (tab.layout(&frame), 0);
        for (id, rect) in shown.shown() {
            // The edge of each float comes before its first pane, over what is under it.
            if let Some(float) = shown.floats.get(top).filter(|f| f.layout.panes.first().is_some_and(|p| p.0 == id)) {
                let r = float.rect;
                self.quads.push(Quad::solid(quad::Rect { x: x(r.x) - border, y: y(r.y) - border, width: x(r.right()) - x(r.x) + 2 * border, height: y(r.bottom()) - y(r.y) + 2 * border }, colors.border_strong));
                top += 1;
            }
            let Some(console) = panes.iter().find(|p| p.id == id).and_then(|p| scene.consoles.get_mut(&p.content)) else { continue };
            let clip = quad::Rect { x: x(rect.x), y: y(rect.y), width: x(rect.right()) - x(rect.x), height: y(rect.bottom()) - y(rect.y) };
            let (area, corner) = (console.site.area, console.site.corner());
            let from = |corner: i32, area: i32| ((corner - area) as f64 * across) as i32;
            let own = if console.steps == 0.0 { cells } else { scene.text.cells((crate::panecare::size(self.font_size, console.steps) as f64 * scale * shrunk) as f32, self.style.line_height) };
            console.pane.screen().build(scene.text, &own);
            console.pane.screen().draw((clip.x + from(corner.0, area.x), clip.y + from(corner.1, area.y)), clip, 255, &mut self.quads);
        }
    }

    /// The quads of the whole window. Says whether anything is new.
    fn compose(&mut self, scene: &mut Scene) -> bool {
        let Some(tab) = scene.session.window(self.id).map(|w| w.active()) else { return false };
        let now = Instant::now();
        let phase = now.duration_since(self.lit).as_millis() / self.style.blink.as_millis();
        let lively = self.focused && now.duration_since(self.lit) < REST;
        let all = tab.panes();
        let shown: Vec<_> = self.layout.shown().filter_map(|(id, rect)| Some((all.iter().find(|p| p.id == id)?, rect))).collect();
        let (mut changed, mut blinks) = (std::mem::take(&mut self.stale) | std::mem::take(&mut self.moving), false);
        self.deadline = None;
        let through = self.style.through.then(|| self.ground()).filter(|g| *g < u8::MAX);
        for (pane, _) in &shown {
            let Some(console) = scene.consoles.get_mut(&pane.content) else { continue };
            let typed = console.pane.finding.as_ref().is_some_and(|f| f.typing);
            let focused = self.focused && self.overlay.is_none() && pane.id == tab.focused() && !typed;
            let blinking = lively && console.pane.blinks(focused);
            blinks |= blinking;
            console.pane.thicken((self.style.cursor_thickness * self.handle.scale_factor()).round() as i32);
            console.pane.let_through(through);
            let look = Look { focused, preedit: if focused { &self.preedit } else { "" }, blink: !blinking || phase.is_multiple_of(2), contrast: self.style.contrast };
            let glides = console.glide(now);
            self.deadline = self.deadline.into_iter().chain(glides).min();
            let (new, held) = console.pane.copy(look, now);
            changed |= new;
            // What a program holds back is not on show yet, nor where its cursor is.
            changed |= held.is_none() && console.go_along();
            if std::mem::take(&mut console.pane.lost) {
                self.painted = None;
                changed = true;
            }
            if let Some(finding) = &mut console.pane.finding {
                if finding.news() {
                    self.painted = None;
                    changed = true;
                }
                let more = finding.wants().then_some(now);
                self.deadline = self.deadline.into_iter().chain(more).min();
            }
            self.deadline = self.deadline.into_iter().chain(held).min();
        }
        changed |= !self.strips.is_empty() && self.follow_bars(&shown, scene.consoles, scene.theme, now);
        let (turned, waits) = self.rest(tab.id(), now);
        changed |= turned;
        self.deadline = self.deadline.into_iter().chain(waits).min();
        changed |= self.flash.take_if(|f| f.1 <= now).is_some();
        self.deadline = self.deadline.into_iter().chain(self.flash.map(|f| f.1)).min();
        let pictured = self.pictured.and_then(|id| scene.session.tab(id));
        for pane in pictured.iter().flat_map(|t| t.panes()) {
            let Some(console) = scene.consoles.get_mut(&pane.content) else { continue };
            console.pane.let_through(through);
            let (new, held) = console.pane.copy(Look { focused: false, preedit: "", blink: true, contrast: self.style.contrast }, now);
            changed |= new;
            self.deadline = self.deadline.into_iter().chain(held).min();
        }
        if blinks {
            self.deadline = self.deadline.into_iter().chain([self.lit + self.style.blink * (phase as u32 + 1)]).min();
        }
        if !changed {
            return false;
        }
        // Whether what is typed goes to other panes too, which are as much in use as the one with the focus.
        let joined = all.iter().any(|p| p.id == tab.focused() && scene.together.contains(&p.content));
        // An overflowing atlas is emptied, and the frame made once more.
        for _ in 0..2 {
            for (pane, _) in &shown {
                if let Some(console) = scene.consoles.get_mut(&pane.content) {
                    console.pane.screen().build(scene.text, &console.site.cells);
                }
            }
            if self.painted != Some(scene.text.generation()) {
                self.paint_chrome(scene);
            }
            self.quads.clear();
            let size = self.size;
            let whole = quad::Rect { x: 0, y: 0, width: size.width as i32, height: size.height as i32 };
            // Nothing solid may lie under what shows through, and what nobody sees is not painted.
            // A new pane whose program holds its output back does not paint its place yet.
            let through = self.ground();
            let bottom = &self.layout.panes;
            let mut paints = |id| shown.iter().find(|(p, _)| p.id == id).and_then(|(p, _)| scene.consoles.get_mut(&p.content)).is_some_and(|c| c.pane.screen().is_made());
            let mut panes = bottom.clone();
            panes.retain(|p| through < u8::MAX || paints(p.0));
            let around = whole.without(panes.iter().map(|p| quad_rect(p.1)));
            self.quads.extend(around.into_iter().map(|r| Quad::solid(r, scene.theme.chrome.base)));
            let (picture, ground) = self.picture_under(through, scene);
            self.quads.extend(picture);
            // What floats lies over the panes and their lines, and under the bars.
            let layers = std::iter::once((None, &self.layout)).chain(self.layout.floats.iter().map(|f| (Some(f.rect), &f.layout)));
            for ((float, layout), lines) in layers.zip(&self.lines) {
                self.quads.extend(float.map(|rect| Quad::solid(quad_rect(rect), scene.theme.chrome.base)));
                for (pane, rect) in shown.iter().filter(|(p, _)| layout.panes.iter().any(|l| l.0 == p.id)) {
                    if let Some(console) = scene.consoles.get_mut(&pane.content) {
                        let origin = console.site.origin();
                        // Text would show through what floats over it.
                        let ground = if float.is_some() { u8::MAX } else { ground };
                        let from = self.quads.len();
                        let whole = quad_rect(*rect);
                        let part = console.part_of(whole);
                        console.pane.screen().draw_part(origin, (part, whole), ground, &mut self.quads);
                        if self.style.fade > 0 && pane.id != tab.focused() && !(joined && scene.together.contains(&pane.content)) {
                            console.pane.screen().fade(self.style.fade, &mut self.quads[from..]);
                        }
                        if self.flash.is_some_and(|f| f.0 == pane.id) {
                            let [r, g, b] = console.pane.with(|t| t.palette().get(Slot::VisualBell).or(t.palette().get(Slot::Foreground))).unwrap_or_default();
                            self.quads.push(Quad::solid(quad_rect(*rect), [r, g, b, FLASH_COVERS]));
                        }
                    }
                    let bar = self.strips.iter().find(|s| s.pane == pane.id).and_then(|s| s.bar.as_ref());
                    self.quads.extend(bar.into_iter().flat_map(|b| &b.quads));
                }
                self.quads.extend_from_slice(lines);
            }
            self.paned = self.quads.len();
            self.quads.extend_from_slice(&self.chrome.quads);
            if let Some(tab) = pictured {
                self.picture(tab, scene);
            }
            self.quads.extend_from_slice(&self.over.quads);
            if !scene.text.make_room() {
                break;
            }
        }
        true
    }

    /// What the window shows now, drawn as if for the screen.
    pub fn capture(&mut self, scene: &mut Scene, graphics: Option<&mut Graphics>) -> Result<Shot> {
        self.stale = true;
        self.compose(scene);
        // The person has not seen it yet.
        self.stale = true;
        self.handle.request_redraw();
        let size = self.size;
        let Some(graphics) = graphics else { return Ok(software::capture(size.into(), scene.text, &self.quads)) };
        self.tell_effects(graphics.effects.as_ref(), scene.moves, scene.session, scene.consoles);
        let area = self.under_panes();
        graphics.capture(size.into(), scene.text, &self.quads, effects::layer(&mut self.motion, area, self.paned)).context("drawing the window")
    }

    pub fn draw(&mut self, scene: &mut Scene, graphics: Option<&mut Graphics>) {
        (self.asked, self.unwanted) = (None, system::is_minimized(&self.handle));
        if self.canvas.is_none() {
            return;
        }
        self.let_through(graphics.as_deref());
        let new = self.compose(scene);
        self.tell(scene, new);
        if !new {
            return;
        }
        self.tell_effects(graphics.as_ref().and_then(|g| g.effects.as_ref()), scene.moves, scene.session, scene.consoles);
        let area = self.under_panes();
        // Only the processor goes by them.
        let lines = if matches!(self.canvas, Some(Canvas::Cpu(_))) { self.lines(scene) } else { (0, 0) };
        let Some(canvas) = &mut self.canvas else { return };
        let layer = effects::layer(&mut self.motion, area, self.paned);
        match canvas.show(graphics, &self.handle, scene.text, &self.quads, lines, layer) {
            Shown::Yes => {
                self.sought.shown(self.frames, self.size);
                self.frames += 1;
                if std::mem::take(&mut self.fills) {
                    self.handle.set_fullscreen(Some(Fullscreen::Borderless(None)));
                }
            }
            // Drawn when the window comes back into view.
            Shown::Later => self.stale = true,
            Shown::Again => self.refresh(),
        }
        if let Some(cursor) = self.over.cursor.or(self.chrome.cursor) {
            self.tell_caret(cursor);
        } else if self.focused
            && let Some(tab) = scene.session.window(self.id).map(|w| w.active())
            && let Some(pane) = tab.panes().iter().find(|p| p.id == tab.focused())
            && let Some(console) = scene.consoles.get(&pane.content)
        {
            // The input method puts its list of candidates there.
            self.tell_caret(console.caret());
        }
    }

    /// Where the first line of text begins in the pane that has the keyboard, and how tall each is.
    fn lines(&self, scene: &Scene) -> (i32, i32) {
        let focused = scene.session.window(self.id).map(|w| w.active()).and_then(|tab| tab.panes().into_iter().find(|p| p.id == tab.focused()));
        let site = focused.and_then(|pane| scene.consoles.get(&pane.content)).map(|console| console.site);
        site.map_or((0, self.cells.height), |site| (site.corner().1, site.cells.height))
    }

    fn tell_caret(&mut self, at: quad::Rect) {
        if self.caret.moved(at) {
            let y = if on_x11(&self.handle) { listed_at(at, self.top, self.handle.current_monitor().map(|m| m.position().y + m.size().height as i32)) } else { at.y };
            self.handle.set_ime_cursor_area(PhysicalPosition::new(at.x, y), PhysicalSize::new(at.width, at.height));
        }
    }

    /// The system has put it there.
    pub fn moved_to(&mut self, at: PhysicalPosition<i32>) {
        if self.top.replace(at.y) != Some(at.y) {
            self.caret.forget();
        }
        self.lose_pointer();
    }

    /// Everything that can be pointed at.
    pub fn areas(&self) -> Vec<(Area, quad::Rect)> {
        self.chrome.areas.iter().chain(&self.over.areas).copied().collect()
    }

    /// Tells screen readers what changed, if there are any, now or soon.
    fn tell(&mut self, scene: &Scene, new: bool) {
        self.untold |= new;
        if !self.untold || !self.access.as_ref().is_some_and(Access::wanted) {
            return;
        }
        let now = Instant::now();
        let waits = self.access.as_ref().and_then(|a| a.waits(now));
        if waits.is_some() {
            self.deadline = self.deadline.into_iter().chain(waits).min();
            return;
        }
        let Some(window) = scene.session.window(self.id) else { return };
        let title = |tab: &Tab| tab.name().map(String::from).or_else(|| painting::title(scene, painting::focused(tab)?)).unwrap_or_default();
        let active = window.active();
        let sight = Sight {
            title: self.handle.title(),
            tabs: window.tabs().iter().map(|t| (t.id(), title(t), t.id() == active.id())).collect(),
            panes: active.panes().iter().filter(|p| self.layout.pane(p.id).is_some()).map(|p| (p.id, p.content)).collect(),
            focused: active.focused(),
            areas: self.areas(),
            size: self.size.into(),
            picker: self.overlay.as_ref().and_then(Overlay::picker),
            finding: active.panes().iter().find(|p| p.id == active.focused()).and_then(|p| scene.consoles.get(&p.content)?.pane.finding.as_deref()),
            screen: self.overlay.as_ref().and_then(Overlay::screen),
            theme: self.overlay.as_ref().and_then(Overlay::making),
            views: scene.views.all(self.id.0).collect(),
            registry: scene.registry,
        };
        if let Some(access) = &mut self.access {
            access.tell(&sight, scene, now);
            self.untold = false;
        }
    }

    pub fn state(&self, window: &ori_mux::Window, consoles: &Consoles, asleep: &std::collections::HashMap<ori_mux::ContentId, crate::restore::Was>, together: &std::collections::BTreeSet<ori_mux::ContentId>) -> Value {
        let size = self.size;
        let rect = |x: i32, y: i32, width: i32, height: i32| json!({ "x": x, "y": y, "width": width, "height": height });
        let pane = |tab: &Tab, pane: &ori_mux::Pane| {
            let mut state = consoles.get(&pane.content).map_or_else(|| json!(asleep.get(&pane.content)), |c| c.state());
            state["asleep"] = json!(asleep.contains_key(&pane.content));
            state["id"] = json!(pane.id.0);
            state["focused"] = json!(pane.id == tab.focused());
            state["scrollbar"] = json!(self.strips.iter().find(|s| s.pane == pane.id).and_then(|s| s.bar.as_ref()).map(|b| b.state()));
            state["together"] = json!(together.contains(&pane.content));
            state
        };
        let tab = |tab: &Tab| {
            json!({
                "id": tab.id().0, "name": tab.name(), "color": tab.color(), "active": tab.id() == window.active().id(), "zoomed": tab.is_zoomed(), "floats": floats::state(tab),
                "panes": tab.panes().iter().map(|p| pane(tab, p)).collect::<Vec<_>>(),
            })
        };
        json!({
            "id": self.id.0, "title": self.handle.title(), "focused": self.focused, "marked": self.mark.map(quad_rect).or_else(|| self.area(Area::Tab(self.held?))).map(|m| [m.x, m.y, m.width, m.height]), "frames": self.frames, "on_gpu": matches!(self.canvas, Some(Canvas::Gpu(_))), "scale": self.handle.scale_factor(), "font_size": self.font_size,
            "position": self.handle.outer_position().ok().map(|p| [p.x, p.y]), "width": size.width, "height": size.height, "cell": { "width": self.cells.width, "height": self.cells.height },
            "pointer_hidden": self.vanished,
            "overlay": self.overlay.as_ref().map(Overlay::state),
            "pictured": self.pictured.map(|t| t.0),
            "tabs": window.tabs().iter().map(tab).collect::<Vec<_>>(),
            "dividers": self.layout.dividers.iter().map(|d| rect(d.rect.x, d.rect.y, d.rect.width as i32, d.rect.height as i32)).collect::<Vec<_>>(),
            "areas": self.chrome.areas.iter().chain(&self.over.areas).map(|(a, r)| (a.name(), rect(r.x, r.y, r.width, r.height))).collect::<serde_json::Map<_, _>>(),
        })
    }
}

/// Where the input method was told that the cursor is. It puts its list there.
#[derive(Default)]
pub struct Caret(Option<quad::Rect>);

impl Caret {
    /// Whether that is news. On Wayland each word of it is answered, which wakes the app.
    fn moved(&mut self, to: quad::Rect) -> bool {
        self.0.replace(to) != Some(to)
    }

    /// It has forgotten, or is another one now.
    pub fn forget(&mut self) {
        self.0 = None;
    }
}

fn on_x11(window: &Handle) -> bool {
    window.window_handle().is_ok_and(|h| matches!(h.as_raw(), RawWindowHandle::Xlib(_)))
}

/// How many lines a list of candidates mostly takes at the least.
const LISTED: i32 = 8;

/// The height at which an input method of X11 is to begin its list. It hears of a point and not of
/// a line, so below the line is where the list hides nothing. Close to the end of the screen it
/// puts the list above that point instead, which then has to be the top of the line.
fn listed_at(line: quad::Rect, top: Option<i32>, screen: Option<i32>) -> i32 {
    let below = line.y + line.height;
    let room = top.zip(screen).map(|(top, screen)| screen - top - below);
    if room.is_some_and(|room| room < LISTED * line.height) { line.y } else { below }
}

/// What the system was told that the pointer looks like.
#[derive(Default)]
pub struct Shape(Option<CursorIcon>);

impl Shape {
    /// Whether that is news. Wayland and Windows are given each word of it anew, for every
    /// move of the pointer.
    fn changed(&mut self, to: CursorIcon) -> bool {
        self.0.replace(to) != Some(to)
    }

    /// The system may show another by now.
    pub fn forget(&mut self) {
        self.0 = None;
    }
}

/// Takes what an input method is composing, and says whether that is news. On Wayland an empty
/// text also answers what it is told, and if that had a picture drawn there would be no end.
pub fn composes(preedit: &mut String, text: String) -> bool {
    let news = *preedit != text;
    *preedit = text;
    news
}

/// Whether this comes from a shortcut and not from an input method. Under X11 a key that is pressed
/// while text is composed, and that the input method has no use for, comes as finished text without
/// what was held. Ctrl+Shift+C would end the program instead of copying.
pub fn is_shortcut(text: &str, mods: Mods) -> bool {
    let mut letters = text.chars();
    let control = letters.next().is_some_and(|c| c.is_control()) && letters.next().is_none();
    control && mods.has(Mods::CTRL) && [Mods::SHIFT, Mods::ALT, Mods::SUPER].iter().any(|&more| mods.has(more))
}

/// Draws around the tab that is dragged along a bar, if that bar has it in sight.
fn outline_held(bar: &mut Painted<Area>, held: Option<TabId>, thick: i32, color: quad::Rgba) {
    let place = held.and_then(|tab| bar.areas.iter().find(|a| a.0 == Area::Tab(tab)).map(|a| a.1));
    if let Some(place) = place {
        bar.quads.extend(painting::plain(painting::outline(place, thick, color).collect()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tab_that_is_dragged_is_outlined_where_it_is_and_no_other() {
        let place = |x| quad::Rect { x, y: 0, width: 100, height: 36 };
        let color = Theme::built_in().chrome.accent;
        let sides = |held| {
            let areas = vec![(Area::Tab(TabId(1)), place(0)), (Area::Tab(TabId(2)), place(100))];
            let mut bar = Painted { areas, ..Painted::default() };
            outline_held(&mut bar, held, 2, color);
            bar.quads
        };
        assert!(sides(None).is_empty(), "nothing is dragged");
        assert!(sides(Some(TabId(3))).is_empty(), "it is in another window or out of sight");
        let around = sides(Some(TabId(2)));
        assert_eq!(around.len(), 4);
        assert!(around.iter().all(|q| q.x as i32 >= 100 && q.color == color));
    }

    const SIZES: [PhysicalSize<u32>; 3] = [PhysicalSize::new(920, 758), PhysicalSize::new(900, 500), PhysicalSize::new(700, 400)];

    /// A window whose first picture is out, with a program that wanted another size since.
    fn asked() -> Asked {
        let mut asked = Asked::default();
        asked.shown(0, SIZES[0]);
        asked.wanted = Some(SIZES[1]);
        asked
    }

    #[test]
    fn a_button_that_went_from_under_a_resting_pointer_is_not_lit() {
        let (plus, menu) = (Under::Area(Area::Button("tab.new")), Under::Area(Area::Button("tab.menu")));
        assert_eq!(plus.settled(plus), plus);
        assert_eq!(plus.settled(menu), menu, "what came there is lit");
        assert_eq!(plus.settled(Under::ListEdge), Under::Nothing);
        assert_eq!(Under::Nothing.settled(plus), Under::Nothing, "a pointer that left the window lights nothing");
    }

    #[test]
    fn a_size_that_is_asked_for_outlives_the_answer_to_the_first_picture() {
        let [opening, wish, _] = SIZES;
        assert_eq!(asked().told(opening, false), Some(wish));
        let mut slow = asked();
        slow.shown(1, wish);
        assert_eq!(slow.told(opening, false), Some(wish), "the next picture was out before the answer came");
        let mut again = asked();
        again.wanted = Some(SIZES[2]);
        assert_eq!(again.told(opening, false), Some(SIZES[2]), "the last wish holds");
        assert_eq!(asked().told(wish, false), None, "it has what it wanted");
        let mut content = Asked::default();
        content.shown(0, opening);
        assert_eq!(content.told(opening, false), None, "nobody wanted anything");
    }

    #[test]
    fn a_size_that_the_person_gives_wins_over_what_was_asked_for() {
        let [opening, wish, pulled] = SIZES;
        let mut window = asked();
        assert_eq!([pulled, opening].map(|size| window.told(size, false)), [None, None], "pulled at its edge or tiled, and back");
        assert_eq!(asked().told(opening, true), None, "maximized");
        let mut old = asked();
        old.shown(1, wish);
        old.shown(2, wish);
        assert_eq!(old.told(opening, false), None, "the answer brought nothing new, and this is the person");
    }

    #[test]
    fn a_desktop_that_never_gives_the_size_is_asked_once_more_and_no_further() {
        let mut window = asked();
        let answers = [SIZES[0]; 5].map(|size| window.told(size, false));
        assert_eq!(answers, [Some(SIZES[1]), None, None, None, None]);
    }


    #[test]
    fn an_input_method_that_says_the_same_again_asks_for_no_picture() {
        let mut preedit = String::new();
        let says = ["", "", "に", "に", "にほ", "", ""].map(|text| composes(&mut preedit, text.into()));
        assert_eq!(says, [false, false, true, false, true, true, false]);
    }

    #[test]
    fn the_system_hears_of_a_shape_when_it_changes_or_may_be_lost() {
        let mut shape = Shape::default();
        let (text, hand) = (CursorIcon::Text, CursorIcon::Pointer);
        assert_eq!([text, text, hand, hand, text].map(|to| shape.changed(to)), [true, false, true, false, true]);
        shape.forget();
        assert_eq!([text, text].map(|to| shape.changed(to)), [true, false]);
    }

    #[test]
    fn an_input_method_hears_where_the_cursor_is_when_it_moved_or_when_it_is_new() {
        let mut caret = Caret::default();
        let at = |x| quad::Rect { x, y: 0, width: 8, height: 16 };
        assert_eq!([1, 1, 2, 2, 1].map(|x| caret.moved(at(x))), [true, false, true, false, true]);
        caret.forget();
        assert_eq!([1, 1].map(|x| caret.moved(at(x))), [true, false]);
    }

    #[test]
    fn a_list_of_candidates_under_x11_hides_no_line_that_is_composed() {
        let line = |y| quad::Rect { x: 0, y, width: 8, height: 20 };
        assert_eq!(listed_at(line(100), Some(50), Some(900)), 120, "below the line");
        assert_eq!(listed_at(line(800), Some(50), Some(900)), 800, "above it at the end of the screen");
        assert_eq!(listed_at(line(800), Some(-600), Some(900)), 820, "the end of the window is not the end of the screen");
        assert_eq!(listed_at(line(800), None, Some(900)), 820);
    }

    #[test]
    fn a_shortcut_while_composing_is_no_text() {
        let (ctrl, shift, alt) = (Mods::CTRL.0, Mods::SHIFT.0, Mods::ALT.0);
        assert!(is_shortcut("\x03", Mods(ctrl | shift)) && is_shortcut("\x14", Mods(ctrl | alt)));
        assert!(!is_shortcut("\x03", Mods(ctrl)), "that interrupts, as it should");
        assert!(!is_shortcut("C", Mods(ctrl | shift)) && !is_shortcut("\r", Mods(shift)) && !is_shortcut("か", Mods(ctrl | shift)));
        assert!(!is_shortcut("", Mods(ctrl | shift)) && !is_shortcut("\x03\x03", Mods(ctrl | shift)));
    }
}
