//! Where the parts of a window are. Plain numbers: nothing here asks the system.

use crate::chrome;
use crate::scrollbar::Track;
use ori_mux::{Axis, Frame, Rect, Side, Size};
use ori_render::quad;
use ori_render::text::Cells;

pub fn quad_rect(r: Rect) -> quad::Rect {
    quad::Rect { x: r.x, y: r.y, width: r.width as i32, height: r.height as i32 }
}

pub fn grown(r: Rect, by: i32) -> Rect {
    Rect { x: r.x - by, y: r.y - by, width: r.width + 2 * by as u32, height: r.height + 2 * by as u32 }
}

/// Where the bars of a window are.
#[derive(Debug, PartialEq)]
pub struct Bars {
    /// At the top, with the window's buttons. It is the same as the tabs if they are there.
    pub title: Rect,
    pub tabs: Rect,
    /// What is left.
    pub panes: Rect,
}

/// What decides where everything is. Lengths are logical pixels where not said otherwise.
#[derive(Debug, Clone, Copy)]
pub struct Room {
    /// How many pixels a logical one has around the panes.
    pub scale: f64,
    /// The whole window, in pixels.
    pub size: (u32, u32),
    /// Whether the window has an edge of ours.
    pub edged: bool,
    /// Where the tabs are, and whether they show now.
    pub side: Side,
    pub barred: bool,
    /// Whether there is a bar at the top when the tabs are elsewhere.
    pub titled: bool,
    pub status: bool,
    /// Whether all of these bars hide, and the edge whose bars show nevertheless.
    pub hides: bool,
    pub revealed: Option<Side>,
    /// How wide a list of tabs is.
    pub list: f64,
    /// How wide the panels on the left and right want to be.
    pub sides: [f64; 2],
    /// How far the bar hangs down over the panes, which stay where they are.
    pub drop: f64,
    /// Between a pane's edge and its text, in pixels.
    pub padding: i32,
    /// How wide the scrollbar is, if there is ever one.
    pub bar: Option<f64>,
    /// Whether each of several panes has a mark to be pulled by.
    pub grips: bool,
    pub cells: Cells,
}

/// How wide the mark is that a pane is pulled by, and how wide the place around it that
/// can be pressed.
const GRIP: (f64, f64) = (22.0, 64.0);
/// How near to the edge of the screen the pointer has to come for a bar that hides.
const EDGE: f64 = 2.0;

impl Room {
    /// Where a pane can be pulled by its mark: in the empty room over its text, so that it
    /// covers none. There is none where that room is too small to be hit.
    pub fn grip(&self, pane: Rect) -> Option<Rect> {
        let width = self.pixels(GRIP.1).min(pane.width as i32);
        let fits = self.grips && self.padding >= self.pixels(6.0) && pane.height as i32 > 2 * self.padding;
        fits.then(|| Rect { x: pane.x + (pane.width as i32 - width) / 2, y: pane.y, width: width as u32, height: self.padding as u32 })
    }

    /// The dots of that mark, under the line that a pane with the keyboard has.
    pub fn dots(&self, grip: Rect) -> impl Iterator<Item = Rect> + use<> {
        let (dot, step, line) = (self.pixels(2.0), self.pixels(5.0), self.pixels(chrome::LINE));
        let from = grip.x + (grip.width as i32 - self.pixels(GRIP.0)) / 2;
        let y = grip.y + line + (grip.height as i32 - line - dot) / 2;
        (0..5).map(move |n| Rect { x: from + n * step, y, width: dot as u32, height: dot as u32 })
    }

    /// Between the text of a pane and its right edge, in pixels. The bar has its room there
    /// whether it shows or not: text that is wrapped anew as it comes would move it again.
    pub fn beside(&self) -> i32 {
        self.bar.map_or(self.padding, |bar| self.padding.max(self.pixels(bar) + self.pixels(chrome::LINE)))
    }

    /// Where the bar of a pane is, given the room beside its text: clear of the line that a
    /// pane with the keyboard has.
    pub fn track(&self, strip: Rect) -> Option<Track> {
        let line = self.pixels(chrome::LINE);
        let width = self.pixels(self.bar?).min(strip.width as i32 - line);
        let height = strip.height as i32 - 2 * line;
        let area = quad::Rect { x: strip.right() - line - width, y: strip.y + line, width, height };
        (width > 0 && height > 0).then_some(Track { area, scale: self.scale })
    }

    pub fn pixels(&self, length: f64) -> i32 {
        (length * self.scale).round() as i32
    }

    /// What is inside the window's own border.
    pub fn inside(&self) -> Rect {
        let border = if self.edged { self.pixels(chrome::LINE) as u32 } else { 0 };
        Rect { x: border as i32, y: border as i32, width: self.size.0.saturating_sub(2 * border), height: self.size.1.saturating_sub(2 * border) }
    }

    /// Where the bars are, and what they leave for the panes and the panels beside them. While
    /// they hide that is everything: one that comes lies over the panes, since a program that
    /// is told of another size each time draws itself anew under the pointer.
    pub fn bars(&self) -> Bars {
        if !self.hides {
            return self.placed();
        }
        // As if there were no others, so that none leaves a gap.
        let on = |side| self.revealed == Some(side);
        let alone = Self { barred: self.barred && on(self.side), titled: self.titled && on(Side::Top), status: self.shows_status(), ..*self };
        Bars { panes: self.inside(), ..alone.placed() }
    }

    /// Whether the status bar has its place, over the panes or below them.
    pub fn shows_status(&self) -> bool {
        self.status && (!self.hides || self.revealed == Some(Side::Bottom))
    }

    /// The edge whose bars are to show with the pointer at this point of the window, if it is
    /// in it. They come at the very edge only, so that the first line of a program can be
    /// clicked, and stay while the pointer is on them.
    pub fn reveals(&self, pointer: Option<(i32, i32)>) -> Option<Side> {
        let ((x, y), inside) = (pointer.filter(|_| self.hides)?, self.inside());
        // Not all systems let the pointer reach the last pixel at every scale.
        let reach = (EDGE * self.scale).ceil() as i32;
        let edge = |side| match side {
            Side::Top => y < inside.y + reach,
            Side::Bottom => y >= inside.bottom() - reach,
            Side::Left => x < inside.x + reach,
            Side::Right => x >= inside.right() - reach,
        };
        let on = |side| {
            let shown = Self { revealed: Some(side), ..*self };
            let (bars, title) = (shown.bars(), shown.title());
            match side {
                Side::Top => title.height > 0 && y < title.y + title.height,
                Side::Bottom => {
                    let status = if shown.shows_status() { self.pixels(chrome::STATUS) } else { 0 };
                    let tabs = if self.side == side { bars.tabs.height as i32 } else { 0 };
                    y >= inside.bottom() - status - tabs && status + tabs > 0
                }
                Side::Left | Side::Right => self.side == side && bars.tabs.contains(x, y),
            }
        };
        let sides = [Side::Top, Side::Bottom, Side::Left, Side::Right];
        self.revealed.filter(|side| on(*side)).or_else(|| sides.into_iter().find(|side| edge(*side) && on(*side)))
    }

    /// Where the bars are while none hides.
    fn placed(&self) -> Bars {
        let (inside, side) = (self.inside(), self.side);
        let shown = if side == Side::Top { self.barred } else { self.titled };
        let bar = if shown { self.pixels(chrome::BAR) as u32 } else { 0 };
        let status = if self.status { self.pixels(chrome::STATUS) as u32 } else { 0 };
        let title = Rect { height: bar, ..inside };
        let between = Rect { y: inside.y + bar as i32, height: inside.height.saturating_sub(bar + status), ..inside };
        let wide = (self.pixels(self.list) as u32).min(inside.width * 2 / 5);
        let low = (self.pixels(chrome::BAR) as u32).min(between.height);
        let (tabs, panes) = match side {
            Side::Top => (title, between),
            _ if !self.barred => (Rect { width: 0, height: 0, ..between }, between),
            Side::Bottom => (Rect { y: between.bottom() - low as i32, height: low, ..between }, Rect { height: between.height - low, ..between }),
            Side::Left => (Rect { width: wide, ..between }, Rect { x: between.x + wide as i32, width: between.width - wide, ..between }),
            Side::Right => (Rect { x: between.right() - wide as i32, width: wide, ..between }, Rect { width: between.width - wide, ..between }),
        };
        Bars { title, tabs, panes }
    }

    /// The bar at the top as it is drawn, which is lower than its place while it hangs down.
    pub fn title(&self) -> quad::Rect {
        quad::Rect { y: self.inside().y + self.pixels(self.drop), ..quad_rect(self.bars().title) }
    }

    /// The way the tabs follow each other.
    pub fn along(&self) -> Axis {
        if matches!(self.side, Side::Left | Side::Right) { Axis::Column } else { Axis::Row }
    }

    /// Where the list of tabs meets the panes.
    pub fn list_edge(&self) -> i32 {
        let tabs = self.bars().tabs;
        if self.side == Side::Left { tabs.right() } else { tabs.x }
    }

    /// The room for panes, and how they are measured.
    pub fn frame(&self) -> Frame {
        let room = self.bars().panes;
        let (across, padding) = ((self.padding + self.beside()) as u32, 2 * self.padding as u32);
        let (width, height) = (self.cells.width as u32, self.cells.height as u32);
        // However wide they want to be, the panes keep a part of a small window.
        let [left, right] = self.sides.map(|side| self.pixels(side).min(room.width as i32 * 2 / 5));
        Frame {
            area: Rect { x: room.x + left, width: room.width - (left + right) as u32, ..room },
            divider: self.pixels(chrome::LINE).max(1) as u32,
            smallest: Size { width: 4 * width + across, height: height + padding },
            cell: Size { width, height },
            inset: Size { width: across, height: padding },
        }
    }

    /// How large the window is that has room for just so many cells in one pane, in logical
    /// pixels. Those are whole on Wayland, so it may be a part of one larger. `scale` is that
    /// of the screen.
    pub fn opening(&self, (columns, rows): (u16, u16), scale: f64) -> (u32, u32) {
        // What a window that is large enough for all of its bars does not leave to the panes.
        const LARGE: u32 = 1 << 20;
        let Frame { area, cell, inset, .. } = Self { size: (LARGE, LARGE), ..*self }.frame();
        let whole = |pixels: u32| (pixels as f64 / scale).ceil() as u32;
        (whole(LARGE - area.width + inset.width + columns as u32 * cell.width), whole(LARGE - area.height + inset.height + rows as u32 * cell.height))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn room() -> Room {
        let cells = Cells { size: 15.0, width: 9, height: 20, baseline: 15, light: 1, underline: 17, under: 1, strike: 10 };
        Room { scale: 1.0, size: (1000, 600), edged: true, side: Side::Top, barred: true, titled: true, status: true, hides: false, revealed: None, list: 200.0, sides: [0.0; 2], drop: 0.0, padding: 8, bar: Some(6.0), grips: true, cells }
    }

    /// Nothing lies over anything else, and no pixel is left over.
    #[test]
    fn the_bars_and_the_panes_share_the_window() {
        for side in [Side::Top, Side::Bottom, Side::Left, Side::Right] {
            for (barred, status, scale) in [(true, true, 1.0), (true, false, 1.5), (false, true, 1.25), (false, false, 2.0)] {
                let room = Room { side, barred, status, scale, ..room() };
                let (inside, bars) = (room.inside(), room.bars());
                let area = |r: Rect| r.width * r.height;
                let low = if status { room.pixels(chrome::STATUS) as u32 * inside.width } else { 0 };
                let tabs = if side == Side::Top { 0 } else { area(bars.tabs) };
                assert_eq!(area(bars.title) + tabs + area(bars.panes) + low, area(inside), "{side:?} {barred} {status} {scale}");
            }
        }
    }

    #[test]
    fn panels_and_lists_leave_a_small_window_its_panes() {
        let room = Room { size: (200, 200), side: Side::Left, sides: [900.0, 900.0], ..room() };
        let (panes, area) = (room.bars().panes, room.frame().area);
        assert!(area.width > 0 && area.x > panes.x && area.right() < panes.right());
        assert_eq!(room.list_edge(), panes.x);
        // Nor does a window smaller than its own bars come to less than nothing.
        assert_eq!(Room { size: (1, 1), ..room }.bars().panes.height, 0);
    }

    #[test]
    fn the_scrollbar_has_its_room_beside_the_text_and_clear_of_the_outline() {
        for (padding, bar, scale) in [(8, 6.0, 1.0), (0, 6.0, 1.0), (3, 30.0, 1.5), (40, 6.0, 2.0)] {
            let room = Room { padding, bar: Some(bar), scale, ..room() };
            assert!(room.beside() >= padding);
            assert_eq!(room.frame().inset.width, (padding + room.beside()) as u32);
            let strip = Rect { x: 500, y: 40, width: room.beside() as u32, height: 300 };
            let track = room.track(strip).unwrap().area;
            let line = room.pixels(chrome::LINE);
            assert!(track.x >= strip.x && track.x + track.width + line == strip.right(), "{track:?}");
            assert_eq!((track.width, track.y, track.height), (room.pixels(bar), 40 + line, 300 - 2 * line));
        }
        // Whoever wants none gives it no room.
        let none = Room { padding: 1, bar: None, ..room() };
        assert_eq!((none.beside(), none.track(Rect { x: 0, y: 0, width: 50, height: 50 })), (1, None));
    }

    #[test]
    fn a_window_opens_with_the_cells_that_are_set_at_every_scale() {
        for scale in [1.0, 1.25, 1.325, 1.5, 1.75, 2.0] {
            for (size, line) in [(9.0, 1.0), (12.5, 1.2), (15.0, 1.0), (22.0, 1.1)] {
                let pixels = |length: f64| (length * scale).round() as i32;
                let cells = Cells { width: pixels(0.6 * size), height: pixels(1.36 * size * line), ..room().cells };
                for side in [Side::Top, Side::Bottom, Side::Left, Side::Right] {
                    for (barred, interface) in [(true, 1.0), (false, 1.0), (true, 1.3)] {
                        let room = Room { side, barred, scale: scale * interface, cells, padding: pixels(8.0), ..room() };
                        let (width, height) = room.opening((100, 34), scale);
                        let frame = Room { size: (pixels(width as f64) as u32, pixels(height as f64) as u32), ..room }.frame();
                        let found = ((frame.area.width - frame.inset.width) / frame.cell.width, (frame.area.height - frame.inset.height) / frame.cell.height);
                        assert_eq!(found, (100, 34), "{scale} {size} {side:?} {barred} {interface}");
                    }
                }
            }
        }
    }

    /// In full screen, with the bars hidden.
    fn full(side: Side, scale: f64) -> Room {
        Room { edged: false, side, scale, hides: true, ..room() }
    }

    const SIDES: [Side; 4] = [Side::Top, Side::Bottom, Side::Left, Side::Right];

    #[test]
    fn a_bar_that_comes_lies_over_the_panes_and_moves_none() {
        for (side, scale) in SIDES.into_iter().flat_map(|s| [1.0, 1.25, 2.0].map(|by| (s, by))) {
            let hidden = full(side, scale);
            let none = hidden.bars();
            assert_eq!((none.panes, none.title.height, none.tabs.height), (hidden.inside(), 0, 0));
            for at in SIDES {
                let shown = Room { revealed: Some(at), ..hidden };
                let (bars, frame) = (shown.bars(), shown.frame());
                assert_eq!((frame.area, bars.panes), (hidden.frame().area, none.panes), "{side:?} {at:?}");
                assert_eq!(bars.tabs.height > 0, at == side, "{side:?} {at:?}");
                assert_eq!(shown.shows_status(), at == Side::Bottom);
            }
            // It lies at the edge, with no gap for the others.
            let list = Room { revealed: Some(side), ..hidden }.bars().tabs;
            assert!(side == Side::Bottom || list.y == 0, "{side:?}");
        }
    }

    #[test]
    fn the_first_line_of_a_program_can_be_clicked_without_a_bar_coming() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let room = Room { padding: 0, ..full(Side::Top, scale) };
            let (line, bottom) = (room.cells.height, room.inside().bottom());
            let edge = (EDGE * scale).ceil() as i32;
            assert!(edge < line / 2);
            for y in edge..bottom - edge {
                assert_eq!(room.reveals(Some((300, y))), None, "{scale} {y}");
            }
            assert_eq!(room.reveals(Some((300, 0))), Some(Side::Top));
            assert_eq!(room.reveals(Some((300, bottom - 1))), Some(Side::Bottom));
        }
    }

    #[test]
    fn a_bar_stays_while_the_pointer_is_on_it_and_goes_once_it_is_not() {
        for (side, scale) in SIDES.into_iter().flat_map(|s| [1.0, 1.25, 2.0].map(|by| (s, by))) {
            let mut room = full(side, scale);
            let (right, bottom) = (room.inside().right() - 1, room.inside().bottom() - 1);
            let at = |by: i32| match side {
                Side::Top => (300, by),
                Side::Bottom => (300, bottom - by),
                Side::Left => (by, 300),
                Side::Right => (right - by, 300),
            };
            // At rest on the edge it is asked again and again.
            for _ in 0..9 {
                room.revealed = room.reveals(Some(at(0)));
                assert_eq!(room.revealed, Some(side), "{scale}");
            }
            let tabs = room.bars().tabs;
            let status = if side == Side::Bottom { room.pixels(chrome::STATUS) } else { 0 };
            let deep = status + if room.along() == Axis::Row { tabs.height } else { tabs.width } as i32;
            assert_eq!(room.reveals(Some(at(deep - 1))), Some(side), "{side:?} {scale}");
            assert_eq!(room.reveals(Some(at(deep))), None, "{side:?} {scale}");
            assert_eq!(room.reveals(None), None);
        }
    }

    #[test]
    fn an_edge_without_a_bar_shows_none() {
        let bare = Room { barred: false, titled: false, status: false, ..full(Side::Left, 1.0) };
        for at in [(0, 0), (0, 300), (999, 300), (300, 0), (300, 599)] {
            assert_eq!(bare.reveals(Some(at)), None);
            assert_eq!(Room { hides: false, ..full(Side::Top, 1.0) }.reveals(Some(at)), None);
        }
        // One that hangs down under a bar of the system stays while the pointer is on that.
        let below = Room { drop: 25.0, revealed: Some(Side::Top), ..full(Side::Top, 1.0) };
        assert_eq!(below.reveals(Some((300, 12))), Some(Side::Top));
        assert_eq!(below.reveals(Some((300, below.title().y + below.title().height))), None);
    }

    #[test]
    fn a_bar_that_hangs_down_moves_nothing_else() {
        let (up, down) = (room(), Room { drop: 25.0, ..room() });
        assert_eq!(down.title().y, up.title().y + 25);
        assert_eq!(down.bars(), up.bars());
    }
}
