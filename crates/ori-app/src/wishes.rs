//! What a program may do to the window it runs in.
//!
//! The terminal core tells what a program wants; whether it happens is decided here, from the
//! setting and from how the window stands, before any window is touched.

use crate::app::App;
use crate::choice::words;
use crate::system;
use ori_mux::ContentId;
use ori_vt::grid::Size;
use ori_vt::terminal::Wish;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::window::Fullscreen;

/// Below this a window hides what is in it, and one that small is hard to get back.
const LEAST: Size = Size { rows: 10, columns: 40 };

words! {
    /// How much of its window a program may change, each more than the one before.
    pub enum Allowed {
        Nothing = "nothing",
        Size = "size",
        Everything = "everything",
    }
}

/// How the window stands when a wish comes. Lengths are in pixels.
#[derive(Debug, Clone, Copy)]
pub struct Standing {
    /// Whether the pane that asks is all that the window holds.
    pub alone: bool,
    pub maximized: bool,
    pub full_screen: bool,
    pub cells: Size,
    pub cell: (u32, u32),
    /// The window without its frame.
    pub inner: (u32, u32),
    /// The most that `inner` can be on this screen, where the system tells it.
    pub room: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// The new size of the window without its frame.
    Resize(u32, u32),
    Move(i32, i32),
    Minimize,
    Maximize(bool),
    FullScreen(bool),
    /// Marks the window as wanting to be looked at. It never comes to the front by itself, as it
    /// would take keys that were meant for another.
    CallAttention,
}

/// What is done for a wish, if anything. Panes that share a window could each want another
/// size, so none of them gets one.
pub fn granted(wish: Wish, allowed: Allowed, now: &Standing) -> Option<Act> {
    let sizes = matches!(wish, Wish::Cells(_) | Wish::Pixels(..));
    let may = match allowed {
        Allowed::Nothing => false,
        Allowed::Size => sizes,
        Allowed::Everything => true,
    };
    if !may {
        return None;
    }
    if matches!(wish, Wish::Raised(true) | Wish::Iconified(false)) {
        return Some(Act::CallAttention);
    }
    if !now.alone {
        return None;
    }
    match wish {
        Wish::Cells(size) => resized(size, now),
        Wish::Pixels(width, height) => {
            let cells = |length: u32, cell: u32| (length / cell.max(1)) as usize;
            resized(Size { rows: cells(height, now.cell.1), columns: cells(width, now.cell.0) }, now)
        }
        Wish::Place(x, y) => (!now.maximized && !now.full_screen).then_some(Act::Move(x, y)),
        Wish::Iconified(_) => Some(Act::Minimize),
        // No system can do one direction alone for every window.
        Wish::Maximized { across, down } => (across == down && across != now.maximized && !now.full_screen).then_some(Act::Maximize(across)),
        Wish::FullScreen(on) => {
            let on = on.unwrap_or(!now.full_screen);
            (on != now.full_screen).then_some(Act::FullScreen(on))
        }
        // Behind the others the person would have to look for it.
        Wish::Raised(_) => None,
    }
}

fn resized(wanted: Size, now: &Standing) -> Option<Act> {
    if now.maximized || now.full_screen {
        return None;
    }
    // What is around the text stays as large as it is.
    let length = |wanted: usize, least: usize, cells: usize, cell: u32, inner: u32, room: Option<u32>| {
        let around = inner.saturating_sub(cells as u32 * cell);
        let most = room.map_or(usize::MAX, |r| (r.saturating_sub(around) / cell.max(1)) as usize);
        let cells = wanted.max(least).min(most).min(usize::from(u16::MAX));
        (cells, around.saturating_add((cells as u32).saturating_mul(cell)))
    };
    let (columns, width) = length(wanted.columns, LEAST.columns, now.cells.columns, now.cell.0, now.inner.0, now.room.map(|r| r.0));
    let (rows, height) = length(wanted.rows, LEAST.rows, now.cells.rows, now.cell.1, now.inner.1, now.room.map(|r| r.1));
    // The same again must not even be asked for: some desktops end a tiling for it.
    (Size { rows, columns } != now.cells && columns > 0 && rows > 0).then_some(Act::Resize(width, height))
}

impl App {
    /// Does to the window what a program wants of it, as far as the person lets it.
    pub fn wished(&mut self, content: ContentId, wish: Wish) {
        let allowed = self.settings.now.window_changes;
        let Some((pane, spot)) = self.session.showing(content) else { return };
        let Some(at) = self.windows.iter().position(|w| w.id == spot.window) else { return };
        // The place and size of the one that drops down are a setting, and the size of a pane
        // that somebody else leads is theirs.
        if allowed == Allowed::Nothing || self.dropdown.is(spot.window) || self.session.tab(spot.tab).is_none_or(|t| t.given(pane.id).is_some()) {
            return;
        }
        let Some(console) = self.consoles.get(&content) else { return };
        let window = &self.windows[at];
        let handle = &window.handle;
        let (inner, outer) = (handle.inner_size(), handle.outer_size());
        let room = handle.current_monitor().map(|screen| {
            let (_, free) = system::free(&screen);
            let left = |free: f64, outer: u32, inner: u32| (free as u32).saturating_sub(outer.saturating_sub(inner));
            (left(free.width, outer.width, inner.width), left(free.height, outer.height, inner.height))
        });
        let (columns, rows) = console.size();
        let now = Standing {
            alone: self.session.window(spot.window).is_some_and(|w| w.tabs().len() == 1 && w.active().panes().len() == 1),
            maximized: handle.is_maximized(),
            full_screen: handle.fullscreen().is_some(),
            cells: Size { rows: rows.into(), columns: columns.into() },
            cell: (console.site.cells.width as u32, console.site.cells.height as u32),
            inner: inner.into(),
            room,
        };
        match granted(wish, allowed, &now) {
            None => {}
            Some(Act::Resize(width, height)) => {
                // Where the system lets us choose, there is no event for it.
                if self.windows[at].seek(PhysicalSize::new(width, height)) {
                    let result = self.arrange(at);
                    self.note(result);
                }
            }
            Some(Act::Move(x, y)) => handle.set_outer_position(PhysicalPosition::new(x, y)),
            Some(Act::Minimize) => handle.set_minimized(true),
            Some(Act::Maximize(on)) => handle.set_maximized(on),
            Some(Act::FullScreen(on)) => handle.set_fullscreen(on.then_some(Fullscreen::Borderless(None))),
            Some(Act::CallAttention) => self.windows[at].call(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Standing = Standing {
        alone: true,
        maximized: false,
        full_screen: false,
        cells: Size { rows: 34, columns: 100 },
        cell: (9, 18),
        inner: (916, 652),
        room: Some((1920, 1040)),
    };

    fn cells(columns: usize, rows: usize) -> Wish {
        Wish::Cells(Size { rows, columns })
    }

    #[test]
    fn a_size_leaves_what_is_around_the_text() {
        assert_eq!(granted(cells(132, 40), Allowed::Size, &NOW), Some(Act::Resize(16 + 132 * 9, 40 + 40 * 18)));
        assert_eq!(granted(Wish::Pixels(132 * 9 + 5, 40 * 18), Allowed::Size, &NOW), Some(Act::Resize(16 + 132 * 9, 40 + 40 * 18)));
    }

    #[test]
    fn a_size_stays_on_the_screen_and_large_enough_to_use() {
        assert_eq!(granted(cells(1, 1), Allowed::Size, &NOW), Some(Act::Resize(16 + 40 * 9, 40 + 10 * 18)));
        assert_eq!(granted(cells(65535, 65535), Allowed::Size, &NOW), Some(Act::Resize(16 + 211 * 9, 40 + 55 * 18)));
        let untold = Standing { room: None, ..NOW };
        assert!(granted(cells(65535, 65535), Allowed::Size, &untold).is_some());
        let tiny = Standing { room: Some((10, 10)), ..NOW };
        assert_eq!(granted(cells(80, 24), Allowed::Size, &tiny), None);
    }

    #[test]
    fn the_same_size_again_does_nothing() {
        assert_eq!(granted(cells(100, 34), Allowed::Size, &NOW), None);
        assert_eq!(granted(Wish::Pixels(900, 612), Allowed::Size, &NOW), None);
    }

    #[test]
    fn no_size_for_a_window_that_is_shared_or_fills_the_screen() {
        for now in [Standing { alone: false, ..NOW }, Standing { maximized: true, ..NOW }, Standing { full_screen: true, ..NOW }] {
            assert_eq!(granted(cells(132, 40), Allowed::Everything, &now), None);
        }
    }

    #[test]
    fn the_setting_holds() {
        let all = [
            cells(132, 40),
            Wish::Pixels(500, 500),
            Wish::Place(1, 2),
            Wish::Iconified(true),
            Wish::Iconified(false),
            Wish::Raised(true),
            Wish::Maximized { across: true, down: true },
            Wish::FullScreen(None),
        ];
        assert!(all.iter().all(|&w| granted(w, Allowed::Nothing, &NOW).is_none()));
        assert_eq!(all.iter().filter(|&&w| granted(w, Allowed::Size, &NOW).is_some()).count(), 2);
        assert!(all.iter().all(|&w| granted(w, Allowed::Everything, &NOW).is_some()));
    }

    #[test]
    fn a_window_never_comes_to_the_front() {
        for now in [NOW, Standing { alone: false, ..NOW }] {
            assert_eq!(granted(Wish::Raised(true), Allowed::Everything, &now), Some(Act::CallAttention));
            assert_eq!(granted(Wish::Iconified(false), Allowed::Everything, &now), Some(Act::CallAttention));
        }
    }

    #[test]
    fn what_is_so_already_is_not_done_again() {
        let full = Standing { full_screen: true, ..NOW };
        assert_eq!(granted(Wish::FullScreen(Some(true)), Allowed::Everything, &full), None);
        assert_eq!(granted(Wish::FullScreen(None), Allowed::Everything, &full), Some(Act::FullScreen(false)));
        assert_eq!(granted(Wish::Maximized { across: false, down: false }, Allowed::Everything, &NOW), None);
        assert_eq!(granted(Wish::Maximized { across: true, down: false }, Allowed::Everything, &NOW), None);
    }
}
