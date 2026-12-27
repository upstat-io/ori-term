//! Effects that people write for what the panes show: reading and compiling them beside the
//! windows, and telling each frame where the cursor is and how late it is.

use crate::app::{App, Signal};
use crate::backdrop::under_panes;
use crate::choice::words;
use crate::console::Consoles;
use crate::graphics::Layer;
use crate::pace::sooner;
use crate::room::quad_rect;
use crate::window::Window;
use ori_mux::Session;
use ori_render::effect::{Effects, Given, Maker, Moves, Stage};
use ori_render::quad::Rect;
use ori_render::text::Cells;
use ori_vt::mode::Mode;
use ori_vt::palette::Slot;
use ori_vt::terminal::CursorShape;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;

words! {
    /// When effects that move are drawn again although nothing else changed.
    pub enum Move {
        Changes = "changes",
        Focused = "focused",
        Always = "always",
    }
}

/// What the settings ask for.
#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    pub files: Vec<PathBuf>,
    pub moves: Move,
}

/// How long the cursor or the focus counts as just changed. What people write for them is
/// over well before.
const JUST: Duration = Duration::from_secs(1);
/// The most bytes of a file.
const MOST: usize = 1 << 20;
/// Between two pictures of an effect that never ends. The screen may be faster.
const PACE: Duration = Duration::from_micros(16_600);

/// What came of making them, for the files that were named.
pub struct Made {
    files: Vec<PathBuf>,
    effects: Effects,
    problems: Vec<String>,
}

/// The threads that make effects. Each holds the GPU's device until it is done.
#[derive(Default)]
pub struct Making {
    at_work: usize,
    /// What was drawn with when the GPU failed. One of them may be why, and would be again.
    blamed: Option<Wanted>,
    /// Tells those that are at work that nobody wants what they make.
    stop: Arc<AtomicBool>,
}

impl Making {
    /// One more begins, which has to look at what this gives.
    fn begin(&mut self) -> Arc<AtomicBool> {
        self.at_work += 1;
        self.stop.clone()
    }

    fn ended(&mut self) {
        self.at_work = self.at_work.saturating_sub(1);
    }

    /// Has all of them end early. Those that begin later are not meant.
    pub fn give_up(&mut self) {
        std::mem::take(&mut self.stop).store(true, Ordering::Relaxed);
    }

    pub fn blame(&mut self, wanted: Wanted) {
        self.blamed = Some(wanted);
    }

    /// Whether these are to be made. Reading the settings again is no reason to try the
    /// blamed ones once more, but a change to them is.
    fn takes(&mut self, wanted: &Wanted) -> bool {
        if self.blamed.as_ref() != Some(wanted) {
            self.blamed = None;
        }
        !wanted.files.is_empty() && self.blamed.is_none()
    }

    /// Whether none holds a device any more.
    pub fn is_over(&self) -> bool {
        self.at_work == 0
    }
}

/// Says that a thread is done, even if the driver brought it down.
struct Last(EventLoopProxy<Signal>, Option<Box<Made>>);

impl Drop for Last {
    fn drop(&mut self) {
        let _ = self.0.send_event(Signal::Effects(self.1.take()));
    }
}

impl std::fmt::Debug for Made {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Made({:?})", self.files)
    }
}

/// How far the effects of one window are.
pub struct Motion {
    stage: Option<Stage>,
    given: Box<Given>,
    start: Instant,
    /// When the cursor or the focus last changed.
    changed: Instant,
    focused: bool,
}

/// How the window's cursor looks to an effect.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Seen {
    place: [f32; 4],
    color: [f32; 4],
    style: i32,
}

impl Motion {
    fn new(now: Instant) -> Self {
        Self { stage: None, given: Box::default(), start: now, changed: now, focused: false }
    }

    fn step(&mut self, now: Instant, focused: bool, cursor: Option<Seen>) {
        let given = &mut *self.given;
        let time = now.duration_since(self.start).as_secs_f32();
        (given.since_last, given.time) = (time - given.time, time);
        given.rate = if given.since_last > 0.0 { 1.0 / given.since_last } else { 0.0 };
        given.frame = given.frame.wrapping_add(1);
        given.focused = focused as i32;
        if focused != self.focused {
            (self.focused, self.changed) = (focused, now);
            if focused {
                given.focus_came = time;
            }
        }
        given.cursor_shows = cursor.is_some() as i32;
        if let Some(seen) = cursor
            && (seen.place, seen.color, seen.style) != (given.cursor, given.cursor_color, given.cursor_style)
        {
            // The first one came from nowhere.
            let first = given.cursor[2] == 0.0;
            let from = if first { seen } else { Seen { place: given.cursor, color: given.cursor_color, style: given.cursor_style } };
            (given.cursor_before, given.cursor_color_before, given.cursor_style_before) = (from.place, from.color, from.style);
            (given.cursor, given.cursor_color, given.cursor_style) = (seen.place, seen.color, seen.style);
            (given.cursor_changed, self.changed) = (time, now);
        }
    }

    /// When the next picture is due, if anything still moves.
    fn next(&self, now: Instant, effects: Moves, wanted: Move) -> Option<Instant> {
        let moving = match (effects, wanted) {
            (Moves::Never, _) => false,
            (_, Move::Always) => true,
            (Moves::After, _) => now.duration_since(self.changed) < JUST,
            (Moves::Always, Move::Focused) => self.focused,
            (Moves::Always, Move::Changes) => false,
        };
        moving.then(|| now + PACE)
    }
}

/// The number that effects know a cursor by, and its size.
fn shape(cursor: CursorShape, cells: &Cells, thick: i32) -> (i32, i32, i32) {
    let thin = cells.thin(thick);
    match cursor {
        CursorShape::Block => (0, cells.width, cells.height),
        CursorShape::Bar => (2, thin.min(cells.width), cells.height),
        CursorShape::Underline => (3, cells.width, thin.min(cells.height)),
    }
}

fn color([r, g, b]: [u8; 3]) -> [f32; 4] {
    [r, g, b, 255].map(|c| c as f32 / 255.0)
}

impl Window {
    /// Brings what effects are told up to date for a new picture.
    pub fn tell_effects(&mut self, effects: Option<&Effects>, wanted: Move, session: &Session, consoles: &Consoles) {
        let Some(effects) = effects.filter(|e| !e.is_empty()) else {
            self.motion = None;
            return;
        };
        let now = Instant::now();
        let area = under_panes(&self.layout);
        let solid = self.ground() == u8::MAX;
        let motion = self.motion.get_or_insert_with(|| Motion::new(now));
        let tab = session.window(self.id).map(|w| w.active());
        let pane = tab.and_then(|t| t.panes().into_iter().find(|p| p.id == t.focused()));
        let place = pane.as_ref().and_then(|p| self.layout.pane(p.id)).map(quad_rect);
        let mut cursor = None;
        if let Some(console) = pane.and_then(|p| consoles.get(&p.content)) {
            let Rect { x, y, width, .. } = console.caret();
            let cells = Cells { width, ..console.site.cells };
            let thick = console.pane.thickness();
            console.pane.with(|t| {
                let palette = t.palette();
                let of = |slot| palette.get(slot).map(color);
                let given = &mut *motion.given;
                for (index, to) in given.palette.iter_mut().enumerate() {
                    *to = of(Slot::Indexed(index as u8)).unwrap_or_default();
                }
                given.foreground = of(Slot::Foreground).unwrap_or_default();
                given.background = of(Slot::Background).unwrap_or_default();
                given.cursor_ground = of(Slot::Cursor).unwrap_or(given.foreground);
                given.cursor_text = of(Slot::CursorText).unwrap_or(given.background);
                given.selection = of(Slot::SelectionBackground).unwrap_or(given.foreground);
                given.selection_text = of(Slot::SelectionForeground).unwrap_or(given.background);
                let (style, width, height) = shape(t.cursor_shape(), &cells, thick);
                // Out of view when the pane is scrolled back.
                let in_view = place.is_some_and(|p| x >= p.x && y >= p.y && x < p.x + p.width && y < p.y + p.height);
                if t.mode(Mode::CursorVisible) && in_view {
                    let lower = y + cells.height - area.y;
                    cursor = Some(Seen { place: [(x - area.x) as f32, lower as f32, width as f32, height as f32], color: given.cursor_ground, style });
                }
            });
        }
        let size = [area.width as f32, area.height as f32, 1.0];
        (motion.given.size, motion.given.channels[0]) = (size, [size[0], size[1], 1.0, 0.0]);
        motion.given.solid = solid as i32 as f32;
        motion.step(now, self.focused, cursor);
        if let Some(due) = motion.next(now, effects.moves(), wanted) {
            // It is drawn anew then, whether or not a program has printed.
            self.picture.moving = true;
            sooner(&mut self.deadline, due);
        }
    }
}

/// What a window gives to be drawn through effects.
pub fn layer(motion: &mut Option<Motion>, area: Rect, under: usize) -> Option<Layer<'_>> {
    motion.as_mut().map(|m| Layer { stage: &mut m.stage, area, under, given: &m.given })
}

/// Reads the file of an effect.
fn read(path: &Path) -> Result<String, String> {
    let bytes = crate::backdrop::read(path, MOST).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|_| "not a text file".into())
}

impl App {
    /// Has the effects made that the settings name, unless they are there or on their way.
    pub fn follow_effects(&mut self) {
        let wanted = &self.settings.now.effects;
        let files = if self.making.takes(wanted) { wanted.files.clone() } else { Vec::new() };
        let Some(graphics) = self.graphics.as_mut().filter(|g| g.asked != files) else { return };
        graphics.asked = files.clone();
        self.making.give_up();
        if files.is_empty() {
            graphics.effects = None;
            return;
        }
        let (maker, proxy) = (Maker::new(&graphics.gpu, &graphics.renderer), self.proxy.clone());
        let stop = self.making.begin();
        let work = move || {
            // The maker goes first, and the device with it.
            let mut last = Last(proxy, None);
            let maker = maker;
            let mut problems = Vec::new();
            let mut list = Vec::new();
            for file in &files {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                match read(file).and_then(|source| maker.effect(&source)) {
                    Ok(effect) => list.push(effect),
                    Err(why) => problems.push(format!("Could not use shader file {}: {why}", file.display())),
                }
            }
            last.1 = Some(Box::new(Made { files, effects: maker.finish(list), problems }));
        };
        if let Err(error) = std::thread::Builder::new().name("effects".into()).spawn(work) {
            self.making.ended();
            self.fail(format!("Could not use shaders: {error}"));
        }
    }

    pub fn effects_came(&mut self, made: Option<Box<Made>>) {
        self.making.ended();
        let Some(made) = made else { return };
        // The settings may name others by now.
        let Some(graphics) = self.graphics.as_mut().filter(|g| g.asked == made.files) else { return };
        graphics.effects = Some(made.effects);
        self.windows.iter_mut().for_each(Window::refresh);
        if !made.problems.is_empty() {
            self.fail(made.problems.join("; "));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_that_a_gpu_failed_with_stay_off_until_they_are_changed() {
        let mut making = Making::default();
        let of = |names: &[&str], moves| Wanted { files: names.iter().map(PathBuf::from).collect(), moves };
        let (none, rain, glow) = (of(&[], Move::Changes), of(&["rain"], Move::Changes), of(&["rain", "glow"], Move::Changes));
        assert!(making.takes(&rain) && !making.takes(&none));
        making.blame(rain.clone());
        assert!(!making.takes(&rain) && !making.takes(&rain), "only read again");
        assert!(making.takes(&glow) && making.takes(&rain));
        making.blame(rain.clone());
        assert!(making.takes(&of(&["rain"], Move::Always)), "they move otherwise");
        making.blame(rain.clone());
        assert!(!making.takes(&none) && making.takes(&rain), "taken out and named again");
    }

    #[test]
    fn a_device_is_free_when_every_thread_that_had_it_is_done() {
        let mut making = Making::default();
        assert!(making.is_over(), "nothing has begun");
        let (first, second) = (making.begin(), making.begin());
        making.give_up();
        assert!(first.load(Ordering::Relaxed) && second.load(Ordering::Relaxed));
        assert!(!making.begin().load(Ordering::Relaxed), "a later one is wanted");
        for left in [2, 1, 0] {
            assert!(!making.is_over());
            making.ended();
            assert_eq!(making.is_over(), left == 0);
        }
    }

    #[test]
    fn an_effect_hears_of_a_cursor_as_thick_as_the_person_wants_it() {
        let cells = Cells { size: 15.0, width: 9, height: 20, baseline: 15, light: 1, underline: 17, under: 1, strike: 10 };
        for (thick, wide, tall) in [(0, 2, 2), (1, 1, 1), (4, 4, 4), (50, 9, 20)] {
            let all = [CursorShape::Block, CursorShape::Bar, CursorShape::Underline].map(|c| shape(c, &cells, thick));
            assert_eq!(all, [(0, 9, 20), (2, wide, 20), (3, 9, tall)], "{thick}");
        }
    }

    fn at(x: f32) -> Option<Seen> {
        Some(Seen { place: [x, 20.0, 8.0, 20.0], color: [1.0; 4], style: 0 })
    }

    #[test]
    fn an_effect_hears_when_and_from_where_the_cursor_went() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut motion = Motion::new(start);
        motion.step(after(500), true, at(8.0));
        assert_eq!((motion.given.cursor_before[0], motion.given.cursor_changed, motion.given.focus_came), (8.0, 0.5, 0.5));
        motion.step(after(1000), true, at(8.0));
        assert_eq!((motion.given.cursor_changed, motion.given.since_last, motion.given.frame), (0.5, 0.5, 2));
        motion.step(after(1500), true, at(16.0));
        assert_eq!((motion.given.cursor_before[0], motion.given.cursor[0], motion.given.cursor_changed), (8.0, 16.0, 1.5));
        // One that hides keeps its place.
        motion.step(after(2000), true, None);
        assert_eq!((motion.given.cursor[0], motion.given.cursor_shows, motion.given.cursor_changed), (16.0, 0, 1.5));
    }

    #[test]
    fn nothing_moves_for_ever_unless_the_person_wants_it() {
        let start = Instant::now();
        let mut motion = Motion::new(start);
        motion.step(start, true, at(8.0));
        let late = start + JUST;
        for (effects, wanted, soon, later) in [
            (Moves::Never, Move::Always, false, false),
            (Moves::After, Move::Changes, true, false),
            (Moves::After, Move::Focused, true, false),
            (Moves::Always, Move::Changes, false, false),
            (Moves::Always, Move::Focused, true, true),
            (Moves::Always, Move::Always, true, true),
        ] {
            assert_eq!([start, late].map(|now| motion.next(now, effects, wanted).is_some()), [soon, later], "{effects:?} {wanted:?}");
        }
        motion.step(late, false, at(8.0));
        assert!(motion.next(late + JUST, Moves::Always, Move::Focused).is_none(), "not without the focus");
    }
}
