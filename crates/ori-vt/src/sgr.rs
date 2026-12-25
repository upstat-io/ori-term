//! Select Graphic Rendition: parameters to pen, and back for DECRQSS.

use crate::cell::{Color, ColorKind, Flags, Pen, Underline};
use crate::parser::Params;
use std::fmt::Write;

/// On and off codes for plain attributes. Bold and faint share an off code.
pub(crate) const FLAGS: &[(u16, u16, Flags)] = &[
    (1, 22, Flags::BOLD),
    (2, 22, Flags::FAINT),
    (3, 23, Flags::ITALIC),
    (5, 25, Flags::BLINK),
    (6, 25, Flags::BLINK),
    (7, 27, Flags::REVERSE),
    (8, 28, Flags::HIDDEN),
    (9, 29, Flags::STRIKE),
    (53, 55, Flags::OVERLINE),
];

pub fn apply(pen: &mut Pen, params: &Params) {
    if params.is_empty() {
        return reset(pen);
    }
    let mut groups = params.groups();
    while let Some(group) = groups.next() {
        let code = group[0].unwrap_or(0);
        // Only these take sub-parameters; `1:2` is no form of bold.
        if group.len() > 1 && !matches!((code, group.len()), (4, 2) | (38 | 48 | 58, _)) {
            continue;
        }
        match code {
            0 => reset(pen),
            4 => pen.flags.set_underline(match group.get(1).copied().flatten() {
                None | Some(1) => Underline::Single,
                Some(0) => Underline::None,
                Some(2) => Underline::Double,
                Some(3) => Underline::Curly,
                Some(4) => Underline::Dotted,
                Some(5) => Underline::Dashed,
                Some(_) => continue,
            }),
            21 => pen.flags.set_underline(Underline::Double),
            24 => pen.flags.set_underline(Underline::None),
            // Kitty's, as 22 ends both.
            221 => pen.flags.set(Flags::BOLD, false),
            222 => pen.flags.set(Flags::FAINT, false),
            30..=37 => pen.fg = Color::indexed((code - 30) as u8),
            39 => pen.fg = Color::DEFAULT,
            40..=47 => pen.bg = Color::indexed((code - 40) as u8),
            49 => pen.bg = Color::DEFAULT,
            59 => pen.underline_color = Color::DEFAULT,
            90..=97 => pen.fg = Color::indexed((code - 90 + 8) as u8),
            100..=107 => pen.bg = Color::indexed((code - 100 + 8) as u8),
            38 | 48 | 58 => {
                let color = if group.len() > 1 {
                    colon_color(&group[1..], code)
                } else {
                    legacy_color(&mut groups)
                };
                if let Some(color) = color {
                    match code {
                        38 => pen.fg = color,
                        48 => pen.bg = color,
                        _ => pen.underline_color = color,
                    }
                }
            }
            _ => {
                // Below are only the usual ones, bold before all.
                if code >= 10 {
                    pen.rare.set(code);
                }
                for &(on, off, flag) in FLAGS {
                    if code == on || code == off {
                        pen.flags.set(flag, code == on);
                    }
                }
            }
        }
    }
}

/// SGR 0 leaves hyperlinks and character protection, which are not SGR state.
fn reset(pen: &mut Pen) {
    let protected = pen.flags.has(Flags::PROTECTED);
    *pen = Pen { link: pen.link.take(), ..Pen::default() };
    pen.flags.set(Flags::PROTECTED, protected);
}

fn byte(v: Option<u16>) -> Option<u8> {
    u8::try_from(v.unwrap_or(0)).ok()
}

/// The colours of T.416: `2:r:g:b`, `3:c:m:y`, `4:c:m:y:k`, `5:n`, and WezTerm's `6:r:g:b:a`. All
/// but `5` may name a space before the colour and tolerances after it, of which nothing comes
/// here. As iTerm2 has them for a light and a dark ground, `12:r:g:b:r:g:b` and `13:n:n`.
fn colon_color(v: &[Option<u16>], code: u16) -> Option<Color> {
    let kind = v[0]?;
    if matches!(kind, 3 | 4 | 6) {
        return mixed(kind, &v[1..]);
    }
    match (kind, v.len()) {
        // Each terminal's own colour for letters, and one that is seen through. For both that
        // is the usual one: it shows what is behind, and letters that do could not be read.
        (0, _) if code == 38 => Some(Color::DEFAULT),
        (1, _) => Some(Color::DEFAULT),
        (2, 4) => Some(Color::rgb(byte(v[1])?, byte(v[2])?, byte(v[3])?)),
        (2, 5..) => Some(Color::rgb(byte(v[2])?, byte(v[3])?, byte(v[4])?)),
        (5, 2..) => Some(Color::indexed(byte(v[1])?)),
        (12, 7) => Some(Color::either(Color::rgb(byte(v[1])?, byte(v[2])?, byte(v[3])?), Color::rgb(byte(v[4])?, byte(v[5])?, byte(v[6])?))),
        (13, 3) => Some(Color::either(Color::indexed(byte(v[1])?), Color::indexed(byte(v[2])?))),
        _ => None,
    }
}

/// Cyan, magenta and yellow, perhaps with black, or RGB with an opacity, which letters and
/// cells do not have here.
#[cold]
fn mixed(kind: u16, v: &[Option<u16>]) -> Option<Color> {
    let parts = if kind == 3 { 3 } else { 4 };
    let v = if v.len() > parts { &v[1..] } else { v };
    let [a, b, c] = [byte(*v.first()?)?, byte(*v.get(1)?)?, byte(*v.get(2)?)?];
    if kind == 6 {
        return byte(*v.get(3)?).map(|_| Color::rgb(a, b, c));
    }
    let light = if kind == 4 { 255 - byte(*v.get(3)?)? as u16 } else { 255 };
    let [r, g, b] = [a, b, c].map(|ink| (((255 - ink as u16) as u32 * light as u32 + 127) / 255) as u8);
    Some(Color::rgb(r, g, b))
}

/// `2;r;g;b` or `5;n`, taken from the groups that follow.
fn legacy_color<'a>(groups: &mut (impl Iterator<Item = &'a [Option<u16>]> + Clone)) -> Option<Color> {
    // An unknown colour space belongs to whatever comes next.
    let mut ahead = groups.clone();
    let space = ahead.next()?[0];
    let mut channel = || ahead.next().map(|g| byte(g[0]));
    let color = match space {
        Some(2) => {
            let (r, g, b) = (channel(), channel(), channel());
            r.flatten().zip(g.flatten()).zip(b.flatten()).map(|((r, g), b)| Color::rgb(r, g, b))
        }
        Some(5) => channel().flatten().map(Color::indexed),
        _ => return None,
    };
    *groups = ahead;
    color
}

/// The parameters that recreate a pen from a reset one.
pub fn describe(pen: &Pen) -> String {
    let mut out = String::from("0");
    for &(on, _, flag) in FLAGS {
        if on != 6 && pen.flags.has(flag) {
            let _ = write!(out, ";{on}");
        }
    }
    for on in pen.rare.numbers() {
        let _ = write!(out, ";{on}");
    }
    match pen.flags.underline() {
        Underline::None => {}
        u => {
            let _ = write!(out, ";4:{}", u as u16);
        }
    }
    for (code, color) in [(38, pen.fg), (48, pen.bg), (58, pen.underline_color)] {
        let _ = match color.kind() {
            ColorKind::Default => Ok(()),
            ColorKind::Indexed(n) => write!(out, ";{code}:5:{n}"),
            ColorKind::Rgb(r, g, b) => write!(out, ";{code}:2::{r}:{g}:{b}"),
            ColorKind::Either { light, dark } => match (light.kind(), dark.kind()) {
                (ColorKind::Rgb(r, g, b), ColorKind::Rgb(x, y, z)) => write!(out, ";{code}:12:{r}:{g}:{b}:{x}:{y}:{z}"),
                (ColorKind::Indexed(light), ColorKind::Indexed(dark)) => write!(out, ";{code}:13:{light}:{dark}"),
                _ => Ok(()),
            },
        };
    }
    out
}
