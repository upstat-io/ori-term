//! One window: where its panes are, what the system says of it and is told, and getting its
//! picture onto the screen.

use crate::access::{Access, Sight};
use crate::backdrop::{Behind, under_panes};
use crate::choice::words;
use crate::chrome::Area;
use crate::effects::{self, Motion};
use crate::floats;
use crate::console::{Consoles, Site};
use crate::graphics::{Canvas, Graphics, Shown};
use crate::overlay::Overlay;
use crate::pace::{Pictures, Title, sooner};
use crate::picture::{Basis, ForBars, ForPanes, Hand, Lent, Picture, Typing};
pub use crate::picture::{Hold, Scene, Under};
use crate::room::{Room, quad_rect};
use crate::scrollbar::{Shows, Strip};
use crate::settings::{Bar, Edge, Full, LEAST_LIST, MOST_LIST, Now, Style};
use crate::system::{self, Native};
use crate::titles::Where;
use anyhow::{Context, Result};
use ori_mux::{FloatId, Frame, GroupId, Layout, PaneId, Rect, Row, Side, Tab, WindowId};
use ori_render::capture::Shot;
use ori_render::quad;
use ori_render::software;
use ori_render::text::{Cells, Text};
use ori_vt::input::{Button, Mods};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{CursorIcon, Fullscreen, ResizeDirection, UserAttentionType, Window as Handle};

/// A window whose picture is not wanted for this long cannot be seen.
const UNWANTED: Duration = Duration::from_millis(900);
/// How long a screen reader waits for the picture that tells it what is new. A window on show
/// has drawn it by then, and nothing is made twice.
const UNHEARD: Duration = Duration::from_millis(100);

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
    /// Whether a tab shows its picture under the pointer.
    pub preview: bool,
    pub focused: bool,
    pub title: Title,
    /// The one that the desktop was given last. Not every system says it when asked.
    entitled: String,
    /// It was marked for the person's attention and they have not looked since.
    pub calls: bool,
    pub preedit: String,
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
    /// The tab or the group that is dragged along this bar. It is already where letting go
    /// leaves it, and is outlined there.
    pub held: Option<Row>,
    /// The group here that something dragged is in if it is let go now.
    pub joins: Option<GroupId>,
    /// The last press, to tell a double click.
    pub pressed: Option<(Instant, Under)>,
    /// How many were shown so far.
    frames: u64,
    pub pictures: Pictures,
    /// One that is wanted waits for the screen.
    held_back: bool,
    /// What is new was laid out already, and is still to be shown.
    unseen: bool,
    /// The size of the last one.
    pictured_size: PhysicalSize<u32>,
    /// Somebody else says when the next picture is wanted.
    is_called: bool,
    pub caret: Caret,
    /// How far down the screen the window begins, on systems that tell.
    top: Option<i32>,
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
    /// What it shows, as far as it was put together.
    pub picture: Picture,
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
            pictures: Pictures::default(),
            held_back: false,
            unseen: false,
            pictured_size: PhysicalSize::default(),
            is_called: is_called(&handle),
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
            preview: settings.preview,
            focused: false,
            title: Title::default(),
            entitled: String::new(),
            calls: false,
            preedit: String::new(),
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
            joins: None,
            pressed: None,
            frames: 0,
            caret: Caret::default(),
            top: None,
            access: None,
            untold: false,
            overlay: None,
            sides: [0.0; 2],
            scrolled: HashMap::new(),
            picture: Picture::new(Instant::now()),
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

    /// Draws everything anew, the bars and what is open over the panes too. Opening and closing
    /// that needs both, as the bars look otherwise beneath it.
    pub fn refresh(&mut self) {
        self.picture.refresh_bars();
        self.refresh_overlay();
    }

    /// Something in the bars is new, and nothing in what is open over the panes.
    pub fn refresh_bars(&mut self) {
        self.picture.refresh_bars();
        self.ask();
    }

    /// Something in what is open over the panes is new, and nothing in the bars.
    pub fn refresh_overlay(&mut self) {
        self.picture.refresh_overlay();
        self.ask();
    }

    /// Something else is under the pointer now, and whatever is lit for it changes.
    pub fn point(&mut self, under: Under) -> Under {
        let before = std::mem::replace(&mut self.under, under);
        let lit = |u: &Under| matches!(u, Under::Area(_) | Under::Divider(_) | Under::ListEdge | Under::Handle(_) | Under::Scrollbar(_));
        if before != under && [before, under].iter().any(lit) {
            // A button of the bars may still be lit from before something opened.
            if self.overlay.is_some() && (!lit(&before) || self.picture.is_over(before)) { self.refresh_overlay() } else { self.refresh() }
        }
        before
    }

    fn ask(&mut self) {
        self.asked.get_or_insert_with(Instant::now);
        self.redraw();
    }

    /// Draws what is new. The chrome stays as it is.
    pub fn redraw(&mut self) {
        if self.is_read() {
            // The picture may never be wanted, and what it shows is told all the same.
            let now = Instant::now();
            self.asked.get_or_insert(now);
            sooner(&mut self.deadline, now + UNHEARD);
        }
        self.handle.request_redraw();
    }

    /// Whether a screen reader is there.
    fn is_read(&self) -> bool {
        self.access.as_ref().is_some_and(Access::wanted)
    }

    /// Whether a reader waits for what the system wants no picture of.
    pub fn is_unheard(&self) -> bool {
        self.asked.is_some() && self.is_read()
    }

    /// Tells screen readers what a picture would show now. It is still to be drawn.
    pub fn tell_undrawn(&mut self, scene: &mut Scene) {
        let new = self.compose(scene);
        self.unseen |= new;
        self.tell(scene, new);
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
        self.picture.lit = Instant::now();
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
        !self.picture.chrome.areas.is_empty()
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
        // Nothing is known yet of what a pane shows that was just taken up.
        if title.is_empty() {
            return;
        }
        if let Some(title) = self.title.give(title, Instant::now()) {
            self.handle.set_title(title);
            self.entitled = title.into();
        }
    }

    /// Gives the desktop the title that had to wait.
    pub fn entitle_in_time(&mut self, now: Instant) {
        if let Some(title) = self.title.give_waiting(now) {
            self.handle.set_title(title);
            self.entitled = title.into();
            if self.is_read() {
                self.refresh();
            }
        }
    }

    /// Has the desktop mark the window, once until the person has looked.
    pub fn call(&mut self) {
        if !self.focused && !std::mem::replace(&mut self.calls, true) {
            self.handle.request_user_attention(Some(UserAttentionType::Informational));
        }
    }

    /// Lights up a pane, unless it did so just now.
    pub fn flash(&mut self, pane: PaneId) {
        if self.picture.flash(pane, Instant::now()) {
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
        let mut result = Ok(());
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
        self.picture.area(area)
    }

    /// What is at a point of the window.
    pub fn at(&self, x: i32, y: i32) -> Under {
        let basis = Basis { room: self.room(), scale: self.handle.scale_factor(), font_size: self.font_size, style: &self.style, layout: &self.layout };
        self.picture.at(&basis, self.overlay.is_some(), &self.strips, (x, y))
    }

    /// Puts together what the window shows. Says whether anything is new.
    fn compose(&mut self, scene: &mut Scene) -> bool {
        let session = scene.session;
        let Some(window) = session.window(self.id) else { return false };
        let (room, ground) = (self.room(), self.ground());
        let (native, handle, ours) = (&self.native, &self.handle, self.style.frame == Edge::Ours);
        let lent = Lent {
            window,
            basis: Basis { room, scale: handle.scale_factor(), font_size: self.font_size, style: &self.style, layout: &self.layout },
            hand: Hand { at: self.pointer, under: self.under, hold: self.hold.map(|h| h.1), mark: self.mark, held: self.held, joins: self.joins },
            typing: Typing { focused: self.focused, covered: self.overlay.is_some(), preedit: &self.preedit },
            bars: ForBars { buttons: &|| native.buttons(handle, ours), scrolled: &mut self.scrolled, previews: self.preview },
            panes: ForPanes { ground, strips: &mut self.strips, behind: &mut self.behind },
            open: self.overlay.as_mut().map(|o| &mut o.open),
        };
        let made = self.picture.compose(lent, scene, Instant::now());
        (self.deadline, self.under) = (made.again, made.under);
        if made.bars {
            self.native.maximizes_at(self.picture.area(Area::Button("window.maximize")));
        }
        made.new
    }

    /// What the window shows now, drawn as if for the screen.
    pub fn capture(&mut self, scene: &mut Scene, graphics: Option<&mut Graphics>) -> Result<Shot> {
        self.picture.stale = true;
        self.compose(scene);
        // The person has not seen it yet.
        self.picture.stale = true;
        self.handle.request_redraw();
        let size = self.size;
        let Some(graphics) = graphics else { return Ok(software::capture(size.into(), scene.text, &self.picture.quads)) };
        self.tell_effects(graphics.effects.as_ref(), scene.moves, scene.session, scene.consoles);
        let area = under_panes(&self.layout);
        graphics.capture(size.into(), scene.text, &self.picture.quads, effects::layer(&mut self.motion, area, self.picture.paned)).context("drawing the window")
    }

    /// Whether a picture that is wanted now has to wait, for the window to be seen again or for the
    /// screen to be done with the last one. It comes by itself then. A window of another size waits
    /// for nothing: what is there no longer fits.
    pub fn holds_picture(&mut self) -> bool {
        // The driver starts after the first one, a screen reader hears what each shows, and the list
        // of an input method stands where the last one had the cursor, over whatever covers it.
        if self.covered && self.frames > 0 && self.preedit.is_empty() && !self.is_read() {
            return true;
        }
        if self.is_called || self.size != self.pictured_size {
            return false;
        }
        let until = self.pictures.waits(Instant::now());
        sooner(&mut self.deadline, until);
        self.held_back = until.is_some();
        self.held_back
    }

    /// Finds out where everything is now, if a picture that would is held back. Whoever asks for
    /// places or clicks on one goes by them, seen or not.
    pub fn lay_out(&mut self, scene: &mut Scene) {
        if !self.covered && !self.held_back {
            return;
        }
        let until = self.deadline;
        self.unseen |= self.compose(scene);
        sooner(&mut self.deadline, until);
    }

    pub fn draw(&mut self, scene: &mut Scene, graphics: Option<&mut Graphics>) {
        let begun = Instant::now();
        self.held_back = false;
        self.picture.stale |= std::mem::take(&mut self.unseen);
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
        let area = under_panes(&self.layout);
        // Only the processor goes by them.
        let lines = if matches!(self.canvas, Some(Canvas::Cpu(_))) { self.lines(scene) } else { (0, 0) };
        let Some(canvas) = &mut self.canvas else { return };
        let layer = effects::layer(&mut self.motion, area, self.picture.paned);
        match canvas.show(graphics, &self.handle, scene.text, &self.picture.quads, lines, layer) {
            Shown::Yes => {
                self.sought.shown(self.frames, self.size);
                self.frames += 1;
                self.pictured_size = self.size;
                if !self.is_called {
                    let handle = &self.handle;
                    self.pictures.shown(begun, || handle.current_monitor()?.refresh_rate_millihertz());
                }
                if std::mem::take(&mut self.fills) {
                    self.handle.set_fullscreen(Some(Fullscreen::Borderless(None)));
                }
            }
            // Drawn when the window comes back into view.
            Shown::Later => self.picture.stale = true,
            Shown::After(wait) => {
                self.picture.stale = true;
                sooner(&mut self.deadline, Instant::now() + wait);
            }
            Shown::Again => self.refresh(),
        }
        if let Some(cursor) = self.picture.over.cursor.or(self.picture.chrome.cursor) {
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
        self.picture.areas().collect()
    }

    /// Tells screen readers what changed, if there are any, now or soon.
    fn tell(&mut self, scene: &Scene, new: bool) {
        self.untold |= new;
        if !self.untold || !self.is_read() {
            return;
        }
        let now = Instant::now();
        let waits = self.access.as_ref().and_then(|a| a.waits(now));
        if waits.is_some() {
            sooner(&mut self.deadline, waits);
            return;
        }
        let Some(window) = scene.session.window(self.id) else { return };
        let title = |tab: &Tab| scene.names().of(window, tab, Where::Bar);
        let active = window.active();
        let sight = Sight {
            title: self.entitled.clone(),
            tabs: window.shown().map(|t| (t.id(), title(t), t.id() == active.id())).collect(),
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

    pub fn state(&self, window: &ori_mux::Window, consoles: &Consoles, asleep: &std::collections::HashMap<ori_mux::ContentId, crate::restore::Was>, together: &std::collections::BTreeSet<ori_mux::ContentId>, tells: &crate::console::Tells) -> Value {
        let size = self.size;
        let rect = |x: i32, y: i32, width: i32, height: i32| json!({ "x": x, "y": y, "width": width, "height": height });
        let pane = |tab: &Tab, pane: &ori_mux::Pane| {
            let mut state = consoles.get(&pane.content).map_or_else(|| json!(asleep.get(&pane.content)), |c| c.state(tells));
            state["asleep"] = json!(asleep.contains_key(&pane.content));
            state["id"] = json!(pane.id.0);
            state["focused"] = json!(pane.id == tab.focused());
            state["scrollbar"] = json!(self.strips.iter().find(|s| s.pane == pane.id).and_then(|s| s.bar.as_ref()).map(|b| b.state()));
            state["together"] = json!(together.contains(&pane.content));
            state
        };
        let tab = |tab: &Tab| tab_state(window, tab, tab.panes().iter().map(|p| pane(tab, p)).collect());
        json!({
            "id": self.id.0, "title": self.entitled, "focused": self.focused, "marked": self.mark.map(quad_rect).or_else(|| self.area(Area::of(self.held?))).map(|m| [m.x, m.y, m.width, m.height]), "frames": self.frames, "on_gpu": matches!(self.canvas, Some(Canvas::Gpu(_))), "scale": self.handle.scale_factor(), "font_size": self.font_size,
            "position": self.handle.outer_position().ok().map(|p| [p.x, p.y]), "width": size.width, "height": size.height, "cell": { "width": self.cells.width, "height": self.cells.height },
            "pointer_hidden": self.vanished,
            "overlay": self.overlay.as_ref().map(|o| o.state(tells.all)),
            "pictured": self.picture.pictured.map(|t| t.0),
            "tabs": window.tabs().iter().map(tab).collect::<Vec<_>>(),
            "dividers": self.layout.dividers.iter().map(|d| rect(d.rect.x, d.rect.y, d.rect.width as i32, d.rect.height as i32)).collect::<Vec<_>>(),
            "areas": self.picture.areas().map(|(a, r)| (a.name(), rect(r.x, r.y, r.width, r.height))).collect::<serde_json::Map<_, _>>(),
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

/// Whether pictures are no faster than the screen by themselves. Wayland asks for each, and on a Mac
/// the system hands out no more room for them. X11 and Windows take any number.
fn is_called(window: &Handle) -> bool {
    window.window_handle().is_ok_and(|h| matches!(h.as_raw(), RawWindowHandle::Wayland(_) | RawWindowHandle::AppKit(_)))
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

/// What the state of the app says of a tab, with that of its panes.
pub fn tab_state(window: &ori_mux::Window, tab: &Tab, panes: Vec<Value>) -> Value {
    let (colors, formats) = (tab.colors(), tab.formats());
    json!({
        "id": tab.id().0, "name": tab.name(), "color": tab.color(), "background": colors.back, "text_color": colors.text, "title_format": formats.local.text(), "title_format_remote": formats.remote.text(),
        "active": tab.id() == window.active().id(), "chosen": window.is_chosen(tab.id()), "zoomed": tab.is_zoomed(), "floats": floats::state(tab), "panes": panes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [PhysicalSize<u32>; 3] = [PhysicalSize::new(920, 758), PhysicalSize::new(900, 500), PhysicalSize::new(700, 400)];

    /// A window whose first picture is out, with a program that wanted another size since.
    fn asked() -> Asked {
        let mut asked = Asked::default();
        asked.shown(0, SIZES[0]);
        asked.wanted = Some(SIZES[1]);
        asked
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
