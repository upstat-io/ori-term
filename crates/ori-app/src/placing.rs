//! Where windows go on the screens. Nothing here knows the app or asks the system.

use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;

/// Where a screen is, how large, and its scale.
pub type Screen = (PhysicalPosition<i32>, PhysicalSize<u32>, f64);

/// A part of a screen: its corner and how large it is.
pub type Room = (PhysicalPosition<f64>, PhysicalSize<f64>);

pub fn screens(event_loop: &ActiveEventLoop) -> Vec<Screen> {
    event_loop.available_monitors().map(|s| (s.position(), s.size(), s.scale_factor())).collect()
}

/// Where a window goes so that no edge of it lies outside the free part of the screen, as
/// far as it has room there. Its upper left corner counts most.
pub fn inside(place: PhysicalPosition<i32>, size: PhysicalSize<u32>, (corner, room): Room) -> PhysicalPosition<i32> {
    let within = |at: i32, long: u32, from: f64, free: f64| f64::from(at).min(from + free - f64::from(long)).max(from) as i32;
    PhysicalPosition::new(within(place.x, size.width, corner.x, room.width), within(place.y, size.height, corner.y, room.height))
}

/// The screen, by its number, that a place from before is on.
fn screen_at((x, y): (i32, i32), size: LogicalSize<f64>, screens: &[Screen]) -> Option<usize> {
    let holds = |from: i32, long: u32, at: i32| (i64::from(from)..i64::from(from) + i64::from(long)).contains(&i64::from(at));
    let on = |x: i32, y: i32| screens.iter().position(|(corner, room, _)| holds(corner.x, room.width, x) && holds(corner.y, room.height, y));
    // One that hung over the left or the upper edge has its middle on the screen.
    on(x, y).or_else(|| {
        screens.iter().position(|(corner, room, scale)| {
            let size = size.to_physical::<i32>(*scale);
            holds(corner.x, room.width, x.saturating_add(size.width / 2)) && holds(corner.y, room.height, y.saturating_add(size.height / 2))
        })
    })
}

/// A place from before, or from the settings, as far as there is still a screen there. All of
/// the window is on it then.
pub fn placed(at: (i32, i32), size: LogicalSize<f64>, screens: &[Screen]) -> Option<PhysicalPosition<i32>> {
    let (corner, room, scale) = &screens[screen_at(at, size, screens)?];
    Some(inside(at.into(), size.to_physical(*scale), (corner.cast(), room.cast())))
}

/// Moves each window that would come back exactly where another one is, as nobody would find the
/// one behind. It goes down and right by a title bar, so that both can be seen and taken hold of.
/// All others stay where they were, also where they overlap. What the system leaves free of a
/// screen is asked for only if one has to move.
pub fn apart<'a>(windows: impl Iterator<Item = (&'a mut (i32, i32), LogicalSize<f64>)>, mut taken: Vec<(i32, i32)>, screens: &[Screen], bar: f64, free: impl Fn(usize) -> Room) {
    for (at, size) in windows {
        // Without its screen the system finds a place for it.
        let (Some(screen), Some(there)) = (screen_at(*at, size, screens), placed(*at, size, screens)) else { continue };
        let mut there = there.into();
        if taken.contains(&there) {
            let (corner, whole, scale) = &screens[screen];
            let (size, step) = (size.to_physical(*scale), (bar * scale).round() as i32);
            let another = |room| free_place(there, size, step, room, &taken);
            // A window that is too large for the free part may still have room on the screen.
            if let Some(better) = another(free(screen)).or_else(|| another((corner.cast(), whole.cast()))) {
                (there, *at) = (better, better);
            }
        }
        taken.push(there);
    }
}

/// The next place on the way down and right that no window has. At the edge the way begins again
/// at the upper left corner, each time a step further to the right. None if there is no room.
fn free_place(from: (i32, i32), size: PhysicalSize<f64>, step: i32, (corner, room): Room, taken: &[(i32, i32)]) -> Option<(i32, i32)> {
    let fits = |at: &(i32, i32)| {
        let (x, y) = (f64::from(at.0), f64::from(at.1));
        x >= corner.x && y >= corner.y && x + size.width <= corner.x + room.width && y + size.height <= corner.y + room.height
    };
    let step = step.max(1);
    let way = |start: (i32, i32)| (0..).map(move |n| (start.0 + n * step, start.1 + n * step)).take_while(fits);
    let (left, top) = (corner.x.ceil() as i32, corner.y.ceil() as i32);
    let again = (0..).map(|lap| (left + lap * step, top)).take_while(fits);
    way((from.0 + step, from.1 + step)).chain(again.flat_map(way)).find(|at| !taken.contains(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: LogicalSize<f64> = LogicalSize::new(800.0, 600.0);
    const BAR: f64 = 36.0;

    fn screen(x: i32, width: u32, height: u32, scale: f64) -> Screen {
        (PhysicalPosition::new(x, 0), PhysicalSize::new(width, height), scale)
    }

    /// Where windows of one size come back, with a bar of 40 at the lower edge of each screen.
    fn back<const N: usize>(mut places: [(i32, i32); N], open: &[(i32, i32)], screens: &[Screen]) -> [(i32, i32); N] {
        let free = |at: usize| (screens[at].0.cast(), PhysicalSize::new(f64::from(screens[at].1.width), f64::from(screens[at].1.height) - 40.0));
        apart(places.iter_mut().map(|at| (at, SIZE)), open.to_vec(), screens, BAR, free);
        places
    }

    #[test]
    fn a_place_from_before_counts_only_while_a_screen_is_there() {
        let screens = [screen(0, 1920, 1080, 1.0), screen(1920, 3840, 2160, 2.0)];
        let at = |x, y| placed((x, y), SIZE, &screens).map(<(i32, i32)>::from);
        assert_eq!(at(100, 50), Some((100, 50)));
        assert_eq!(at(1900, 900), Some((1120, 480)), "all of it is on the screen that has its corner");
        assert_eq!(at(-200, -10), Some((0, 0)), "it hung over the edge");
        assert_eq!(at(5000, 2000), Some((4160, 960)), "it is larger where the scale is");
        assert_eq!(at(-900, 50), None, "that screen is gone");
        assert_eq!(at(i32::MAX, i32::MIN), None);
    }

    #[test]
    fn windows_of_one_place_come_back_a_title_bar_apart() {
        let screens = [screen(0, 1920, 1080, 1.0)];
        assert_eq!(back([(100, 50); 3], &[], &screens), [(100, 50), (136, 86), (172, 122)]);
        assert_eq!(back([(100, 50), (136, 86), (100, 50)], &[], &screens), [(100, 50), (136, 86), (172, 122)], "the next place is taken too");
        assert_eq!(back([(100, 50)], &[(100, 50)], &screens), [(136, 86)], "one is open there");
        assert_eq!(back([(100, 50), (101, 50), (100, 49)], &[(300, 50)], &screens), [(100, 50), (101, 50), (100, 49)], "they only overlap");
    }

    #[test]
    fn what_was_moved_stays_there_at_the_next_start() {
        let screens = [screen(0, 1920, 1080, 1.0), screen(1920, 2880, 1620, 1.5)];
        let once = back([(100, 50), (100, 50), (1100, 430), (1100, 430), (2000, 90), (2000, 90)], &[], &screens);
        assert_eq!(back(once, &[], &screens), once);
        let made = once.map(|at| placed(at, SIZE, &screens).map(<(i32, i32)>::from));
        assert_eq!(made, once.map(Some), "and is not moved once more when the window is made");
    }

    #[test]
    fn at_the_edge_it_begins_again_at_the_upper_left() {
        let screens = [screen(0, 1920, 1080, 1.0)];
        // The free part ends at 1040, so no window begins below 440 there.
        assert_eq!(back([(500, 420), (500, 420)], &[], &screens), [(500, 420), (0, 0)]);
        assert_eq!(back([(1120, 100); 3], &[], &screens), [(1120, 100), (0, 0), (36, 36)]);
        assert_eq!(back([(1900, 900), (1910, 910)], &[], &screens), [(1900, 900), (0, 0)], "both would come to the corner");
    }

    #[test]
    fn each_screen_has_its_own_edge_and_step() {
        let screens = [screen(0, 1920, 1080, 1.0), screen(1920, 2880, 1620, 1.5)];
        assert_eq!(back([(2000, 90), (2000, 90), (100, 90), (100, 90)], &[], &screens), [(2000, 90), (2054, 144), (100, 90), (136, 126)]);
        assert_eq!(back([(3600, 700), (3600, 700)], &[], &screens), [(3600, 700), (1920, 0)], "a window is 1200 wide there");
    }

    #[test]
    fn without_its_screen_a_window_is_left_to_the_system() {
        let screens = [screen(0, 1920, 1080, 1.0)];
        assert_eq!(back([(2500, 90), (2500, 90), (100, 50)], &[], &screens), [(2500, 90), (2500, 90), (100, 50)]);
    }

    #[test]
    fn many_windows_all_have_a_place_of_their_own_and_too_many_end() {
        let screens = [screen(0, 1920, 1080, 1.0)];
        let mut all = back([(0, 0); 200], &[], &screens).to_vec();
        assert!(all.iter().all(|(x, y)| (0..=1120).contains(x) && (0..=440).contains(y)));
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 200);
        // One as large as the screen has nowhere to go.
        assert_eq!(back([(0, 0); 2], &[], &[screen(0, 800, 600, 1.0)]), [(0, 0); 2]);
        // As high as the screen, but not as wide: there is room beside it.
        assert_eq!(back([(0, 0); 2], &[], &[screen(0, 900, 600, 1.0)]), [(0, 0), (36, 0)]);
    }
}
