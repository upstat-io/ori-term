//! The colour of a brush at a point.

use super::blend::Rgba;
use harfrust::font::glyph::color::{Brush, Extend};
use read_fonts::types::Point;

pub enum Paint {
    Solid(Rgba),
    Gradient {
        shape: Shape,
        extend: Extend,
        /// Offsets from 0 to 1 in order, with their colours.
        stops: Vec<(f32, Rgba)>,
    },
}

/// What turns a point into an offset along the stops.
pub enum Shape {
    Linear { from: Point<f32>, to: Point<f32> },
    /// Circles that move and grow from the first to the second and beyond.
    Radial { from: Point<f32>, from_radius: f32, to: Point<f32>, to_radius: f32 },
    /// Angles in degrees, clockwise.
    Sweep { centre: Point<f32>, start: f32, end: f32 },
}

impl Paint {
    /// `color` looks up a palette entry and applies an alpha to it.
    pub fn new(brush: &Brush<'_>, color: impl Fn(u16, f32) -> Rgba) -> Self {
        let (shape, stops, extend) = match *brush {
            Brush::Solid { palette_index, alpha } => return Self::Solid(color(palette_index, alpha)),
            Brush::LinearGradient { p0, p1, color_stops, extend } => (Shape::Linear { from: p0, to: p1 }, color_stops, extend),
            Brush::RadialGradient { c0, r0, c1, r1, color_stops, extend } => {
                (Shape::Radial { from: c0, from_radius: r0, to: c1, to_radius: r1 }, color_stops, extend)
            }
            Brush::SweepGradient { c0, start_angle, end_angle, color_stops, extend } => {
                (Shape::Sweep { centre: c0, start: start_angle, end: end_angle }, color_stops, extend)
            }
        };
        Self::Gradient { shape, extend, stops: stops.iter().map(|s| (s.offset, color(s.palette_index, s.alpha))).collect() }
    }

    pub fn color(&self, x: f32, y: f32) -> Rgba {
        match self {
            Self::Solid(color) => *color,
            Self::Gradient { shape, extend, stops } => shape.offset(x, y).map_or([0.0; 4], |t| between(stops, extended(*extend, t))),
        }
    }
}

impl Shape {
    /// `None` where the gradient paints nothing.
    fn offset(&self, x: f32, y: f32) -> Option<f32> {
        match *self {
            Self::Linear { from, to } => {
                let (dx, dy) = (to.x - from.x, to.y - from.y);
                Some(((x - from.x) * dx + (y - from.y) * dy) / (dx * dx + dy * dy))
            }
            Self::Radial { from, from_radius, to, to_radius } => {
                // The point lies on the circle at offset t when
                // |p - from - t * (to - from)| = from_radius + t * grow. The
                // squares cancel nearly to nothing, hence the double precision.
                let [px, py] = [x - from.x, y - from.y].map(f64::from);
                let [dx, dy] = [to.x - from.x, to.y - from.y].map(f64::from);
                let (radius, grow) = (from_radius as f64, to_radius as f64 - from_radius as f64);
                let a = dx * dx + dy * dy - grow * grow;
                let b = px * dx + py * dy + radius * grow;
                let c = px * px + py * py - radius * radius;
                let roots = if a.abs() < 1e-6 {
                    [c / (2.0 * b); 2]
                } else {
                    let root = (b * b - a * c).sqrt();
                    [(b + root) / a, (b - root) / a]
                };
                // The circle painted last is on top. No root is a number that
                // compares, so points outside every circle drop out here.
                roots.into_iter().filter(|t| t.is_finite() && radius + t * grow >= 0.0).reduce(f64::max).map(|t| t as f32)
            }
            Self::Sweep { centre, start, end } => {
                let angle = 360.0 - (y - centre.y).atan2(x - centre.x).to_degrees().rem_euclid(360.0);
                Some((angle - start) / (end - start))
            }
        }
    }
}

fn extended(extend: Extend, t: f32) -> f32 {
    match extend {
        Extend::Repeat => t.rem_euclid(1.0),
        Extend::Reflect => 1.0 - (t.rem_euclid(2.0) - 1.0).abs(),
        _ => t.clamp(0.0, 1.0),
    }
}

/// The colour at an offset. The last of several stops in one place wins.
fn between(stops: &[(f32, Rgba)], t: f32) -> Rgba {
    let next = stops.iter().position(|s| s.0 > t).unwrap_or(stops.len());
    match (next.checked_sub(1).map(|i| stops[i]), stops.get(next)) {
        (Some((start, a)), Some(&(end, b))) => {
            let share = (t - start) / (end - start);
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * share)
        }
        (Some((_, only)), None) | (None, Some(&(_, only))) => only,
        (None, None) => [0.0; 4],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba = [1.0, 0.0, 0.0, 1.0];
    const BLUE: Rgba = [0.0, 0.0, 1.0, 1.0];

    /// How blue a red to blue gradient is at a point on the x axis.
    fn blue(shape: Shape, extend: Extend, x: f32) -> f32 {
        Paint::Gradient { shape, extend, stops: vec![(0.0, RED), (1.0, BLUE)] }.color(x, 0.0)[2]
    }

    #[test]
    fn a_linear_gradient_extends_in_each_mode() {
        let at = |extend, x| blue(Shape::Linear { from: Point::new(0.0, 0.0), to: Point::new(10.0, 0.0) }, extend, x);
        for (extend, x, expected) in [
            (Extend::Pad, 5.0, 0.5),
            (Extend::Pad, -3.0, 0.0),
            (Extend::Pad, 13.0, 1.0),
            (Extend::Repeat, 13.0, 0.3),
            (Extend::Repeat, -2.0, 0.8),
            (Extend::Reflect, 13.0, 0.7),
            (Extend::Reflect, -2.0, 0.2),
        ] {
            assert!((at(extend, x) - expected).abs() < 1e-5, "{extend:?} at {x}");
        }
    }

    #[test]
    fn circles_of_one_size_paint_a_band_and_growing_ones_a_cone() {
        let band = || Shape::Radial { from: Point::new(0.0, 0.0), from_radius: 5.0, to: Point::new(10.0, 0.0), to_radius: 5.0 };
        // The circles at 0.5 and at 1.5 both pass through here.
        assert!((band().offset(10.0, 0.0).unwrap() - 1.5).abs() < 1e-5);
        assert_eq!(band().offset(10.0, 6.0), None);
        let cone = Shape::Radial { from: Point::new(0.0, 0.0), from_radius: 0.0, to: Point::new(10.0, 0.0), to_radius: 5.0 };
        assert!((cone.offset(15.0, 0.0).unwrap() - 3.0).abs() < 1e-5);
        assert_eq!(cone.offset(-1.0, 0.0), None);
        let ring = Shape::Radial { from: Point::new(0.0, 0.0), from_radius: 2.0, to: Point::new(0.0, 0.0), to_radius: 4.0 };
        assert!((ring.offset(0.0, -3.0).unwrap() - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_sweep_turns_clockwise() {
        let sweep = Shape::Sweep { centre: Point::new(0.0, 0.0), start: 0.0, end: 360.0 };
        assert!((sweep.offset(0.0, -1.0).unwrap() - 0.25).abs() < 1e-5);
        assert!((sweep.offset(0.0, 1.0).unwrap() - 0.75).abs() < 1e-5);
    }

    #[test]
    fn stops_in_one_place_make_a_hard_edge() {
        let stops = [(0.0, RED), (0.5, RED), (0.5, BLUE), (1.0, BLUE)];
        assert_eq!((between(&stops, 0.49), between(&stops, 0.5)), (RED, BLUE));
    }
}
