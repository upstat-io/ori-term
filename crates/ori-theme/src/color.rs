//! Colours: how the terminals write them, and the arithmetic on them.

pub use ori_vt::palette::{contrast, luminance};
use ori_vt::palette;
pub use ori_vt::palette::Rgb;

/// A colour as a file gives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub rgb: Rgb,
    /// 1 is opaque.
    pub alpha: f64,
}

impl From<Rgb> for Color {
    fn from(rgb: Rgb) -> Self {
        Self { rgb, alpha: 1.0 }
    }
}

/// What the three numbers of a colour mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    Srgb,
    DisplayP3,
    /// Apple's "Generic RGB", which its programs call calibrated: gamma 1.8 and
    /// primaries of its own.
    Generic,
}

/// Every way of writing a colour that a terminal's documentation names.
pub fn parse(text: &str) -> Option<Color> {
    let text = text.trim();
    if text.len() > 100 || !text.is_ascii() {
        return None;
    }
    let text = text.to_ascii_lowercase();
    if let Some(hex) = text.strip_prefix("0x").or(text.strip_prefix('#')) {
        return hexadecimal(hex);
    }
    // urxvt puts the opacity in front.
    if let Some((percent, rest)) = text.strip_prefix('[').and_then(|t| t.split_once(']')) {
        return Some(Color { alpha: percent.parse::<f64>().ok()?.clamp(0.0, 100.0) / 100.0, ..parse(rest)? });
    }
    if text.starts_with("rgb:") {
        return palette::parse(&text).map(Color::from);
    }
    if let Some((rgb, alpha)) = text.strip_prefix("rgba:").and_then(|t| t.rsplit_once('/')) {
        let whole = 16f64.powi(alpha.len() as i32) - 1.0;
        let alpha = u16::from_str_radix(alpha, 16).ok()? as f64 / whole;
        return Some(Color { alpha, ..palette::parse(&format!("rgb:{rgb}"))?.into() });
    }
    if let Some((function, arguments)) = text.strip_suffix(')').and_then(|t| t.split_once('(')) {
        return call(function.trim(), arguments);
    }
    if text.contains(',') {
        return call("rgb", &text);
    }
    // As base16's scripts for shells have it.
    if text.len() == 8 && text.matches('/').count() == 2 {
        return palette::parse(&format!("rgb:{text}")).map(Color::from);
    }
    if text.len() == 6 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return hexadecimal(&text);
    }
    palette::named(&text).map(Color::from)
}

/// Whether a text is meant as a colour whatever its name. Words and plain digits
/// are not: they may be anything.
pub fn is_plain(text: &str) -> bool {
    let start = text.trim_start();
    ["#", "0x", "0X", "rgb", "hsl"].iter().any(|s| start.starts_with(s)) && parse(text).is_some()
}

fn hexadecimal(hex: &str) -> Option<Color> {
    // Opacity comes last, in as many digits as the others have.
    let (hex, alpha) = match hex.len() {
        4 | 8 => hex.split_at(hex.len() / 4 * 3),
        _ => (hex, "f"),
    };
    let whole = 16f64.powi(alpha.len() as i32) - 1.0;
    let alpha = u8::from_str_radix(alpha, 16).ok()? as f64 / whole;
    Some(Color { rgb: palette::parse(&format!("#{hex}"))?, alpha })
}

/// The functions of CSS.
fn call(function: &str, arguments: &str) -> Option<Color> {
    let mut numbers = [0.0, 0.0, 0.0, 1.0];
    let mut percent = [false; 4];
    let mut count = 0;
    for word in arguments.split([',', ' ', '/', '\t']).filter(|w| !w.is_empty()) {
        let digits = word.trim_end_matches('%').trim_end_matches("deg");
        *numbers.get_mut(count)? = digits.parse::<f64>().ok().filter(|n| n.is_finite())?;
        percent[count] = word.ends_with('%');
        count += 1;
    }
    if count < 3 {
        return None;
    }
    let [a, b, c, alpha] = numbers;
    let alpha = if percent[3] { alpha / 100.0 } else { alpha }.clamp(0.0, 1.0);
    let part = |i: usize, whole: f64| if percent[i] { numbers[i] / 100.0 } else { numbers[i] / whole };
    let rgb = match function {
        "rgb" | "rgba" => {
            let parts = [part(0, 255.0), part(1, 255.0), part(2, 255.0)];
            if parts.iter().any(|p| !(0.0..=1.0).contains(p)) {
                return None;
            }
            bytes(parts)
        }
        "hsl" | "hsla" => {
            let (s, l) = ((b / 100.0).clamp(0.0, 1.0), (c / 100.0).clamp(0.0, 1.0));
            let channel = |n: f64| {
                let k = (n + a.rem_euclid(360.0) / 30.0) % 12.0;
                l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
            };
            bytes([channel(0.0), channel(8.0), channel(4.0)])
        }
        "oklch" => within(part(0, 1.0), b * c.to_radians().cos(), b * c.to_radians().sin(), from_oklab),
        "oklab" => within(part(0, 1.0), b, c, from_oklab),
        "lab" => within(a, b, c, from_lab),
        "lch" => within(a, b * c.to_radians().cos(), b * c.to_radians().sin(), from_lab),
        _ => return None,
    };
    Some(Color { rgb, alpha })
}

/// Takes saturation away until a screen can show the colour, as CSS and kitty do.
fn within(l: f64, a: f64, b: f64, linear: fn(f64, f64, f64) -> [f64; 3]) -> Rgb {
    let shown = |share: f64| linear(l, a * share, b * share);
    let fits = |share: f64| shown(share).iter().all(|c| (-0.0001..=1.0001).contains(c));
    if fits(1.0) {
        return bytes(shown(1.0).map(encode));
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..20 {
        let middle = (low + high) / 2.0;
        *if fits(middle) { &mut low } else { &mut high } = middle;
    }
    bytes(shown(low).map(encode))
}

fn from_oklab(l: f64, a: f64, b: f64) -> [f64; 3] {
    let lms = [l + 0.3963377774 * a + 0.2158037573 * b, l - 0.1055613458 * a - 0.0638541728 * b, l - 0.0894841775 * a - 1.2914855480 * b];
    let turn = [[4.0767416621, -3.3077115913, 0.2309699292], [-1.2684380046, 2.6097574011, -0.3413193965], [-0.0041960863, -0.7034186147, 1.7076147010]];
    times(turn, lms.map(|v| v * v * v))
}

/// The white of CSS's `lab()` is that of paper (D50).
fn from_lab(l: f64, a: f64, b: f64) -> [f64; 3] {
    let y = (l + 16.0) / 116.0;
    let inverse = |t: f64| if t > 6.0 / 29.0 { t * t * t } else { (t - 4.0 / 29.0) * 108.0 / 841.0 };
    let xyz = [0.9642956764 * inverse(y + a / 500.0), inverse(y), 0.8251046025 * inverse(y - b / 200.0)];
    times([[3.1341359, -1.6173863, -0.4906619], [-0.9787955, 1.9162544, 0.0334427], [0.0719554, -0.2289768, 1.4053860]], xyz)
}

/// Three numbers from 0 to 1, as Apple's formats store them.
pub fn from_components(components: [f64; 3], space: Space) -> Rgb {
    let components = components.map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 });
    let linear = match space {
        Space::Srgb => return bytes(components),
        Space::DisplayP3 => times([[1.2249402, -0.2249404, 0.0], [-0.0420569, 1.0420571, 0.0], [-0.0196376, -0.0786361, 1.0982735]], components.map(decode)),
        Space::Generic => times([[1.0240455, -0.0275384, 0.0036774], [0.0207841, 0.9494714, 0.0297395], [-0.0020519, -0.0019523, 1.0033852]], components.map(|c| c.powf(1.8))),
    };
    bytes(linear.map(encode))
}

fn times(matrix: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    matrix.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

fn bytes(parts: [f64; 3]) -> Rgb {
    parts.map(|p| (p.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn encode(linear: f64) -> f64 {
    if linear <= 0.0031308 { linear * 12.92 } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 }
}

fn decode(part: f64) -> f64 {
    if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
}

/// Hue from 0 to 360, and how strong and how bright from 0 to 1, as pickers lay them out.
/// A grey has no hue of its own and gives 0.
pub fn hsv(rgb: Rgb) -> [f64; 3] {
    let [r, g, b] = rgb.map(|c| c as f64 / 255.0);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let span = most - least;
    let hue = match () {
        _ if span == 0.0 => 0.0,
        _ if most == r => 60.0 * ((g - b) / span).rem_euclid(6.0),
        _ if most == g => 60.0 * ((b - r) / span + 2.0),
        _ => 60.0 * ((r - g) / span + 4.0),
    };
    [hue, if most == 0.0 { 0.0 } else { span / most }, most]
}

pub fn from_hsv([hue, strong, bright]: [f64; 3]) -> Rgb {
    bytes([5.0, 3.0, 1.0].map(|n| {
        let k = (n + hue / 60.0).rem_euclid(6.0);
        bright - bright * strong * k.min(4.0 - k).clamp(0.0, 1.0)
    }))
}

/// `share` of the second colour laid over the first.
pub fn mix(under: Rgb, over: Rgb, share: f64) -> Rgb {
    std::array::from_fn(|i| (under[i] as f64 + (over[i] as f64 - under[i] as f64) * share).round() as u8)
}

pub fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(text: &str) -> Option<Rgb> {
        parse(text).map(|c| c.rgb)
    }

    #[test]
    fn a_picker_finds_every_colour_again() {
        for r in (0..=255).step_by(15) {
            for g in (0..=255).step_by(15) {
                for b in (0..=255).step_by(15) {
                    let rgb = [r, g, b].map(|c| c as u8);
                    assert_eq!(from_hsv(hsv(rgb)), rgb);
                }
            }
        }
        assert_eq!([hsv([255, 0, 0]), hsv([0, 0, 255]), hsv([128; 3])].map(|c| c[0]), [0.0, 240.0, 0.0]);
        assert_eq!(from_hsv([360.0, 1.0, 1.0]), [255, 0, 0]);
    }

    #[test]
    fn every_way_of_writing_one_colour() {
        for text in [
            "#ff8000", "#FF8000", "0xff8000", "ff8000", "#ffff80000000", "rgb:ff/80/00", "rgb:ffff/8080/0000", "rgba:ff/80/00/ff",
            "rgb(255,128,0)", "rgb(255 128 0)", "rgba(255, 128, 0, 0.5)", "255,128,0", "255, 128, 0", "ff/80/00", "[50]#ff8000", "#ff800080",
            "hsl(30.1, 100%, 50%)", "rgba(100% 50.2% 0% 50%)",
        ] {
            assert_eq!(rgb(text), Some([255, 128, 0]), "{text}");
        }
        assert_eq!(parse("#0008").map(|c| (c.alpha * 15.0).round()), Some(8.0));
        assert_eq!(parse("rgba(0,0,0,.5)").map(|c| c.alpha), Some(0.5));
    }

    #[test]
    fn names_of_x11() {
        assert_eq!(rgb("Dark Slate Grey"), Some([0x2f, 0x4f, 0x4f]));
        assert_eq!(rgb("green"), Some([0, 255, 0]));
        assert_eq!(rgb("snow4"), Some([0x8b, 0x89, 0x89]));
        assert_eq!(rgb("gray50"), Some([127; 3]));
        for no in ["", "snow5", "snow44", "fffafa1", "gray101", "gray999", "nocolour", "fffaf"] {
            assert_eq!(rgb(no), None, "{no}");
        }
    }

    #[test]
    fn what_is_no_colour() {
        for no in ["#", "#12", "#12345", "0x", "rgb(1,2)", "rgb(1,2,3,4,5)", "rgb(256,0,0)", "1,2", "1,2,-3", "rgb(nan,0,0)", "\u{e9}", "[x]#000000", "()", "rgb("] {
            assert_eq!(parse(no), None, "{no}");
        }
    }

    #[test]
    fn colours_beyond_the_screen_lose_saturation_only() {
        assert_eq!(rgb("oklch(1 0 0)"), Some([255; 3]));
        assert_eq!(rgb("oklch(0.62796 0.25768 29.234)"), Some([255, 0, 0]));
        assert_eq!(rgb("lab(100 0 0)"), Some([255; 3]));
        let [r, g, b] = rgb("oklch(0.7 0.4 25)").unwrap();
        assert!(r > 240 && g < 130 && b < 130, "{r} {g} {b}");
    }

    #[test]
    fn apples_generic_colours() {
        // Checked against themes that publish both their exact colours and files that
        // a Mac wrote.
        assert_eq!(from_components([0.1373, 0.1529, 0.1922], Space::Generic), [0x2f, 0x34, 0x40]);
        assert_eq!(from_components([1.0; 3], Space::Generic), [255; 3]);
        assert_eq!(from_components([1.0; 3], Space::DisplayP3), [255; 3]);
        assert_eq!(from_components([f64::NAN, 2.0, -1.0], Space::Srgb), [0, 255, 0]);
    }

    #[test]
    fn contrast_as_defined() {
        assert_eq!(contrast([0; 3], [255; 3]).round(), 21.0);
        assert!((contrast([0x76; 3], [255; 3]) - 4.54).abs() < 0.01);
    }
}
