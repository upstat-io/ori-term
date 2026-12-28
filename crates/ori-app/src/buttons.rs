//! The buttons that close, minimize and maximize a window: which there are, at which end of
//! the bar, and what they look like. A desktop has its own of each, and ours are for where
//! none is known.

use ori_render::ori_font::Drawing;
use ori_render::quad::Rgba;
use std::sync::{Arc, LazyLock};

/// The side of the gear. The rim and the teeth lie on whole pixels then at a scale of 1, where
/// there are the fewest to tell it by.
pub const GEAR: f64 = 16.0;

/// A thin rim with eight teeth and the hole of its axle, as heavy as the lines of the buttons
/// that close and maximize. As one line around all teeth it is a blur at a scale of 1. Round
/// shapes need smooth edges, which the signs made of whole pixels do not have.
pub fn gear() -> Arc<Drawing> {
    static MADE: LazyLock<Arc<Drawing>> = LazyLock::new(|| {
        let teeth = "M8 1.2v2.4M8 12.4v2.4M1.2 8h2.4M12.4 8h2.4M3.2 3.2l1.7 1.7M11.1 11.1l1.7 1.7M12.8 3.2l-1.7 1.7M4.9 11.1l-1.7 1.7";
        let svg = format!(r##"<svg viewBox="0 0 16 16"><g fill="none" stroke="#000"><circle cx="8" cy="8" r="4.5"/><circle cx="8" cy="8" r="1.75"/><path stroke-width="2" d="{teeth}"/></g></svg>"##);
        Arc::new(Drawing::parse(&svg).expect("it is one of those that are read"))
    });
    MADE.clone()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Minimize,
    Maximize,
    Close,
}

/// The buttons at the left and at the right end, from left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Order {
    pub left: [Option<Button>; 3],
    pub right: [Option<Button>; 3],
}

impl Default for Order {
    fn default() -> Self {
        Self { left: [None; 3], right: [Button::Minimize, Button::Maximize, Button::Close].map(Some) }
    }
}

impl Order {
    /// From the words that desktops have for it, such as `icon:minimize,maximize,close`.
    /// What else may stand there has no place in our bar.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    pub fn parse(text: &str) -> Self {
        let mut seen = Vec::new();
        let mut end = |words: &str| {
            let mut out = [None; 3];
            let known = words.split(',').filter_map(|word| match word.trim() {
                "minimize" => Some(Button::Minimize),
                "maximize" => Some(Button::Maximize),
                "close" => Some(Button::Close),
                _ => None,
            });
            for (place, button) in known.filter(|b| !seen.contains(b)).collect::<Vec<_>>().into_iter().take(3).enumerate() {
                if !seen.contains(&button) {
                    seen.push(button);
                    out[place] = Some(button);
                }
            }
            out
        };
        let (left, right) = text.split_once(':').unwrap_or((text, ""));
        Self { left: end(left), right: end(right) }
    }
}

/// The colour of a drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(not(any(target_os = "linux", windows, test)), allow(dead_code))]
pub enum Ink {
    /// Its own, unless nobody could see that on our bar.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    Own,
    /// That of text, with so much of it.
    Text(u8),
    /// This one in every theme.
    #[cfg_attr(not(windows), allow(dead_code))]
    Exactly(Rgba),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub drawing: Arc<Drawing>,
    pub side: f64,
    pub ink: Ink,
}

/// A button as it is, and as it is under the pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub plain: Vec<Layer>,
    pub hovered: Vec<Layer>,
    /// What then fills the whole of its room.
    pub behind: Option<Ink>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Faces {
    pub minimize: Face,
    pub maximize: Face,
    /// In place of the last while the window is maximized.
    pub restore: Face,
    pub close: Face,
    /// The room that each takes along the bar.
    pub width: f64,
    /// The room beside them, which keeps round ones off the corner.
    pub margin: f64,
}

/// The buttons of all windows. Without faces they look like the rest of the bar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Controls {
    pub order: Order,
    pub faces: Option<Faces>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use Button::{Close, Maximize, Minimize};

    #[test]
    fn the_gear_is_the_same_from_all_four_sides() {
        for side in [16, 20, 24, 28, 32, 40, 48] {
            let made = gear().draw(side, None);
            let seen = |x: u32, y: u32| made.data[4 * (y * side + x) as usize + 3] as i32;
            let apart = |(x, y)| [seen(side - 1 - x, y), seen(x, side - 1 - y), seen(y, x)].map(|other| (other - seen(x, y)).abs()).into_iter().max();
            let most = (0..side).flat_map(|x| (0..side).map(move |y| (x, y))).filter_map(apart).max();
            // Curves are rounded a little differently on each side. So little of 255 is not seen.
            assert!(most <= Some(20), "{side}: {most:?}");
            // The hole in the middle and the ring around the axle stay open.
            let above = |far: f64| seen(side / 2, ((8.0 - far) * side as f64 / 16.0) as u32);
            let (hole, axle, open, rim) = (above(0.0), above(1.75), above(3.125), above(4.5));
            assert!(2 * hole < axle && 2 * open < axle && 2 * open < rim, "{side}: {hole} {axle} {open} {rim}");
        }
    }

    #[test]
    fn the_order_is_read_as_desktops_write_it() {
        let read = |text| {
            let order = Order::parse(text);
            (order.left.into_iter().flatten().collect::<Vec<_>>(), order.right.into_iter().flatten().collect::<Vec<_>>())
        };
        assert_eq!(read("icon:minimize,maximize,close"), (vec![], vec![Minimize, Maximize, Close]));
        assert_eq!(read("appmenu:close"), (vec![], vec![Close]));
        assert_eq!(read("close,minimize,maximize:menu"), (vec![Close, Minimize, Maximize], vec![]));
        assert_eq!(read("close:spacer, maximize"), (vec![Close], vec![Maximize]));
        assert_eq!(read(":"), (vec![], vec![]));
        assert_eq!(read(""), (vec![], vec![]));
        assert_eq!(read("close,close:close"), (vec![Close], vec![]), "each is there once");
        assert_eq!(Order::parse(":minimize,maximize,close"), Order::default());
    }
}
