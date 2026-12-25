//! Lines from edge to edge and what they join to.

use super::canvas::{Canvas, band, digit, share};

/// Weights of the strokes leaving the centre: up, right, down, left. 1 is
/// light, 2 heavy, 3 double. U+2500 to U+257F; zeros are drawn another way.
pub const LINES: &[u8; 128 * 5] = b"\
0101 0202 1010 2020 0000 0000 0000 0000 0000 0000 0000 0000 0110 0210 0120 0220 \
0011 0012 0021 0022 1100 1200 2100 2200 1001 1002 2001 2002 1110 1210 2110 1120 \
2120 2210 1220 2220 1011 1012 2011 1021 2021 2012 1022 2022 0111 0112 0211 0212 \
0121 0122 0221 0222 1101 1102 1201 1202 2101 2102 2201 2202 1111 1112 1211 1212 \
2111 1121 2121 2112 2211 1122 1221 2212 1222 2122 2221 2222 0000 0000 0000 0000 \
0303 3030 0310 0130 0330 0013 0031 0033 1300 3100 3300 1003 3001 3003 1310 3130 \
3330 1013 3031 3033 0313 0131 0333 1303 3101 3303 1313 3131 3333 0000 0000 0000 \
0000 0000 0000 0000 0001 1000 0100 0010 0002 2000 0200 0020 0201 1020 0102 2010 ";

pub fn line(canvas: &mut Canvas, index: usize, light: i32) {
    let (w, h) = (canvas.width, canvas.height);
    match index {
        0x04..=0x0b | 0x4c..=0x4f => {
            let count = if index >= 0x4c { 2 } else { 3 + (index as i32 >> 2) - 1 };
            let (vertical, heavy) = (index >> 1 & 1 == 1, index as i32 & 1);
            let (along, across) = if vertical { (h, w) } else { (w, h) };
            let gap = (along / (count * 3)).max(1);
            let side = band(across, light << heavy);
            for i in 0..count {
                let dash = [share(along, i, count) + gap / 2, share(along, i + 1, count) - (gap - gap / 2)];
                if vertical { canvas.rect(side, dash, 255) } else { canvas.rect(dash, side, 255) }
            }
        }
        0x6d..=0x70 => arc(canvas, [(1, 1), (-1, 1), (-1, -1), (1, -1)][index - 0x6d], light),
        0x71..=0x73 => {
            let (w, h) = (w as f32, h as f32);
            if index != 0x72 {
                canvas.stroke((w, 0.0), (0.0, h), light as f32);
            }
            if index != 0x71 {
                canvas.stroke((0.0, 0.0), (w, h), light as f32);
            }
        }
        _ => {
            let weights: [i32; 4] = std::array::from_fn(|i| digit(LINES[index * 5 + i]));
            for direction in (0..4).filter(|d| weights[*d] > 0) {
                arm(canvas, direction, weights, light);
            }
        }
    }
}

/// One stroke from the edge to the centre, ending where the strokes across it
/// need it to: past them, against them, or between the two of a double line.
fn arm(canvas: &mut Canvas, direction: usize, weights: [i32; 4], light: i32) {
    let vertical = direction.is_multiple_of(2);
    let outward = direction == 1 || direction == 2;
    let (along, across) = if vertical { (canvas.height, canvas.width) } else { (canvas.width, canvas.height) };
    let (low, high) = if vertical { (weights[3], weights[1]) } else { (weights[0], weights[2]) };
    let (me, opposite) = (weights[direction], weights[(direction + 2) % 4]);
    let centre = band(along, light);
    let (near, far) = if outward { (centre[0], centre[1]) } else { (centre[1], centre[0]) };
    let step = if outward { -light } else { light };
    let end = if low == 2 || high == 2 {
        band(along, light * 2)[!outward as usize]
    } else if low != high || me == opposite {
        if low == 3 || high == 3 { near + step } else { near }
    } else if low == 0 {
        near
    } else {
        far
    };
    let mut strand = |side: [i32; 2], end: i32| {
        let length = if outward { [end, along] } else { [0, end] };
        if vertical { canvas.rect(side, length, 255) } else { canvas.rect(length, side, 255) }
    };
    let middle = band(across, light);
    match me {
        1 => strand(middle, end),
        2 => strand(band(across, light * 2), end),
        _ => {
            strand([middle[0] - light, middle[0]], if low == 3 { far } else { end });
            strand([middle[1], middle[1] + light], if high == 3 { far } else { end });
        }
    }
}

pub fn arc(canvas: &mut Canvas, (right, down): (i32, i32), light: i32) {
    let (x, y) = (band(canvas.width, light), band(canvas.height, light));
    let (cx, cy) = (x[0] as f32 + light as f32 / 2.0, y[0] as f32 + light as f32 / 2.0);
    let room_x = if right > 0 { canvas.width - x[1] } else { x[0] };
    let room_y = if down > 0 { canvas.height - y[1] } else { y[0] };
    // One pixel stays straight, so the edge matches a plain line exactly.
    let radius = (room_x.min(room_y) - 1).max(0) as f32 + light as f32 / 2.0;
    let (ox, oy) = (cx + right as f32 * radius, cy + down as f32 * radius);
    canvas.area(255, |px, py| (ox - px) * right as f32 > 0.0 && (oy - py) * down as f32 > 0.0 && ((px - ox).hypot(py - oy) - radius).abs() <= light as f32 / 2.0);
    let (ox, oy) = (ox.round() as i32, oy.round() as i32);
    canvas.rect(if right > 0 { [ox, canvas.width] } else { [0, ox] }, y, 255);
    canvas.rect(x, if down > 0 { [oy, canvas.height] } else { [0, oy] }, 255);
}

/// Lines that join away from the centre, or carry ticks and dashes. Each part is a box from
/// one point to another: a place across and one down, as `s` start, `c` centre, `e` end, or
/// in twelfths of the cell.
const JOINED: [(u32, &str); 19] = [
    (0x1cc1b, "sc-ec es-ec"),
    (0x1cc1c, "sc-ec ec-ee"),
    (0x1cc1d, "ss-es ss-sc"),
    (0x1cc1e, "se-ee sc-se"),
    (0x1ce0d, "0c-4c 8c-ec"),
    (0x1ce0e, "4c-8c"),
    (0x1ce0f, "sc-ec ec-e9"),
    (0x1ce10, "sc-ec 8c-89"),
    (0x1ce11, "sc-ec 4c-49 ec-e9"),
    (0x1ce12, "sc-ec 4c-49 8c-89 ec-e9"),
    (0x1ce13, "cs-ce s4-c4"),
    (0x1ce14, "cs-ce ss-cs s8-c8"),
    (0x1ce15, "cs-ce ss-cs s4-c4 s8-c8"),
    (0x1ce16, "cs-ce cs-es"),
    (0x1ce17, "cs-ce ce-ee"),
    (0x1ce18, "cs-ce ss-cs"),
    (0x1ce19, "cs-ce se-ce"),
    (0x1fbaf, "sc-ec c5-c7"),
    (0xf5d0, "sc-ec"),
];

pub fn joins(code: u32) -> bool {
    JOINED.iter().any(|(c, _)| *c == code)
}

pub fn joined(canvas: &mut Canvas, code: u32, light: i32) {
    let Some((_, parts)) = JOINED.iter().find(|(c, _)| *c == code) else { return };
    let place = |at: u8, size: i32| match at {
        b's' => [0, light],
        b'c' => band(size, light),
        b'e' => [size - light, size],
        _ => [share(size, digit(at), 12); 2],
    };
    // Between two places in twelfths there is no line's width to take in.
    let between = |from: [i32; 2], to: [i32; 2]| {
        let (low, high) = (from[0].min(to[0]), from[1].max(to[1]));
        [low, high.max(low + light)]
    };
    for part in parts.split(' ').map(str::as_bytes) {
        let (w, h) = (canvas.width, canvas.height);
        canvas.rect(between(place(part[0], w), place(part[3], w)), between(place(part[1], h), place(part[4], h)), 255);
    }
}
