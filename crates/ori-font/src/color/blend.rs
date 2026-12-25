//! Composite modes, as defined by <https://www.w3.org/TR/compositing-1/>.

use harfrust::font::glyph::color::CompositeMode;

/// Red, green, blue and alpha from 0 to 1, the colours multiplied by alpha.
pub type Rgba = [f32; 4];

/// Combines a source with the backdrop beneath it.
pub fn blend(mode: CompositeMode, source: Rgba, backdrop: Rgba) -> Rgba {
    use CompositeMode::*;
    let (s, b) = (source[3], backdrop[3]);
    let (keep_source, keep_backdrop) = match mode {
        Clear => (0.0, 0.0),
        Src => (1.0, 0.0),
        Dest => (0.0, 1.0),
        SrcOver => (1.0, 1.0 - s),
        DestOver => (1.0 - b, 1.0),
        SrcIn => (b, 0.0),
        DestIn => (0.0, s),
        SrcOut => (1.0 - b, 0.0),
        DestOut => (0.0, 1.0 - s),
        SrcAtop => (b, 1.0 - s),
        DestAtop => (1.0 - b, s),
        Xor => (1.0 - b, 1.0 - s),
        Plus => (1.0, 1.0),
        _ => return mix(mode, source, backdrop),
    };
    std::array::from_fn(|i| (source[i] * keep_source + backdrop[i] * keep_backdrop).min(1.0))
}

/// The modes that compute a new colour where source and backdrop overlap.
fn mix(mode: CompositeMode, source: Rgba, backdrop: Rgba) -> Rgba {
    let (s, b) = (source[3], backdrop[3]);
    let straight = |c: Rgba| if c[3] > 0.0 { [c[0] / c[3], c[1] / c[3], c[2] / c[3]] } else { [0.0; 3] };
    let (cs, cb) = (straight(source), straight(backdrop));
    let mixed = match mode {
        CompositeMode::HslHue => with_luminosity(with_saturation(cs, saturation(cb)), luminosity(cb)),
        CompositeMode::HslSaturation => with_luminosity(with_saturation(cb, saturation(cs)), luminosity(cb)),
        CompositeMode::HslColor => with_luminosity(cs, luminosity(cb)),
        CompositeMode::HslLuminosity => with_luminosity(cb, luminosity(cs)),
        _ => std::array::from_fn(|i| channel(mode, cs[i], cb[i])),
    };
    let color = |i: usize| source[i] * (1.0 - b) + backdrop[i] * (1.0 - s) + mixed[i] * s * b;
    [color(0), color(1), color(2), s + b - s * b]
}

fn channel(mode: CompositeMode, s: f32, b: f32) -> f32 {
    use CompositeMode::*;
    let hard_light = |s: f32, b: f32| if s <= 0.5 { 2.0 * s * b } else { 1.0 - 2.0 * (1.0 - s) * (1.0 - b) };
    match mode {
        Multiply => s * b,
        Screen => s + b - s * b,
        Overlay => hard_light(b, s),
        HardLight => hard_light(s, b),
        Darken => s.min(b),
        Lighten => s.max(b),
        ColorDodge if b <= 0.0 => 0.0,
        ColorDodge if s >= 1.0 => 1.0,
        ColorDodge => (b / (1.0 - s)).min(1.0),
        ColorBurn if b >= 1.0 => 1.0,
        ColorBurn if s <= 0.0 => 0.0,
        ColorBurn => 1.0 - ((1.0 - b) / s).min(1.0),
        SoftLight if s <= 0.5 => b - (1.0 - 2.0 * s) * b * (1.0 - b),
        SoftLight => {
            let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
            b + (2.0 * s - 1.0) * (d - b)
        }
        Difference => (s - b).abs(),
        Exclusion => s + b - 2.0 * s * b,
        _ => s,
    }
}

fn luminosity(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn saturation(c: [f32; 3]) -> f32 {
    let (low, high) = range(c);
    high - low
}

fn range(c: [f32; 3]) -> (f32, f32) {
    (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]))
}

fn with_saturation(c: [f32; 3], wanted: f32) -> [f32; 3] {
    let (low, high) = range(c);
    if high > low { c.map(|v| (v - low) * wanted / (high - low)) } else { [0.0; 3] }
}

/// Moves a colour to a luminosity, then towards grey until it is in range.
fn with_luminosity(c: [f32; 3], wanted: f32) -> [f32; 3] {
    let shift = wanted - luminosity(c);
    let c = c.map(|v| v + shift);
    let (low, high) = range(c);
    let mut pull = 1.0f32;
    if low < 0.0 {
        pull = pull.min(wanted / (wanted - low));
    }
    if high > 1.0 {
        pull = pull.min((1.0 - wanted) / (high - wanted));
    }
    c.map(|v| wanted + (v - wanted) * pull)
}

#[cfg(test)]
mod tests {
    use super::*;
    use CompositeMode::*;

    #[test]
    fn modes_give_the_values_of_the_specification() {
        // Half-covered orange over opaque blue-grey, worked out by hand.
        let (source, backdrop) = ([0.5, 0.25, 0.0, 0.5], [0.2, 0.4, 0.8, 1.0]);
        let cases = [
            (Clear, [0.0, 0.0, 0.0, 0.0]),
            (Src, [0.5, 0.25, 0.0, 0.5]),
            (Dest, [0.2, 0.4, 0.8, 1.0]),
            (SrcOver, [0.6, 0.45, 0.4, 1.0]),
            (DestOver, [0.2, 0.4, 0.8, 1.0]),
            (SrcIn, [0.5, 0.25, 0.0, 0.5]),
            (DestIn, [0.1, 0.2, 0.4, 0.5]),
            (SrcOut, [0.0, 0.0, 0.0, 0.0]),
            (DestOut, [0.1, 0.2, 0.4, 0.5]),
            (SrcAtop, [0.6, 0.45, 0.4, 1.0]),
            (DestAtop, [0.1, 0.2, 0.4, 0.5]),
            (Xor, [0.1, 0.2, 0.4, 0.5]),
            (Plus, [0.7, 0.65, 0.8, 1.0]),
            (Multiply, [0.2, 0.3, 0.4, 1.0]),
            (Screen, [0.6, 0.55, 0.8, 1.0]),
            (Overlay, [0.3, 0.4, 0.7, 1.0]),
            (HardLight, [0.6, 0.4, 0.4, 1.0]),
            (Darken, [0.2, 0.4, 0.4, 1.0]),
            (Lighten, [0.6, 0.45, 0.8, 1.0]),
            (ColorDodge, [0.6, 0.6, 0.8, 1.0]),
            (ColorBurn, [0.2, 0.2, 0.4, 1.0]),
            (Difference, [0.5, 0.25, 0.8, 1.0]),
            (Exclusion, [0.5, 0.45, 0.8, 1.0]),
        ];
        for (mode, expected) in cases {
            let got = blend(mode, source, backdrop);
            assert!(got.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-5), "{mode:?}: {got:?}, not {expected:?}");
        }
    }

    #[test]
    fn hue_modes_keep_what_they_promise() {
        let (source, backdrop) = ([0.9, 0.3, 0.1, 1.0], [0.2, 0.5, 0.4, 1.0]);
        let rgb = |c: Rgba| [c[0], c[1], c[2]];
        for mode in [HslHue, HslSaturation, HslColor] {
            assert!((luminosity(rgb(blend(mode, source, backdrop))) - luminosity(rgb(backdrop))).abs() < 1e-5, "{mode:?}");
        }
        assert!((luminosity(rgb(blend(HslLuminosity, source, backdrop))) - luminosity(rgb(source))).abs() < 1e-5);
    }
}
