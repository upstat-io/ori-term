//! What a window shows around its panes: first decided, as a list of pieces, then drawn.

use crate::chrome::groups::GroupLook;
use crate::chrome::{self, Area, Buttons, Look, News, Status, TabLook};
use crate::console::Console;
use crate::flags;
use crate::opening::Over;
use crate::picture::{Hold, Scene, Under};
use crate::room::{Room, grown, quad_rect};
use crate::theme::{Chrome, Dress, Theme, Worn};
use crate::titles::Where;
use crate::views::{Place, Shown};
use ori_mux::{ContentId, Floating, Group, GroupId, Layout, Part, Rect, Row, Side, Tab, Window};
use ori_render::quad::{self, Quad, Rgba, opaque};
use ori_render::text::Text;
use ori_ui::{Painted, View, paint};
use std::collections::HashMap;

/// From what is open over the panes to the edges, in logical pixels.
pub const OVERLAY: f64 = 16.0;

/// Where something of this size lies at a place, all of it within the room: below and to the
/// right, or above where there is more room for it.
pub fn beside((x, y): (f64, f64), (width, height): (i32, i32), room: Rect) -> quad::Rect {
    let (x, y) = (x as i32, y as i32);
    let y = if y + height <= room.bottom() || y - room.y < height { y } else { y - height };
    quad::Rect { x: x.min(room.right() - width).max(room.x), y: y.min(room.bottom() - height).max(room.y), width, height }
}

/// One thing around or over the panes.
#[derive(Debug)]
pub enum Piece {
    View { view: Box<View<Area>>, area: quad::Rect, under: Rgba, panel: Option<u32> },
    Fill(quad::Rect, Rgba),
}

/// What of a window decides how it looks.
pub struct Front<'a> {
    pub window: &'a Window,
    pub room: Room,
    pub buttons: Buttons,
    pub layout: &'a Layout,
    pub under: Under,
    pub hold: Option<Hold>,
    pub mark: Option<Rect>,
    pub held: Option<Row>,
    pub joins: Option<GroupId>,
    /// How far down the pointer is.
    pub pointer: i32,
    pub preedit: &'a str,
    /// Whether something open over the panes has the keyboard.
    pub covered: bool,
    /// How far down each panel is.
    pub scrolled: &'a HashMap<u32, f64>,
}

/// Which program the keyboard goes to in a tab.
pub fn focused(tab: &Tab) -> Option<ContentId> {
    tab.panes().into_iter().find(|p| p.id == tab.focused()).map(|p| p.content)
}

/// Draws pieces one over the other, and keeps how far down each panel is after all.
pub fn draw(pieces: &[Piece], scale: f64, text: &mut Text, scrolled: &mut HashMap<u32, f64>, out: &mut Painted<Area>) {
    for piece in pieces {
        match piece {
            Piece::Fill(area, color) => out.quads.push(Quad::solid(*area, *color)),
            Piece::View { view, area, under, panel } => {
                out.offsets.clear();
                paint(view, *area, *under, scale, text, out);
                match (panel, out.offsets.last().copied()) {
                    (Some(panel), Some(offset)) if offset > 0.0 => drop(scrolled.insert(*panel, offset)),
                    (Some(panel), _) => drop(scrolled.remove(panel)),
                    (None, _) => {}
                }
            }
        }
    }
}

/// The quads of pieces that are plain areas.
pub fn plain(pieces: Vec<Piece>) -> impl Iterator<Item = Quad> {
    pieces.into_iter().filter_map(|p| if let Piece::Fill(area, color) = p { Some(Quad::solid(area, color)) } else { None })
}

/// The four sides of an area, drawn within it.
fn lines(rect: Rect, width: i32, color: Rgba) -> impl Iterator<Item = Piece> {
    outline(quad_rect(rect), width, color)
}

pub fn outline(r: quad::Rect, width: i32, color: Rgba) -> impl Iterator<Item = Piece> {
    let sides = [
        quad::Rect { height: width, ..r },
        quad::Rect { y: r.y + r.height - width, height: width, ..r },
        quad::Rect { width, ..r },
        quad::Rect { x: r.x + r.width - width, width, ..r },
    ];
    sides.into_iter().map(move |side| Piece::Fill(side, color))
}

/// What tells the tabs of a group from others, also where the person chose no colour.
pub fn group_color(theme: &Theme, group: &Group) -> Rgba {
    group.color().and_then(|c| theme.of_tab(c)).map_or(theme.chrome.border_strong, opaque)
}

impl Front<'_> {
    /// Everything around and over the panes, what lies on top last.
    pub fn pieces(&self, scene: &mut Scene) -> Vec<Piece> {
        let mut pieces = Vec::new();
        self.panels(scene, &mut pieces);
        self.bars(scene, &mut pieces);
        // Where it has no room of its own, no list of tabs may hide it.
        pieces.extend(self.status(scene));
        // Over everything else, and seen beside the focus outline.
        pieces.extend(self.mark.into_iter().flat_map(|mark| self.marked(mark, scene.theme.chrome.accent)));
        self.over(scene, &mut pieces);
        pieces
    }

    fn hover(&self) -> Option<Area> {
        if let Under::Area(area) = self.under { Some(area) } else { None }
    }

    /// Whether the signs are in the title bar, for want of a status bar. There they cover no
    /// text.
    fn signs_above(&self) -> bool {
        !self.room.status && self.room.bars().title.height > 0
    }

    fn tabs(&self, scene: &Scene) -> Vec<TabLook> {
        // What the person picked counts most, then what a program says, then the profile.
        let worn = |tab: &Tab| {
            let named = |color: &Option<String>| scene.theme.of_tab(color.as_deref()?);
            let console = focused(tab).and_then(|c| scene.consoles.get(&c));
            let profile = || focused(tab).and_then(|c| console.map(|c| &c.profile).or_else(|| scene.asleep.get(&c).map(|w| &w.profile)));
            // Mostly nothing is set, and then nothing is looked for.
            let usual = if scene.tab_colors.is_empty() { None } else { profile().and_then(|p| scene.tab_colors.get(p)) };
            let own = tab.colors();
            Worn {
                stripe: named(&own.stripe).or_else(|| console?.tab).or_else(|| named(&usual?.stripe)),
                back: named(&own.back).or_else(|| named(&usual?.back)),
                text: named(&own.text).or_else(|| named(&usual?.text)),
            }
        };
        // As the keys count: what is folded away has no place and no digit.
        let count = self.window.shown().count();
        let look = |(index, tab): (usize, &Tab)| {
            let panes = tab.panes();
            let news = News::of(tab, scene.consoles);
            let active = tab.id() == self.window.active().id();
            // One that is chosen stands out as one under the pointer does, and has a sign besides.
            let chosen = self.window.is_chosen(tab.id());
            let dress = Dress::new(&scene.theme.chrome, &worn(tab), active, chosen || chrome::is_on(self.hover(), tab.id()));
            TabLook {
                id: tab.id(),
                title: scene.names().of(self.window, tab, Where::Bar),
                active,
                chosen,
                news: news.is_some(),
                failed: news == Some(News::Failed),
                progress: panes.iter().find_map(|p| scene.consoles.get(&p.content)?.progress),
                dress,
                zoomed: tab.is_zoomed(),
                flags: flags::shown(panes.iter().filter_map(|p| scene.consoles.get(&p.content))).into_iter().map(|f| f.view(&dress.colors)).collect(),
                receives: panes.iter().any(|p| scene.together.contains(&p.content)),
                number: scene.numbers.then(|| chrome::digit(count, index)).flatten(),
                group: tab.group().and_then(|g| self.window.group(g)).map(|g| (g.id(), group_color(scene.theme, g))),
            }
        };
        self.window.shown().enumerate().map(look).collect()
    }

    /// The headers of the groups, each with what its folded tabs would show themselves.
    fn groups(&self, scene: &mut Scene) -> Vec<GroupLook> {
        if self.window.groups().is_empty() {
            return Vec::new();
        }
        let mut before = 0;
        let mut all = Vec::with_capacity(self.window.groups().len());
        for row in self.window.rows() {
            match row {
                Row::Tab(_) => before += 1,
                Row::Header(id) => all.extend(self.window.group(id).map(|g| self.header(scene, g, before))),
            }
        }
        all
    }

    fn header(&self, scene: &mut Scene, group: &Group, before: usize) -> GroupLook {
        let hidden: Vec<_> = self.window.members(group.id()).iter().filter(|t| !self.window.shows(t)).collect();
        let news = hidden.iter().filter_map(|t| News::of(t, scene.consoles)).max();
        let look = GroupLook {
            id: group.id(),
            name: group.name().into(),
            color: group_color(scene.theme, group),
            before,
            folded: group.is_folded(),
            hidden: hidden.len(),
            news: news.is_some(),
            failed: news == Some(News::Failed),
            receives: hidden.iter().flat_map(|t| t.panes()).any(|p| scene.together.contains(&p.content)),
            width: 0.0,
        };
        look.measured(self.room.scale, scene.text)
    }

    /// The bar at the bottom: that of a search if there is one, else the status.
    fn status(&self, scene: &Scene) -> Option<Piece> {
        let (room, colors, active) = (&self.room, &scene.theme.chrome, self.window.active());
        let console = focused(active).and_then(|c| scene.consoles.get(&c))?;
        let views = |place| scene.views.at(place, self.window.id().0).map(|s| s.view(colors, self.hover())).collect();
        let panes = active.panes();
        let over = |id| scene.consoles.get(&panes.iter().find(|p| p.id == id)?.content)?.pane.over.as_ref();
        let link = self.layout.shown().find_map(|(id, _)| over(id));
        let status = Status {
            program: console.program.clone(),
            panes: panes.len(),
            size: console.size(),
            zoomed: active.is_zoomed(),
            together: scene.together.len(),
            mode: scene.mode.map(String::from),
            signs: if self.signs_above() { Vec::new() } else { scene.signs.clone() },
            problem: scene.problem.clone(),
            directory: console.directory.as_ref().map(|d| d.display().to_string()),
            start: views(Place::StatusStart),
            end: views(Place::StatusEnd),
            link: link.map(Over::told_in_bar),
        };
        let (inside, top, height) = (room.inside(), room.bars().panes.y, room.pixels(chrome::STATUS));
        let tabs = room.bars().tabs;
        let low = if room.side == Side::Bottom && tabs.height > 0 && !room.shows_status() { tabs.y } else { inside.bottom() };
        let at = |above: bool| quad::Rect { y: if above { top } else { low - height }, height, ..room.title() };
        let piece = |view, area| Some(Piece::View { view: Box::new(view), area, under: colors.base, panel: None });
        if console.pane.finding.is_some() {
            // Without a status bar it lies over the last lines, but never over the match the
            // person is at.
            let above = (!room.status || room.hides) && below_match(console) > at(false).y;
            return piece(self.finding(scene, console, status)?, at(above));
        }
        // Hidden, it still comes for a problem or while keys mean something else, over the
        // last lines.
        let needed = status.problem.is_some() || status.mode.is_some() || !status.signs.is_empty() || link.is_some_and(Over::is_news);
        // Only where a link leads must not lie over what the pointer is on.
        let above = !room.shows_status() && status.link.is_some() && self.pointer >= low - 2 * height;
        (room.shows_status() || needed).then(|| piece(chrome::status(colors, &status), at(above)))?
    }

    fn finding(&self, scene: &Scene, console: &Console, status: Status) -> Option<View<Area>> {
        let (colors, finding) = (&scene.theme.chrome, console.pane.finding.as_ref()?);
        let typing = finding.typing && !self.covered;
        let line = || ori_ui::Line {
            field: finding.field.clone(),
            preedit: self.preedit.into(),
            hint: "Search this pane".into(),
            font: ori_render::ori_font::Font::Interface,
            size: 12.0,
            color: colors.text_bright,
            muted: colors.text_muted,
            selection: colors.border_strong,
            cursor: colors.accent,
        };
        let shown = chrome::Finding {
            field: if typing { Ok(line()) } else { Err(finding.field.text()) },
            told: status.link.map_or_else(|| finding.told(), |l| (l, false)),
            exact: finding.wanted.exact,
            pattern: finding.wanted.pattern,
            signs: status.signs,
            mode: scene.mode,
        };
        Some(chrome::find(colors, self.hover(), shown))
    }

    /// What others show beside the panes.
    fn panels(&self, scene: &Scene, pieces: &mut Vec<Piece>) {
        let (panes, all) = (self.room.bars().panes, self.room.frame().area);
        let colors = &scene.theme.chrome;
        for (place, from, to) in [(Place::Left, panes.x, all.x), (Place::Right, all.right(), panes.right())] {
            if to <= from {
                continue;
            }
            let panels: Vec<_> = scene.views.at(place, self.window.id().0).collect();
            // They share the height, and each is painted by itself to scroll by itself.
            let edge = |n: usize| all.height as i32 * n as i32 / panels.len() as i32;
            for (n, panel) in panels.iter().enumerate() {
                let area = quad::Rect { x: from, y: all.y + edge(n), width: to - from, height: edge(n + 1) - edge(n) };
                pieces.push(self.panel(colors, panel, area, n == 0));
            }
        }
    }

    fn panel(&self, colors: &Chrome, shown: &Shown, area: quad::Rect, first: bool) -> Piece {
        let offset = self.scrolled.get(&shown.number).copied().unwrap_or_default();
        Piece::View { view: Box::new(shown.panel(colors, self.hover(), offset, first)), area, under: colors.surface, panel: Some(shown.number) }
    }

    /// The dividers and the outlines of panes, and the edge around them: that of a float,
    /// or without one that of the window.
    pub fn lines(&self, scene: &Scene, float: Option<&Floating>) -> Vec<Piece> {
        let (inside, divider, colors) = (self.room.inside(), self.room.frame().divider as i32, &scene.theme.chrome);
        let layout = float.map_or(self.layout, |f| &f.layout);
        let place = |id| layout.panes.iter().find(|p| p.0 == id).map(|p| p.1);
        let active = self.window.active();
        let mut pieces = Vec::new();
        if let Some(float) = float {
            // Of several panes in it, the one with the keyboard has an outline of its own.
            let color = if layout.panes.len() == 1 && place(active.focused()).is_some() { colors.accent } else { colors.border_strong };
            pieces.extend(lines(float.rect, divider, color));
        } else if inside.x > 0 {
            pieces.extend(lines(grown(inside, inside.x), inside.x, colors.border_strong));
        }
        // Which pane has the keyboard is a question only between several.
        if layout.panes.len() > 1 || !layout.floats.is_empty() {
            pieces.extend(place(active.focused()).into_iter().flat_map(|r| lines(r, divider, colors.accent)));
        }
        // A key that goes to many has to be seen, on each of them.
        for pane in active.panes().iter().filter(|p| scene.together.contains(&p.content)) {
            pieces.extend(place(pane.id).into_iter().flat_map(|r| lines(r, 2 * divider, colors.danger)));
        }
        for pane in active.panes() {
            let edges = scene.consoles.get(&pane.content).zip(place(pane.id)).and_then(|(c, area)| c.edges(area));
            pieces.extend(edges.into_iter().flatten().map(|r| Piece::Fill(quad_rect(r), colors.border_strong)));
        }
        let held = match (self.hold, self.under) {
            (Some(Hold::Divider(d, _)), _) | (None, Under::Divider(d)) => Some(d.id),
            _ => None,
        };
        let color = |id| if held == Some(id) { colors.accent } else { colors.border };
        pieces.extend(layout.dividers.iter().map(|d| Piece::Fill(quad_rect(d.rect), color(d.id))));
        for (id, rect) in layout.panes.iter().filter(|_| layout.panes.len() > 1) {
            let pulled = matches!(self.hold, Some(Hold::Part(Part::Pane(held), _)) if held == *id) || self.hold.is_none() && self.under == Under::Handle(*id);
            let color = if pulled { colors.accent } else { colors.text_muted };
            pieces.extend(self.room.grip(*rect).into_iter().flat_map(|g| self.room.dots(g)).map(|dot| Piece::Fill(quad_rect(dot), color)));
        }
        pieces
    }

    /// The tabs and the title, which may hang over the panes and their lines.
    fn bars(&self, scene: &mut Scene, pieces: &mut Vec<Piece>) {
        let (room, colors, side) = (&self.room, &scene.theme.chrome, self.room.side);
        let (tabs, groups, bar, inside) = (self.tabs(scene), self.groups(scene), room.title(), room.inside());
        let mut more: Vec<_> = scene.views.at(Place::Bar, self.window.id().0).map(|s| s.view(colors, self.hover())).collect();
        more.extend(scene.signs.iter().filter(|_| self.signs_above()).map(|s| chrome::sign(colors, s)));
        let wide: f64 = more.iter().map(|v| ori_ui::width(v, room.scale, scene.text) + chrome::GAP).sum();
        let numbered = if scene.numbers { chrome::numbered(room.scale, scene.text) } else { Default::default() };
        let held = self.held.and_then(|row| if let Row::Tab(tab) = row { Some(tab) } else { None });
        let look = Look { groups: &groups, colors, hover: self.hover(), held, joins: self.joins, width: inside.width as f64 / room.scale, buttons: self.buttons, controls: scene.controls, gear: true, more: (more, wide), numbered };
        let piece = |view, area| Piece::View { view: Box::new(view), area, under: colors.base, panel: None };
        if bar.y > inside.y {
            pieces.push(Piece::Fill(quad::Rect { y: inside.y, height: bar.y - inside.y, ..bar }, colors.surface));
        }
        let titled = bar.height > 0;
        if side == Side::Top {
            pieces.extend(titled.then(|| piece(chrome::bar(&look, &tabs, side), bar)));
            return;
        }
        if titled {
            let name = tabs.iter().find(|t| t.active).map_or("", |t| &t.title);
            pieces.push(piece(chrome::title(&look, name), bar));
        }
        if room.bars().tabs.height == 0 {
            return;
        }
        // What others show stands once, at the top if there is something.
        let more = if titled { (Vec::new(), 0.0) } else { look.more };
        let area = quad_rect(room.bars().tabs);
        let look = Look { buttons: Buttons::Native { left: 0.0, right: 0.0 }, width: area.width as f64 / room.scale, gear: !titled, more, ..look };
        pieces.push(piece(if side == Side::Bottom { chrome::bar(&look, &tabs, side) } else { chrome::list(&look, &tabs, area.height as f64 / room.scale, side) }, area));
        if self.under == Under::ListEdge || matches!(self.hold, Some(Hold::List(_))) {
            let width = room.pixels(chrome::LINE);
            let x = if side == Side::Left { area.x + area.width - width } else { area.x };
            pieces.push(Piece::Fill(quad::Rect { x, width, ..area }, colors.accent));
        }
    }

    /// Where something dragged would go.
    fn marked(&self, mark: Rect, color: Rgba) -> impl Iterator<Item = Piece> + use<> {
        lines(mark, 2 * self.room.frame().divider as i32, color)
    }

    /// What others show over the panes, each in the middle.
    fn over(&self, scene: &mut Scene, pieces: &mut Vec<Piece>) {
        let (scale, colors, all) = (self.room.scale, &scene.theme.chrome, self.room.frame().area);
        let margin = self.room.pixels(OVERLAY);
        let most = (all.width as i32 - 2 * margin, all.height as i32 - 2 * margin);
        for shown in scene.views.at(Place::Over, self.window.id().0) {
            let width = self.room.pixels(shown.width).min(most.0);
            let height = ((ori_ui::height(&shown.view(colors, self.hover()), scale, scene.text) + 4.0) * scale).ceil() as i32;
            let height = height.min(most.1);
            let area = quad::Rect { x: all.x + (all.width as i32 - width) / 2, y: all.y + (all.height as i32 - height) / 2, width, height };
            pieces.push(self.panel(colors, shown, area, true));
        }
    }
}

/// Where the line of the match ends that the person is at.
fn below_match(console: &Console) -> i32 {
    let Some(here) = console.pane.finding.as_ref().and_then(|f| f.here()) else { return 0 };
    let row = console.pane.with(|t| console.pane.folds(t).rows(console.pane.first_line(t), here.end.line)).max(0) as i32;
    console.site.origin().1 + (row + 1) * console.site.cells.height
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_lies_within_its_window() {
        let room = Rect { x: 1, y: 1, width: 500, height: 400 };
        let at = |x, y| {
            let r = beside((x, y), (300, 150), room);
            (r.x, r.y)
        };
        assert_eq!([at(10.0, 20.0), at(400.0, 20.0), at(10.0, 390.0), at(499.0, 399.0)], [(10, 20), (201, 20), (10, 240), (201, 249)]);
        let r = beside((50.0, 60.0), (300, 390), room);
        assert_eq!((r.x, r.y), (50, 11), "too tall for either side");
    }
    use crate::room::tests::room;
    use crate::theme::Theme;
    use crate::views::Views;
    use ori_core::Registry;
    use ori_mux::{Place as At, Session};
    use ori_render::text::TextOptions;
    use std::collections::{BTreeSet, HashMap};

    /// The pieces around two panes beside each other, in a window as `change` makes it.
    fn pieces(theme: &Theme, change: impl FnOnce(&mut Front, &mut Scene)) -> (Vec<Piece>, Room) {
        let mut session = Session::default();
        let (pane, _) = session.open(ContentId(1), At::NewWindow).unwrap();
        session.open(ContentId(2), At::Beside(pane, Side::Right)).unwrap();
        let window = &session.windows()[0];
        let layout = window.active().layout(&room().frame());
        let (mut consoles, asleep, together, scrolled) = (HashMap::new(), HashMap::new(), BTreeSet::new(), HashMap::new());
        let controls = crate::buttons::Controls::default();
        let (mut text, registry, views) = (Text::new(TextOptions::default(), 256), Registry::default(), Views::default());
        let mut scene = Scene { session: &session, consoles: &mut consoles, asleep: &asleep, theme, tab_colors: &Default::default(), tab_formats: &Default::default(), numbers: false, text: &mut text, registry: &registry, views: &views, together: &together, mode: None, problem: None, moves: crate::effects::Move::Changes, signs: Vec::new(), controls: &controls };
        let buttons = Buttons::Ours { maximized: false };
        let mut front = Front { window, room: room(), buttons, layout: &layout, under: Under::Nothing, hold: None, mark: None, held: None, joins: None, pointer: 0, preedit: "", covered: false, scrolled: &scrolled };
        change(&mut front, &mut scene);
        let mut pieces = front.lines(&scene, None);
        pieces.extend(front.pieces(&mut scene));
        (pieces, front.room)
    }

    fn fills(pieces: &[Piece], wanted: Rgba) -> Vec<quad::Rect> {
        pieces.iter().filter_map(|p| if let Piece::Fill(area, color) = p { (*color == wanted).then_some(*area) } else { None }).collect()
    }

    fn views(pieces: &[Piece]) -> Vec<quad::Rect> {
        pieces.iter().filter_map(|p| if let Piece::View { area, .. } = p { Some(*area) } else { None }).collect()
    }

    #[test]
    fn the_bar_calls_a_tab_as_all_other_places_do() {
        use ori_mux::title::{Format, Formats};
        let formats = crate::titles::ProfileFormats::from([(None, Formats { local: Format::read("no. %#"), ..Formats::default() })]);
        pieces(&Theme::built_in(), |front, scene| {
            scene.consoles.insert(front.window.active().current().unwrap().content, crate::console::mouse::console("").0);
            let first = |front: &Front, scene: &Scene| front.tabs(scene).remove(0).title;
            let before = first(front, scene);
            let scene = Scene { tab_formats: &formats, session: scene.session, consoles: scene.consoles, asleep: scene.asleep, theme: scene.theme, tab_colors: scene.tab_colors, numbers: false, text: scene.text, registry: scene.registry, views: scene.views, together: scene.together, mode: None, problem: None, moves: scene.moves, signs: Vec::new(), controls: scene.controls };
            let after = first(front, &scene);
            assert_ne!(before, after);
            assert_eq!((after.as_str(), scene.names().of(front.window, front.window.active(), Where::List)), ("no. 1", "no. 1".into()));
        });
    }

    #[test]
    fn the_tabs_are_drawn_where_their_room_is() {
        let theme = Theme::built_in();
        for side in [Side::Top, Side::Bottom, Side::Left, Side::Right] {
            let (pieces, room) = pieces(&theme, |front, _| front.room.side = side);
            let (title, tabs) = (room.title(), quad_rect(room.bars().tabs));
            assert_eq!(views(&pieces), if side == Side::Top { vec![title] } else { vec![title, tabs] }, "{side:?}");
        }
        let (none, _) = pieces(&theme, |front, _| (front.room.barred, front.room.titled, front.room.side) = (false, false, Side::Left));
        assert_eq!(views(&none), []);
    }

    #[test]
    fn no_tabs_hide_what_comes_without_a_status_bar() {
        let looks = [("a problem", false), ("a search", true)];
        for (side, (what, searched)) in Side::ALL.into_iter().flat_map(|s| looks.map(|l| (s, l))) {
            let (pieces, room) = pieces(&Theme::built_in(), |front, scene| {
                (front.room.side, front.room.status) = (side, false);
                for id in [1, 2] {
                    let mut console = crate::console::mouse::console("").0;
                    if searched {
                        console.pane.start_finding(Default::default(), crate::find::Case::Smart);
                    }
                    scene.consoles.insert(ContentId(id), console);
                }
                scene.problem = (!searched).then(|| "wrong".into());
            });
            let (told, bars) = (*views(&pieces).last().unwrap(), room.bars());
            assert_eq!((told.width, told.height), (room.title().width, room.pixels(chrome::STATUS)), "{what} is drawn last, {side:?}");
            assert!([bars.panes.y, bars.panes.bottom() - told.height].contains(&told.y), "{what} lies over the panes, {side:?}: {told:?}");
        }
    }

    /// What is drawn around a pane with a program, by the hiding of the bars, whether the person
    /// has a status bar and whether something went wrong.
    fn hiding(side: Side, revealed: Option<Side>, status: bool, wrong: bool) -> (Vec<quad::Rect>, Room) {
        let (pieces, room) = pieces(&Theme::built_in(), |front, scene| {
            (front.room.edged, front.room.side, front.room.revealed) = (false, side, revealed);
            (front.room.hides, front.room.status) = (true, status);
            for id in [1, 2] {
                scene.consoles.insert(ContentId(id), crate::console::mouse::console("").0);
            }
            scene.problem = wrong.then(|| "wrong".into());
        });
        (views(&pieces), room)
    }

    #[test]
    fn bars_that_hide_draw_nothing_until_their_edge_is_touched() {
        for side in Side::ALL {
            assert_eq!(hiding(side, None, true, false).0, [], "{side:?}");
            let (shown, room) = hiding(side, Some(side), true, false);
            assert_eq!(shown[0], quad_rect(room.bars().tabs), "{side:?}");
            assert_eq!(shown.len(), if side == Side::Bottom { 2 } else { 1 }, "the status bar is at the bottom");
        }
    }

    #[test]
    fn what_went_wrong_is_told_over_the_bars_that_hide() {
        for (side, status) in Side::ALL.into_iter().flat_map(|s| [(s, true), (s, false)]) {
            assert_eq!(hiding(side, None, status, true).0.len(), 1, "{side:?}");
            let (shown, room) = hiding(side, Some(side), status, true);
            let (told, tabs) = (shown.last().unwrap(), room.bars().tabs);
            assert_eq!((shown.len(), told.height, told.width), (2, room.pixels(chrome::STATUS), 1000), "{side:?}");
            // Nor does it cover tabs that lie the same way.
            assert!(side != Side::Bottom || told.y >= tabs.bottom() || told.y + told.height <= tabs.y, "{status} {told:?} {tabs:?}");
        }
    }

    #[test]
    fn a_divider_lights_up_under_the_pointer_and_while_it_is_held() {
        let theme = Theme::built_in();
        let (accent, lit) = (theme.chrome.accent, |pieces: &[Piece], divider| fills(pieces, theme.chrome.accent).contains(&divider));
        let mut place = quad::Rect { x: 0, y: 0, width: 0, height: 0 };
        let (plain, _) = pieces(&theme, |front, _| place = quad_rect(front.layout.dividers[0].rect));
        assert!(!lit(&plain, place) && fills(&plain, theme.chrome.border).contains(&place));
        // The outline of the pane with the keyboard has the same colour.
        assert_eq!(fills(&plain, accent).len(), 4);
        assert!(lit(&pieces(&theme, |front, _| front.under = Under::Divider(front.layout.dividers[0])).0, place));
        assert!(lit(&pieces(&theme, |front, _| front.hold = Some(Hold::Divider(front.layout.dividers[0], 0))).0, place));
    }

    #[test]
    fn each_of_several_panes_has_a_mark_that_lights_up_under_the_pointer() {
        let theme = Theme::built_in();
        let mut first = None;
        let (plain, _) = pieces(&theme, |front, _| first = Some(front.layout.panes[0]));
        let (id, rect) = first.unwrap();
        assert_eq!(fills(&plain, theme.chrome.text_muted).len(), 10);
        let (lit, room) = pieces(&theme, |front, _| front.under = Under::Handle(id));
        let dots: Vec<_> = room.dots(room.grip(rect).unwrap()).map(quad_rect).collect();
        assert!(dots.iter().all(|d| fills(&lit, theme.chrome.accent).contains(d)) && fills(&lit, theme.chrome.text_muted).len() == 5);
        // They stay clear of the text and of the line around the pane.
        assert!(dots.iter().all(|d| d.y >= rect.y + 2 && d.y + d.height <= rect.y + room.padding));
        for change in [|r: &mut Room| r.grips = false, |r: &mut Room| r.padding = 5] {
            assert!(fills(&pieces(&theme, |front, _| change(&mut front.room)).0, theme.chrome.text_muted).is_empty());
        }
    }

    #[test]
    fn a_float_has_the_colour_of_the_keyboard_once_and_only_with_it() {
        let theme = Theme::built_in();
        let mut session = Session::default();
        let (below, _) = session.open(ContentId(1), At::NewWindow).unwrap();
        let home = session.windows()[0].active().id();
        let (over, _) = session.open(ContentId(2), At::Over(home, ori_mux::Room::default())).unwrap();
        let outlined = |session: &Session| {
            let window = &session.windows()[0];
            let layout = window.active().layout(&room().frame());
            let mut sides = Vec::new();
            pieces(&theme, |front, scene| {
                let front = Front { window, layout: &layout, room: room(), scrolled: front.scrolled, ..*front };
                sides = [None, Some(&layout.floats[0])].map(|f| fills(&front.lines(scene, f), theme.chrome.accent).len()).to_vec();
            });
            sides
        };
        assert_eq!(outlined(&session), [0, 4]);
        session.focus_pane(below).unwrap();
        assert_eq!(outlined(&session), [4, 0]);
        session.open(ContentId(3), At::Beside(over, Side::Right)).unwrap();
        assert_eq!(outlined(&session), [0, 4]);
    }

    #[test]
    fn where_something_dragged_would_go_lies_over_all_else() {
        let theme = Theme::built_in();
        let mark = Rect { x: 300, y: 100, width: 200, height: 300 };
        let (pieces, _) = pieces(&theme, |front, _| front.mark = Some(mark));
        let last = fills(&pieces[pieces.len() - 4..], theme.chrome.accent);
        assert_eq!(last.len(), 4);
        assert!((last[0].x, last[0].width) == (mark.x, mark.width as i32));
    }
}
