//! What a window shows: its panes, the bars around them and what is open over them, put
//! together in their order. It asks no system for anything, so all of it can be had without a
//! window. What it does not keep itself is lent to it, to each part only what that one needs.

use crate::backdrop::{self, Behind};
use crate::buttons::Controls;
use crate::chrome::{self, Area, Buttons, Sign};
use crate::commands::Handler;
use crate::console::Consoles;
use crate::effects::Move;
use crate::floats::Grip as Edges;
use crate::overlay::Open;
use crate::pace::{Rarely, sooner};
use crate::painting::{self, Front, Piece};
use crate::pane::Look;
use crate::room::{Room, grown, quad_rect};
use crate::screen;
use crate::scrollbar::{self, Grip, Strip};
use crate::settings::Style;
use crate::theme::Theme;
use crate::themes::look;
use crate::titles::{Names, Where};
use crate::views::Views;
use ori_core::Registry;
use ori_mux::{Axis, Divider, FloatId, GroupId, Layout, PaneId, Rect, Row, Side, Tab, TabId};
use ori_render::quad::{self, Quad};
use ori_render::text::Text;
use ori_ui::{Painted, Ruler, paint};
use ori_vt::palette::Slot;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use winit::window::ResizeDirection;

/// How far from a divider or the window's edge it can still be taken. Panes have
/// only padding there.
const REACH: f64 = 4.0;
/// How long a corner of a floating pane is along both of its edges.
const CORNER: f64 = 16.0;
/// Blinking ends this long after the person last did something, and with it
/// the last reason to draw. Whoever wants it always has it for as long as the
/// window has the keyboard.
const REST: Duration = Duration::from_secs(15);

/// How long the pointer rests on a tab before its picture comes. Once one is
/// open, those of other tabs come at once.
const REST_ON_TAB: Duration = Duration::from_millis(450);
/// The width of that picture in logical pixels.
const PICTURE: f64 = 320.0;

/// How long a pane that rings is lit up, how much of it that covers, of 255, and how far
/// apart two such moments are at least.
const FLASH: Duration = Duration::from_millis(120);
const FLASH_COVERS: u8 = 48;
const FLASHES: Duration = Duration::from_millis(500);

/// What the app has that a window draws from.
pub struct Scene<'a> {
    pub session: &'a ori_mux::Session,
    pub consoles: &'a mut Consoles,
    pub asleep: &'a HashMap<ori_mux::ContentId, crate::restore::Was>,
    pub theme: &'a Theme,
    pub tab_colors: &'a crate::theme::ProfileColors,
    /// How the titles of tabs are put together, for each profile that says so.
    pub tab_formats: &'a crate::titles::ProfileFormats,
    /// Whether tabs show the digits of their keys.
    pub numbers: bool,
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

impl Scene<'_> {
    pub fn names(&self) -> Names<'_> {
        Names { consoles: self.consoles, asleep: self.asleep, formats: self.tab_formats }
    }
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
    Handle(PaneId),
    Pane(PaneId),
    /// The room of the scrollbar beside its text, whether that shows or not.
    Scrollbar(PaneId),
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

    fn area(self) -> Option<Area> {
        if let Self::Area(area) = self { Some(area) } else { None }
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
    Pane(PaneId),
    Scrollbar(PaneId, Grip),
    /// Something in a pane that leads somewhere.
    Link(PaneId),
    /// A tab or pane to be dragged, and where it was pressed.
    Part(ori_mux::Part, (f64, f64)),
    /// The header of a group, with the same.
    Group(GroupId, (f64, f64)),
}

/// What all parts go by.
#[derive(Clone, Copy)]
pub struct Basis<'a> {
    pub room: Room,
    /// How many pixels a logical one has on the screen. Around the panes the room says it.
    pub scale: f64,
    /// Logical pixels.
    pub font_size: f32,
    pub style: &'a Style,
    pub layout: &'a Layout,
}

/// What the pointer does.
#[derive(Clone, Copy)]
pub struct Hand {
    pub at: (f64, f64),
    pub under: Under,
    pub hold: Option<Hold>,
    /// Where something dragged would go. Without width, it is between two tabs.
    pub mark: Option<Rect>,
    /// The tab or the group that is dragged along its bar.
    pub held: Option<Row>,
    /// The group that something dragged is in if it is let go now.
    pub joins: Option<GroupId>,
}

/// Where the keyboard goes.
#[derive(Clone, Copy)]
pub struct Typing<'a> {
    pub focused: bool,
    /// Something open over the panes has it.
    pub covered: bool,
    pub preedit: &'a str,
}

pub struct ForBars<'a> {
    /// Asked only when the bars are painted, as the system is asked in turn.
    pub buttons: &'a dyn Fn() -> Buttons,
    /// How far down each panel is.
    pub scrolled: &'a mut HashMap<u32, f64>,
    /// Whether a tab shows its picture under the pointer.
    pub previews: bool,
}

pub struct ForPanes<'a> {
    /// How much their plain ground covers, of 255.
    pub ground: u8,
    pub strips: &'a mut [Strip],
    pub behind: &'a mut Behind,
}

pub struct Lent<'a> {
    pub window: &'a ori_mux::Window,
    pub basis: Basis<'a>,
    pub hand: Hand,
    pub typing: Typing<'a>,
    pub bars: ForBars<'a>,
    pub panes: ForPanes<'a>,
    pub open: Option<&'a mut Open>,
}

/// What came of putting a picture together.
pub struct Composed {
    /// Whether it differs from the last one.
    pub new: bool,
    /// When to look again although nothing happened.
    pub again: Option<Instant>,
    /// Whatever is under the pointer now, as the bars may have moved below it.
    pub under: Under,
    /// Whether the bars were painted.
    pub bars: bool,
}

pub struct Picture {
    pub quads: Vec<Quad>,
    /// How many of the quads are of the panes, and what is under them.
    pub paned: usize,
    pub chrome: Painted<Area>,
    pub over: Painted<Area>,
    /// The lines between the panes, and then those of each floating pane. They lie under
    /// the pane that floats over them.
    lines: Vec<Vec<Quad>>,
    painted: Fresh,
    /// The next one is new even if no grid changed.
    pub stale: bool,
    /// An effect is not at its end yet.
    pub moving: bool,
    /// Blinking is counted from here, so that typing shows the cursor.
    pub lit: Instant,
    /// The pane that is lit up, and until when.
    flash: Option<(PaneId, Instant)>,
    flashes: Rarely,
    /// The hidden tab under the pointer, and since when.
    rests: Option<(TabId, Instant)>,
    /// The tab whose picture is open.
    pub pictured: Option<TabId>,
}

/// The glyphs that each part was painted with, unless it has to be done again.
#[derive(Default)]
struct Fresh {
    bars: Option<u64>,
    over: Option<u64>,
}

impl Picture {
    pub fn new(now: Instant) -> Self {
        Self {
            quads: Vec::new(),
            paned: 0,
            chrome: Painted::default(),
            over: Painted::default(),
            lines: Vec::new(),
            painted: Fresh::default(),
            stale: true,
            moving: false,
            lit: now,
            flash: None,
            flashes: Rarely::default(),
            rests: None,
            pictured: None,
        }
    }

    pub fn refresh_bars(&mut self) {
        self.painted.bars = None;
        self.stale = true;
    }

    pub fn refresh_overlay(&mut self) {
        self.painted.over = None;
        self.stale = true;
    }

    /// Whether that is a part of what is open over the panes, as it was painted last.
    pub fn is_over(&self, under: Under) -> bool {
        matches!(under, Under::Area(area) if self.over.areas.iter().any(|(a, _)| *a == area))
    }

    /// Lights up a pane, and says whether it does. More than three times a second can give
    /// people a seizure.
    pub fn flash(&mut self, pane: PaneId, now: Instant) -> bool {
        let may = self.flashes.may(FLASHES, now);
        if may {
            self.flash = Some((pane, now + FLASH));
        }
        may
    }

    pub fn area(&self, area: Area) -> Option<quad::Rect> {
        self.chrome.areas.iter().find(|(a, _)| *a == area).map(|(_, r)| *r)
    }

    /// Everything that can be pointed at.
    pub fn areas(&self) -> impl Iterator<Item = (Area, quad::Rect)> {
        self.chrome.areas.iter().chain(&self.over.areas).copied()
    }

    /// What is at a point of the window.
    pub fn at(&self, basis: &Basis, covered: bool, strips: &[Strip], (x, y): (i32, i32)) -> Under {
        let (size, room) = (basis.room.size, &basis.room);
        let reach = room.pixels(REACH);
        if room.edged {
            // The bar at the edge is not to be missed for it.
            let bar = !covered && scrollbar::strip_at(strips, basis.layout, x, y).is_some();
            let reach = if bar { room.pixels(chrome::LINE) } else { reach };
            let near = |at: i32, length: u32| if at < reach { -1 } else { i32::from(at >= length as i32 - reach) };
            use ResizeDirection as D;
            let edge = match (near(x, size.0), near(y, size.1)) {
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
        if covered {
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
        let (corner, mut layout) = (room.pixels(CORNER), basis.layout);
        for float in basis.layout.floats.iter().rev() {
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
            && let Some(pane) = scrollbar::strip_at(strips, layout, x, y)
        {
            return Under::Scrollbar(pane);
        }
        if let Some(divider) = divider(0).or_else(|| divider(reach)).filter(|_| room.frame().area.contains(x, y)) {
            return Under::Divider(divider);
        }
        layout.panes.iter().find(|(_, r)| r.contains(x, y)).map_or(Under::Nothing, |(id, _)| Under::Pane(*id))
    }

    /// Paints the bars and what is open over the panes, each only if it has to be. Says whether
    /// the bars were.
    fn paint_chrome(&mut self, lent: &mut Lent, scene: &mut Scene) -> bool {
        let now = Some(scene.text.generation());
        let (mut bars, over) = (self.painted.bars != now, self.painted.over != now);
        if !bars && !over {
            return false;
        }
        let lit_over = self.is_over(lent.hand.under);
        if bars {
            self.paint_bars(lent, scene);
        }
        if over {
            self.over = paint_overlay(&lent.basis, lent.open.as_deref_mut(), lent.hand.under.area(), lent.typing.preedit, scene);
        }
        // A button may have gone from under a pointer that rests, as the one for a new tab
        // does with each tab. It would stay lit until the pointer moves.
        if lent.hand.hold.is_none() {
            let at = (lent.hand.at.0 as i32, lent.hand.at.1 as i32);
            let under = lent.hand.under.settled(self.at(&lent.basis, lent.typing.covered, lent.panes.strips, at));
            if under != lent.hand.under {
                lent.hand.under = under;
                // Once only: what is lit does not decide where things are.
                if bars || !lit_over {
                    self.paint_bars(lent, scene);
                    bars = true;
                }
                if lent.open.is_some() {
                    self.over = paint_overlay(&lent.basis, lent.open.as_deref_mut(), under.area(), lent.typing.preedit, scene);
                }
            }
        }
        self.painted = Fresh { bars: now, over: now };
        bars
    }

    fn paint_bars(&mut self, lent: &mut Lent, scene: &mut Scene) {
        let (basis, hand) = (&lent.basis, &lent.hand);
        let front = Front {
            window: lent.window,
            room: basis.room,
            buttons: (lent.bars.buttons)(),
            layout: basis.layout,
            under: hand.under,
            hold: hand.hold,
            mark: hand.mark.filter(|mark| !is_gap(mark)),
            held: hand.held,
            joins: hand.joins,
            pointer: hand.at.1 as i32,
            preedit: lent.typing.preedit,
            covered: lent.typing.covered,
            scrolled: lent.bars.scrolled,
        };
        let lines = std::iter::once(None).chain(basis.layout.floats.iter().map(Some)).map(|f| painting::plain(front.lines(scene, f)).collect()).collect();
        let pieces = front.pieces(scene);
        self.lines = lines;
        self.chrome.quads.clear();
        self.chrome.areas.clear();
        self.chrome.cursor = None;
        painting::draw(&pieces, basis.room.scale, scene.text, lent.bars.scrolled, &mut self.chrome);
        // Only now is it known how wide the tabs are.
        let held = held(&self.chrome, lent.window, hand, basis.room.side, basis.room.frame().divider as i32);
        let color = hand.joins.and_then(|id| lent.window.group(id)).map(|group| painting::group_color(scene.theme, group));
        let mut pieces: Vec<_> = held.strip.zip(color).map(|(strip, color)| Piece::Fill(strip, color)).into_iter().collect();
        pieces.extend(held.frame.into_iter().flat_map(|place| painting::outline(place, 2 * basis.room.frame().divider as i32, scene.theme.chrome.accent)));
        self.chrome.quads.extend(painting::plain(pieces));
    }

    /// Opens and closes the picture of a tab as the pointer rests and moves on.
    /// Says whether that changed, and gives the time to look again.
    fn rest(&mut self, on: Option<TabId>, now: Instant) -> (bool, Option<Instant>) {
        self.rests = on.map(|id| self.rests.filter(|r| r.0 == id).unwrap_or((id, now)));
        let ripe = |since: Instant| self.pictured.is_some() || now >= since + REST_ON_TAB;
        let pictured = self.rests.filter(|(_, since)| ripe(*since)).map(|(id, _)| id);
        let waits = self.rests.filter(|_| pictured.is_none()).map(|(_, since)| since + REST_ON_TAB);
        (std::mem::replace(&mut self.pictured, pictured) != pictured, waits)
    }

    /// Adds the picture of a tab, under its place in the bar: the same text, set
    /// as small as it has to be.
    fn card(&mut self, window: &ori_mux::Window, tab: &Tab, basis: &Basis, scene: &mut Scene) {
        let (room, style) = (&basis.room, basis.style);
        let (Some(at), scale) = (self.area(Area::Tab(tab.id())), room.scale) else { return };
        let (frame, inside) = (room.frame(), room.inside());
        let shrunk = (PICTURE * scale / frame.area.width as f64).min(0.5);
        let cells = scene.text.cells((basis.font_size as f64 * scale * shrunk) as f32, style.line_height);
        // Cells are whole pixels, so the two directions shrink a little apart.
        let (across, down) = (cells.width as f64 / room.cells.width as f64, cells.height as f64 / room.cells.height as f64);
        let border = room.pixels(chrome::LINE);
        let (width, height) = ((frame.area.width as f64 * across) as i32, (frame.area.height as f64 * down) as i32);
        let (width_all, height_all) = (width + 2 * border, height + room.pixels(chrome::CARD));
        let (x, y) = match style.side {
            Side::Top => (at.x, at.y + at.height + border),
            Side::Bottom => (at.x, at.y - height_all - border),
            Side::Left => (at.x + at.width + 2 * border, at.y),
            Side::Right => (at.x - width_all - 2 * border, at.y),
        };
        let area = quad::Rect { x: x.min(inside.right() - width_all).max(inside.x), y: y.min(inside.bottom() - height_all).max(inside.y), width: width_all, height: height_all };
        let panes = tab.panes();
        let title = scene.names().of(window, tab, Where::Preview);
        let console = painting::focused(tab).and_then(|c| scene.consoles.get(&c));
        let detail = console.map(|c| c.whereabouts().map_or(c.program.clone(), |d| format!("{}  {}", c.program, d.display()))).unwrap_or_default();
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
            let own = if console.steps == 0.0 { cells } else { scene.text.cells((crate::panecare::size(basis.font_size, console.steps) as f64 * scale * shrunk) as f32, style.line_height) };
            console.pane.screen().build(scene.text, &own);
            console.pane.screen().draw((clip.x + from(corner.0, area.x), clip.y + from(corner.1, area.y)), clip, 255, &mut self.quads);
        }
    }

    /// The quads of the whole window.
    pub fn compose(&mut self, mut lent: Lent, scene: &mut Scene, now: Instant) -> Composed {
        let (session, tab, basis, typing) = (scene.session, lent.window.active(), lent.basis, lent.typing);
        let phase = now.duration_since(self.lit).as_millis() / basis.style.blink.as_millis();
        let lively = typing.focused && now.duration_since(self.lit) < REST;
        let all = tab.panes();
        let shown: Vec<_> = basis.layout.shown().filter_map(|(id, rect)| Some((all.iter().find(|p| p.id == id)?, rect))).collect();
        let (mut changed, mut blinks) = (std::mem::take(&mut self.stale) | std::mem::take(&mut self.moving), false);
        let mut again = None;
        let through = basis.style.through.then_some(lent.panes.ground).filter(|g| *g < u8::MAX);
        for (pane, _) in &shown {
            let Some(console) = scene.consoles.get_mut(&pane.content) else { continue };
            let typed = console.pane.finding.as_ref().is_some_and(|f| f.typing);
            let focused = typing.focused && !typing.covered && pane.id == tab.focused() && !typed;
            let blinking = (lively || focused && basis.style.blinks_on) && console.pane.blinks(focused);
            blinks |= blinking;
            console.pane.thicken((basis.style.cursor_thickness * basis.scale).round() as i32);
            console.pane.let_through(through);
            let look = Look { focused, preedit: if focused { typing.preedit } else { "" }, blink: !blinking || phase.is_multiple_of(2), contrast: basis.style.contrast };
            sooner(&mut again, console.glide(now));
            let (new, held) = console.pane.copy(look, now);
            changed |= new;
            // What a program holds back is not on show yet, nor where its cursor is.
            changed |= held.is_none() && console.go_along();
            if std::mem::take(&mut console.pane.lost) {
                self.painted.bars = None;
                changed = true;
            }
            if let Some(finding) = &mut console.pane.finding {
                if finding.news() {
                    self.painted.bars = None;
                    changed = true;
                }
                sooner(&mut again, finding.wants().then_some(now));
            }
            sooner(&mut again, held);
        }
        if !lent.panes.strips.is_empty() {
            let lit = scrollbar::lit(&lent.hand, typing.covered);
            let (new, due) = scrollbar::follow(lent.panes.strips, (&basis.room, basis.style.scrollbar, lit), &shown, scene.consoles, scene.theme, now);
            changed |= new;
            sooner(&mut again, due);
        }
        let on = match lent.hand.under {
            // What is open over the panes, as the menu of that tab, is not to be covered.
            Under::Area(Area::Tab(id) | Area::CloseTab(id)) if lent.bars.previews && id != tab.id() && lent.hand.hold.is_none() && !typing.covered => Some(id),
            _ => None,
        };
        let (turned, waits) = self.rest(on, now);
        changed |= turned;
        sooner(&mut again, waits);
        changed |= self.flash.take_if(|f| f.1 <= now).is_some();
        sooner(&mut again, self.flash.map(|f| f.1));
        let pictured = self.pictured.and_then(|id| session.tab(id));
        for pane in pictured.iter().flat_map(|t| t.panes()) {
            let Some(console) = scene.consoles.get_mut(&pane.content) else { continue };
            console.pane.let_through(through);
            let (new, held) = console.pane.copy(Look { focused: false, preedit: "", blink: true, contrast: basis.style.contrast }, now);
            changed |= new;
            sooner(&mut again, held);
        }
        if blinks {
            sooner(&mut again, self.lit + basis.style.blink * (phase as u32 + 1));
        }
        if !changed {
            return Composed { new: false, again, under: lent.hand.under, bars: false };
        }
        // Whether what is typed goes to other panes too, which are as much in use as the one with the focus.
        let joined = all.iter().any(|p| p.id == tab.focused() && scene.together.contains(&p.content));
        let mut bars = false;
        // An overflowing atlas is emptied, and the frame made once more.
        for _ in 0..2 {
            for (pane, _) in &shown {
                if let Some(console) = scene.consoles.get_mut(&pane.content) {
                    console.pane.screen().build(scene.text, &console.site.cells);
                }
            }
            bars |= self.paint_chrome(&mut lent, scene);
            self.quads.clear();
            self.stack(&shown, (tab.focused(), joined), &basis, &mut lent.panes, scene);
            self.paned = self.quads.len();
            self.quads.extend_from_slice(&self.chrome.quads);
            if let Some(tab) = pictured {
                self.card(lent.window, tab, &basis, scene);
            }
            self.quads.extend_from_slice(&self.over.quads);
            if !scene.text.make_room() {
                break;
            }
        }
        Composed { new: true, again, under: lent.hand.under, bars }
    }

    /// Adds the panes in their layers, with what lies under them and between them. Those that are
    /// neither `focused` nor `joined` with that one are dimmed.
    fn stack(&mut self, shown: &[(&ori_mux::Pane, Rect)], (focused, joined): (PaneId, bool), basis: &Basis, panes: &mut ForPanes, scene: &mut Scene) {
        let (size, layout, style) = (basis.room.size, basis.layout, basis.style);
        let whole = quad::Rect { x: 0, y: 0, width: size.0 as i32, height: size.1 as i32 };
        // Nothing solid may lie under what shows through, and what nobody sees is not painted.
        // A new pane whose program holds its output back does not paint its place yet.
        let through = panes.ground;
        let mut paints = |id| shown.iter().find(|(p, _)| p.id == id).and_then(|(p, _)| scene.consoles.get_mut(&p.content)).is_some_and(|c| c.pane.screen().is_made());
        let mut bottom = layout.panes.clone();
        bottom.retain(|p| through < u8::MAX || paints(p.0));
        let around = whole.without(bottom.iter().map(|p| quad_rect(p.1)));
        self.quads.extend(around.into_iter().map(|r| Quad::solid(r, scene.theme.chrome.base)));
        let (picture, ground) = panes.behind.under(backdrop::under_panes(layout), through, scene);
        self.quads.extend(picture);
        // What floats lies over the panes and their lines, and under the bars.
        let layers = std::iter::once((None, layout)).chain(layout.floats.iter().map(|f| (Some(f.rect), &f.layout)));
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
                    if style.fade > 0 && pane.id != focused && !(joined && scene.together.contains(&pane.content)) {
                        console.pane.screen().fade(style.fade, &mut self.quads[from..]);
                    }
                    if self.flash.is_some_and(|f| f.0 == pane.id) {
                        let [r, g, b] = console.pane.with(|t| t.palette().get(Slot::VisualBell).or(t.palette().get(Slot::Foreground))).unwrap_or_default();
                        self.quads.push(Quad::solid(quad_rect(*rect), [r, g, b, FLASH_COVERS]));
                    }
                }
                let bar = panes.strips.iter().find(|s| s.pane == pane.id).and_then(|s| s.bar.as_ref());
                self.quads.extend(bar.into_iter().flat_map(|b| &b.quads));
            }
            self.quads.extend_from_slice(lines);
        }
    }
}

/// What is open over the panes, with what the pointer is on lit up.
fn paint_overlay(basis: &Basis, open: Option<&mut Open>, hover: Option<Area>, preedit: &str, scene: &mut Scene) -> Painted<Area> {
    let mut over = Painted::default();
    let room = &basis.room;
    let (scale, inside, top) = (room.scale, room.inside(), room.frame().area.y);
    let Some(open) = open else { return over };
    let pixels = |length| room.pixels(length);
    let margin = pixels(painting::OVERLAY);
    let y = top + margin;
    let colors = &scene.theme.chrome;
    let centred = |width: i32, y, height| quad::Rect { x: inside.x + (inside.width as i32 - width) / 2, y, width, height };
    let mut below = y;
    if let Open::Settings(screen) = open {
        let full = pixels(screen::SIZE.0).min(inside.width as i32 - 2 * margin).max(1);
        let room = inside.bottom() - margin - y;
        let area = centred(full, y, pixels(screen::SIZE.1).min(room).max(1));
        let view = screen.view(colors, hover, preedit, full as f64 / scale, &mut Ruler { text: scene.text, scale });
        paint(&view, area, colors.surface, scale, scene.text, &mut over);
        screen.painted(&over.offsets);
        below += 2 * margin;
    }
    if let Open::Theme(making) = open {
        // At the side, so that the panes and the tabs are seen in the colours.
        let area = inside.width.min(pixels(look::WIDTH) as u32);
        let area = quad::Rect { x: inside.right() - area as i32, y: top, width: area as i32, height: inside.bottom() - top };
        let hover = if let Some(Area::Theme(spot)) = hover { Some(spot) } else { None };
        let view = making.view(colors, hover, preedit, &|spot| spot.map_or(Area::Panel, Area::Theme), &mut Ruler { text: scene.text, scale });
        paint(&view, area, colors.surface, scale, scene.text, &mut over);
        making.painted(over.offsets.last().copied());
        return over;
    }
    let Some(picker) = open.picker_mut() else { return over };
    let width = pixels(picker.width()).min(inside.width as i32 - 2 * margin).max(1);
    let height = picker.fit((width, inside.bottom() - margin - below), &mut Ruler { text: scene.text, scale });
    let view = picker.view(colors, preedit, &mut Ruler { text: scene.text, scale });
    let place = match picker.place {
        Some(place) => painting::beside(place, (width, height), inside),
        None => centred(width, below, height),
    };
    paint(&view, place, colors.surface, scale, scene.text, &mut over);
    over
}

/// Whether a mark is a place between two tabs.
fn is_gap(mark: &Rect) -> bool {
    mark.width == 0 || mark.height == 0
}

/// Around those of some areas that a bar has in sight.
fn around(bar: &Painted<Area>, all: impl Iterator<Item = Area>) -> Option<quad::Rect> {
    // A tab of a group stands in from the edge of a list. Its own place is the inner one, which
    // comes last.
    let places = all.filter_map(|area| bar.areas.iter().rfind(|a| a.0 == area).map(|a| a.1));
    places.reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        quad::Rect { x, y, width: (a.x + a.width).max(b.x + b.width) - x, height: (a.y + a.height).max(b.y + b.height) - y }
    })
}

/// What is left of a place, from left to right or from the top down, with a gap to something
/// beside it or at its edge.
fn clear(place: quad::Rect, of: quad::Rect, across: bool, gap: i32) -> quad::Rect {
    let span = |r: quad::Rect| if across { (r.x, r.x + r.width) } else { (r.y, r.y + r.height) };
    let ((mut from, mut to), (first, last)) = (span(place), span(of));
    if first - from < to - last {
        from = from.max(last + gap);
    } else {
        to = to.min(first - gap);
    }
    let long = (to - from).max(0);
    if across { quad::Rect { x: from, width: long, ..place } } else { quad::Rect { y: from, height: long, ..place } }
}

/// What a bar shows of a drag: the line along the group that takes something in, and the frame
/// around what is dragged, or where it goes.
#[derive(Debug, Default, PartialEq)]
struct Held {
    strip: Option<quad::Rect>,
    frame: Option<quad::Rect>,
}

/// The two never touch, nor does the frame touch the colour of any group: lines of two colours
/// side by side look like one that is broken.
fn held(bar: &Painted<Area>, window: &ori_mux::Window, hand: &Hand, side: Side, gap: i32) -> Held {
    let thick = 2 * gap;
    let row = matches!(side, Side::Top | Side::Bottom);
    // Where the line of a group is, which is broader for the one that takes something in.
    let strip = |r: quad::Rect| match side {
        Side::Top => quad::Rect { y: r.y + r.height - thick, height: thick, ..r },
        Side::Bottom => quad::Rect { height: thick, ..r },
        Side::Left | Side::Right => quad::Rect { width: thick, ..r },
    };
    let whole = |id| around(bar, std::iter::once(Area::Group(id)).chain(window.members(id).iter().map(|t| Area::Tab(t.id()))));
    let groups = || window.groups().iter().filter_map(|g| whole(g.id()));
    let one = |area| around(bar, std::iter::once(area));
    let header = hand.joins.and_then(|id| one(Area::Group(id)));
    let joined = hand.joins.and_then(whole).map(strip);
    let frame = match (hand.held, hand.mark.filter(is_gap)) {
        (Some(Row::Header(id)), _) => whole(id),
        (Some(Row::Tab(tab)), _) => one(Area::Tab(tab)).map(|place| match joined {
            Some(strip) => header.into_iter().fold(clear(place, strip, !row, gap), |place, header| clear(place, header, row, gap)),
            None => groups().fold(place, |place, group| clear(place, group, row, gap)),
        }),
        (None, Some(mark)) => {
            let line = |mark: Rect| if row { quad::Rect { x: mark.x - gap, width: thick, ..quad_rect(mark) } } else { quad::Rect { y: mark.y - gap, height: thick, ..quad_rect(mark) } };
            // It moves on behind the header, and keeps its width.
            let place = header.into_iter().fold(line(mark), |place, header| clear(place, header, row, gap));
            let place = groups().fold(place, |place, group| clear(place, strip(group), !row, gap));
            Some(if row { quad::Rect { width: thick, ..place } } else { quad::Rect { height: thick, ..place } })
        }
        (None, None) => None,
    };
    Held { strip: joined, frame }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_between_two_tabs_has_no_width_and_is_seen_all_the_same() {
        let (session, _) = crate::tabgroup::tests::window("..");
        let hand = Hand { at: (0.0, 0.0), under: Under::Nothing, hold: None, mark: Some(Rect { x: 300, y: 1, width: 0, height: 36 }), held: None, joins: None };
        let shown = held(&Painted::default(), &session.windows()[0], &hand, Side::Top, 2);
        assert_eq!(shown, Held { strip: None, frame: Some(quad::Rect { x: 298, y: 1, width: 4, height: 36 }) });
    }

    #[test]
    fn what_is_dragged_has_a_frame_that_touches_the_colour_of_no_group() {
        const GAP: i32 = 2;
        let (session, _) = crate::tabgroup::tests::window(".aa.bcc.");
        let window = &session.windows()[0];
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            let row = matches!(side, Side::Top | Side::Bottom);
            let cell = |n: usize| if row { quad::Rect { x: 100 * n as i32, y: 0, width: 100, height: 36 } } else { quad::Rect { x: 0, y: 30 * n as i32, width: 200, height: 30 } };
            let mut bar = Painted::default();
            for (n, one) in window.rows().enumerate() {
                bar.areas.push((Area::of(one), cell(n)));
                if !row && matches!(one, Row::Tab(id) if session.tab(id).unwrap().group().is_some()) {
                    bar.areas.push((Area::of(one), quad::Rect { x: 12, width: 188, ..cell(n) }));
                }
            }
            let show = |hand: Hand| held(&bar, window, &hand, side, GAP);
            let hand = Hand { at: (0.0, 0.0), under: Under::Nothing, hold: None, mark: None, held: None, joins: None };
            let line = |r: quad::Rect, thick| match side {
                Side::Top => quad::Rect { y: r.y + r.height - thick, height: thick, ..r },
                Side::Bottom => quad::Rect { height: thick, ..r },
                Side::Left | Side::Right => quad::Rect { width: thick, ..r },
            };
            // All that has the colour of a group while something goes into one of them.
            let colored = |joins: Option<GroupId>| {
                let of = |(n, one)| match one {
                    Row::Header(id) if joins == Some(id) => Some(cell(n)),
                    Row::Header(_) => Some(line(cell(n), GAP)),
                    Row::Tab(id) => session.tab(id)?.group().map(|g| line(cell(n), if joins == Some(g) { 2 * GAP } else { GAP })),
                };
                window.rows().enumerate().filter_map(of).collect::<Vec<_>>()
            };
            let apart = |a: quad::Rect, b: quad::Rect| a.x + a.width + GAP <= b.x || b.x + b.width + GAP <= a.x || a.y + a.height + GAP <= b.y || b.y + b.height + GAP <= a.y;
            for (n, tab) in window.rows().enumerate().filter_map(|(n, one)| if let Row::Tab(id) = one { Some((n, id)) } else { None }) {
                let joins = session.tab(tab).unwrap().group();
                let shown = show(Hand { held: Some(Row::Tab(tab)), joins, ..hand });
                let frame = shown.frame.unwrap();
                assert!(colored(joins).into_iter().all(|c| apart(frame, c)), "{side:?}, row {n}: {shown:?}");
                assert_eq!(shown.strip.is_some(), joins.is_some());
                // It is still that of the whole tab, but for what keeps it apart.
                let (long, whole) = if row { (frame.width, 100) } else { (frame.height, 30) };
                assert!(long >= whole - 2 * GAP, "{side:?}, row {n}: {frame:?}");
            }
            for (n, one) in window.rows().enumerate() {
                let joins = match one {
                    Row::Header(id) => Some(id),
                    Row::Tab(id) => session.tab(id).unwrap().group(),
                };
                // The place behind each row, where something else is to go.
                let after = cell(n + 1);
                // A list has an edge of its own, on which no row begins.
                let mark = if row { Rect { x: after.x, y: 0, width: 0, height: 36 } } else { Rect { x: -2, y: after.y, width: 202, height: 0 } };
                let shown = show(Hand { mark: Some(mark), joins, ..hand });
                let frame = shown.frame.unwrap();
                assert!(colored(joins).into_iter().all(|c| apart(frame, c)), "{side:?}, behind row {n}: {shown:?}");
                assert_eq!(if row { frame.width } else { frame.height }, 2 * GAP);
                if let Row::Header(id) = one {
                    // A group is framed as one.
                    let whole = show(Hand { held: Some(one), ..hand });
                    let members = window.members(id).len() as i32;
                    let wanted = if row { quad::Rect { width: 100 * (1 + members), ..cell(n) } } else { quad::Rect { height: 30 * (1 + members), ..cell(n) } };
                    assert_eq!(whole, Held { strip: None, frame: Some(wanted) });
                }
            }
            assert_eq!(show(Hand { held: Some(Row::Tab(TabId(999))), ..hand }), Held::default(), "it is in another window or out of sight");
        }
    }

    #[test]
    fn a_button_that_went_from_under_a_resting_pointer_is_not_lit() {
        let (plus, menu) = (Under::Area(Area::Button("tab.new")), Under::Area(Area::Button("tab.menu")));
        assert_eq!(plus.settled(plus), plus);
        assert_eq!(plus.settled(menu), menu, "what came there is lit");
        assert_eq!(plus.settled(Under::ListEdge), Under::Nothing);
        assert_eq!(Under::Nothing.settled(plus), Under::Nothing, "a pointer that left the window lights nothing");
    }

    use crate::console::Site;
    use crate::console::mouse::console;
    use crate::picker::Picker;
    use crate::scrollbar::Shows;
    use crate::settings::{Bar, Edge, Full, Whose};
    use ori_mux::{ContentId, Place, Session};
    use ori_render::text::TextOptions;
    use std::cell::Cell;
    use std::collections::BTreeSet;

    /// All that a picture is made of, with programs that say what they are told to.
    struct Stage {
        session: Session,
        consoles: Consoles,
        together: BTreeSet<ContentId>,
        theme: Theme,
        text: Text,
        room: Room,
        style: Style,
        hand: Hand,
        focused: bool,
        strips: Vec<Strip>,
        open: Option<Open>,
        picture: Picture,
        /// How often it was asked what buttons the window has.
        asked: Cell<usize>,
        begun: Instant,
    }

    impl Stage {
        fn new() -> Self {
            let style = Style {
                padding: 8.0,
                centered: false,
                line_height: 1.2,
                fade: 0,
                interface: 1.0,
                frame: Edge::Ours,
                buttons: Whose::Ours,
                status: true,
                bar: Bar::Always,
                full: Full::Same,
                side: Side::Top,
                list: 200.0,
                contrast: 1.0,
                blink: Duration::from_millis(500),
                blinks_on: false,
                cursor_thickness: 0.0,
                grips: true,
                scrollbar: Shows::Never,
                scrollbar_width: 6.0,
                opacity: u8::MAX,
                through: false,
                blur: false,
            };
            let begun = Instant::now();
            Self {
                session: Session::default(),
                consoles: Consoles::default(),
                together: BTreeSet::new(),
                theme: Theme::built_in(),
                text: Text::new(TextOptions::default(), 1024),
                room: crate::room::tests::room(),
                style,
                hand: Hand { at: (500.0, 300.0), under: Under::Nothing, hold: None, mark: None, held: None, joins: None },
                focused: true,
                strips: Vec::new(),
                open: None,
                picture: Picture::new(begun),
                asked: Cell::new(0),
                begun,
            }
        }

        /// Opens a pane whose cursor stands still, unless what it says changes that.
        fn pane(&mut self, place: Place, says: &str) -> PaneId {
            let content = ContentId(self.consoles.len() as u64 + 1);
            self.consoles.insert(content, console(&format!("\x1b[2 q{says}")).0);
            self.session.open(content, place).unwrap().0
        }

        fn layout(&self) -> Layout {
            self.session.windows()[0].active().layout(&self.room.frame())
        }

        fn after(&self, milliseconds: u64) -> Instant {
            self.begun + Duration::from_millis(milliseconds)
        }

        fn compose(&mut self, milliseconds: u64) -> Composed {
            let (now, layout) = (self.after(milliseconds), self.layout());
            let window = &self.session.windows()[0];
            let had = !self.strips.is_empty();
            for (id, area) in layout.shown() {
                let console = self.consoles.get_mut(&self.session.content(id).unwrap()).unwrap();
                console.settle(Site { area, padding: self.room.padding, beside: self.room.beside(), centered: false, cells: self.room.cells, given: None, past: (0, 0) }).unwrap();
                if !had && self.style.scrollbar != Shows::Never {
                    self.strips.push(Strip { pane: id, rect: console.strip(), live: false, bar: None });
                }
            }
            let (asleep, registry, views, controls, tab_colors, tab_formats) = (HashMap::new(), Registry::default(), Views::default(), Controls::default(), Default::default(), Default::default());
            let mut scene = Scene { session: &self.session, consoles: &mut self.consoles, asleep: &asleep, theme: &self.theme, tab_colors: &tab_colors, tab_formats: &tab_formats, numbers: false, text: &mut self.text, registry: &registry, views: &views, together: &self.together, mode: None, problem: None, signs: Vec::new(), moves: Move::Changes, controls: &controls };
            let asked = &self.asked;
            let buttons = || {
                asked.set(asked.get() + 1);
                Buttons::Ours { maximized: false }
            };
            let lent = Lent {
                window,
                basis: Basis { room: self.room, scale: 1.0, font_size: 15.0, style: &self.style, layout: &layout },
                hand: self.hand,
                typing: Typing { focused: self.focused, covered: self.open.is_some(), preedit: "" },
                bars: ForBars { buttons: &buttons, scrolled: &mut HashMap::new(), previews: true },
                panes: ForPanes { ground: self.style.opacity, strips: &mut self.strips, behind: &mut Behind::new(None) },
                open: self.open.as_mut(),
            };
            self.picture.compose(lent, &mut scene, now)
        }

        fn area(&self, pane: PaneId) -> Rect {
            self.layout().shown().find(|p| p.0 == pane).unwrap().1
        }

        fn place(&self, pane: PaneId) -> quad::Rect {
            quad_rect(self.area(pane))
        }

        /// What of the picture lies in the room of a pane, without the bars and what is open.
        fn within(&self, pane: PaneId) -> Vec<Quad> {
            let area = self.area(pane);
            self.picture.quads[..self.picture.paned].iter().filter(|q| area.contains(q.x as i32, q.y as i32)).copied().collect()
        }

        fn flashing(&self) -> Option<quad::Rect> {
            self.picture.quads.iter().find(|q| q.color[3] == FLASH_COVERS).map(Quad::rect)
        }
    }

    fn a_list() -> Open {
        Open::list(Picker::new("find", Vec::new()))
    }

    #[test]
    fn a_picture_is_put_together_from_the_ground_up() {
        let mut stage = Stage::new();
        let left = stage.pane(Place::NewWindow, "left");
        let right = stage.pane(Place::Beside(left, Side::Right), &"some\r\n".repeat(100));
        let tab = stage.session.windows()[0].active().id();
        let float = stage.pane(Place::Over(tab, ori_mux::Room::new((0.4, 0.4), (0.5, 0.5))), "float");
        stage.style.scrollbar = Shows::Always;
        stage.open = Some(a_list());
        assert!(stage.picture.flash(right, stage.after(0)));
        assert!(stage.compose(0).new);

        let (picture, base, [r, g, b]) = (&stage.picture, stage.theme.chrome.base, stage.theme.ground());
        let ground = |pane| vec![Quad::solid(stage.place(pane), [r, g, b, 255])];
        let flash: Vec<_> = picture.quads.iter().filter(|q| q.color[3] == FLASH_COVERS).copied().collect();
        let bar = stage.strips.iter().find(|s| s.pane == right).and_then(|s| s.bar.as_ref()).unwrap().quads.clone();
        let under = vec![Quad::solid(quad_rect(stage.layout().floats[0].rect), base)];
        let layers = [ground(left), ground(right), flash, bar, picture.lines[0].clone(), under, ground(float), picture.lines[1].clone(), picture.chrome.quads.clone(), picture.over.quads.clone()];
        let places: Vec<_> = layers.iter().map(|layer| {
            assert!(!layer.is_empty());
            picture.quads.windows(layer.len()).position(|part| part == layer)
        }).collect();
        assert!(places.iter().all(Option::is_some) && places.is_sorted(), "{places:?}");
        assert_eq!(picture.quads[0].color, base, "what no pane covers lies under all of it");
        assert_eq!(places[8], Some(picture.paned), "effects go by where the panes end");
        assert!(picture.quads.ends_with(&picture.over.quads));
    }

    #[test]
    fn panes_are_dimmed_that_are_not_typed_into() {
        let mut stage = Stage::new();
        let first = stage.pane(Place::NewWindow, "first");
        let second = stage.pane(Place::Beside(first, Side::Right), "second");
        let third = stage.pane(Place::Beside(second, Side::Right), "third");
        stage.session.focus_pane(first).unwrap();
        let mut looks = |fade, together: &[u64]| {
            (stage.style.fade, stage.together) = (fade, together.iter().map(|id| ContentId(*id)).collect());
            stage.picture.stale = true;
            stage.compose(0);
            [first, second, third].map(|pane| stage.within(pane))
        };
        let plain = looks(0, &[]);
        let mut dimmed = |together: &[u64]| {
            let now = looks(153, together);
            [0, 1, 2].map(|i| now[i] != plain[i])
        };
        assert_eq!(dimmed(&[]), [false, true, true]);
        assert_eq!(dimmed(&[1, 2]), [false, false, true], "what is typed goes to the second too");
        assert_eq!(dimmed(&[2, 3]), [false, true, true], "it goes to the first alone");
    }

    #[test]
    fn a_pane_that_rings_is_lit_up_for_a_moment_and_not_again_at_once() {
        let mut stage = Stage::new();
        let pane = stage.pane(Place::NewWindow, "one");
        stage.compose(0);
        assert_eq!(stage.flashing(), None);
        assert!(stage.picture.flash(pane, stage.after(1000)));
        stage.picture.stale = true;
        let made = stage.compose(1000);
        assert_eq!((made.new, made.again), (true, Some(stage.after(1120))));
        assert_eq!(stage.flashing(), Some(stage.place(pane)));
        let made = stage.compose(1119);
        assert_eq!((made.new, made.again), (false, Some(stage.after(1120))));
        let made = stage.compose(1120);
        assert_eq!((made.new, made.again), (true, None));
        assert_eq!(stage.flashing(), None);
        assert!(!stage.picture.flash(pane, stage.after(1499)));
        assert!(stage.picture.flash(pane, stage.after(1500)));
    }

    #[test]
    fn a_cursor_blinks_where_the_keyboard_is_until_nobody_has_done_anything_for_a_while() {
        let mut stage = Stage::new();
        stage.pane(Place::NewWindow, "\x1b[1 q");
        for (at, new, again) in [(0, true, Some(500)), (499, false, Some(500)), (500, true, Some(1000)), (1000, true, Some(1500)), (1500, true, Some(2000)), (15000, true, None), (15500, false, None)] {
            let made = stage.compose(at);
            assert_eq!((made.new, made.again), (new, again.map(|ms| stage.after(ms))), "at {at}");
        }
        // Whoever wants it always has it on and on, but only where the keyboard is.
        stage.style.blinks_on = true;
        assert_eq!(stage.compose(60_000).again, Some(stage.after(60_500)));
        stage.focused = false;
        assert_eq!(stage.compose(61_000).again, None, "another window has the keyboard");
        (stage.focused, stage.style.blinks_on) = (true, false);
        // The next key starts it again.
        stage.picture.lit = stage.after(16000);
        assert_eq!(stage.compose(16000).again, Some(stage.after(16500)));
        stage.open = Some(a_list());
        assert_eq!(stage.compose(16000).again, None, "the list has the keyboard");
        (stage.open, stage.focused) = (None, false);
        assert_eq!(stage.compose(16000).again, None, "another window has it");
    }

    #[test]
    fn it_is_looked_at_again_when_the_first_of_several_things_is_due() {
        let mut stage = Stage::new();
        let hidden = stage.pane(Place::NewWindow, "hidden");
        let window = &stage.session.windows()[0];
        let (id, tab) = (window.id(), window.active().id());
        let shown = stage.pane(Place::Bar(id, 1), "\x1b[1 q");
        stage.compose(0);
        let area = stage.picture.area(Area::Tab(tab)).unwrap();
        stage.hand.at = ((area.x + area.width / 2) as f64, (area.y + area.height / 2) as f64);
        stage.hand.under = Under::Area(Area::Tab(tab));
        assert!(stage.picture.flash(shown, stage.after(0)));
        assert_eq!(stage.compose(0).again, Some(stage.after(120)), "it is lit up no more");
        assert_eq!(stage.compose(120).again, Some(stage.after(450)), "the picture of the tab comes");
        assert_eq!(stage.picture.pictured, None);
        let made = stage.compose(450);
        assert_eq!((made.new, made.again), (true, Some(stage.after(500))), "the cursor goes");
        assert_eq!(stage.picture.pictured, Some(tab));
        let around = |p: &Picture| p.paned + p.chrome.quads.len() + p.over.quads.len();
        assert!(stage.picture.quads.len() > around(&stage.picture), "{hidden:?} is in it");
        stage.open = Some(a_list());
        stage.compose(450);
        assert_eq!(stage.picture.pictured, None, "it would cover the list");
    }

    #[test]
    fn only_what_is_new_is_painted_and_the_system_is_asked_for_the_bars_alone() {
        let mut stage = Stage::new();
        stage.pane(Place::NewWindow, "one");
        let made = stage.compose(0);
        assert_eq!((made.new, made.bars, stage.asked.get()), (true, true, 1));
        let made = stage.compose(0);
        assert_eq!((made.new, made.bars, stage.asked.get()), (false, false, 1), "nothing happened");
        stage.consoles[&ContentId(1)].pane.tell(|t| t.advance(b" more"));
        let made = stage.compose(0);
        assert_eq!((made.new, made.bars, stage.asked.get()), (true, false, 1), "a program wrote");
        stage.open = Some(a_list());
        stage.picture.refresh_overlay();
        let made = stage.compose(0);
        assert_eq!((made.new, made.bars, stage.asked.get()), (true, false, 1), "something opened");
        assert!(!stage.picture.over.quads.is_empty());
        stage.picture.refresh_bars();
        let made = stage.compose(0);
        assert_eq!((made.new, made.bars, stage.asked.get()), (true, true, 2));
        // What it is told lies under the pointer is there no more.
        (stage.open, stage.hand.under) = (None, Under::Area(Area::Button("tab.new")));
        stage.picture.refresh_bars();
        stage.picture.refresh_overlay();
        assert_eq!(stage.compose(0).under, Under::Nothing);
        assert!(stage.picture.over.quads.is_empty());
    }
}
