//! The same quads drawn on the processor: for the first frames, while the
//! graphics driver starts, and for machines without a usable GPU. The pixels are
//! those the GPU would make with colours blended as they are stored.

use crate::capture::Shot;
use crate::quad::{Fill, Quad, Rect};
use crate::text::Text;

/// `share` parts of 255 of one value over another.
fn mix(over: u8, under: u32, share: u32) -> u32 {
    (over as u32 * share + under * (255 - share) + 127) / 255
}

/// Draws over what `pixels` holds, row by row: `0x00RRGGBB` for each.
pub fn draw(pixels: &mut [u32], (width, height): (u32, u32), text: &Text, quads: &[Quad]) {
    let whole = Rect { x: 0, y: 0, width: width as i32, height: height as i32 };
    let (masks, colors) = text.sheets();
    let pictures = text.pictures();
    for quad in quads.iter().filter_map(|q| q.placed(0, 0, whole)) {
        let [r, g, b, alpha] = quad.color;
        let solid = u32::from_be_bytes([0, r, g, b]);
        let picture = if quad.fill == Fill::Picture as u32 { pictures.get(u32::from_le_bytes(quad.under)) } else { None };
        for y in 0..quad.height as usize {
            let start = (quad.y as usize + y) * width as usize + quad.x as usize;
            let row = &mut pixels[start..start + quad.width as usize];
            if quad.fill == Fill::Solid as u32 && alpha == 255 {
                row.fill(solid);
                continue;
            }
            let (from, line) = (quad.u as usize, quad.v as usize + y);
            for (x, pixel) in row.iter_mut().enumerate() {
                let texel = from + x;
                let ([r, g, b], shares) = if quad.fill == Fill::Mask as u32 {
                    ([r, g, b], [masks.at(texel, line)[0]; 3])
                } else if quad.fill == Fill::Subpixel as u32 {
                    let [r2, g2, b2] = *colors.at(texel, line).first_chunk().expect("a pixel has four bytes");
                    ([r, g, b], [r2, g2, b2])
                } else if quad.fill == Fill::Image as u32 {
                    let [r, g, b, a] = *colors.at(texel, line).first_chunk().expect("a pixel has four bytes");
                    ([r, g, b], [a; 3])
                } else if quad.fill == Fill::Picture as u32 {
                    let Some(picture) = picture else { break };
                    let start = picture.at(texel as u32, line as u32);
                    let [r, g, b, a] = *picture.pixels[start..].first_chunk().expect("a pixel has four bytes");
                    ([r, g, b], [a; 3])
                } else {
                    ([r, g, b], [255; 3])
                };
                if shares == [0; 3] {
                    continue;
                }
                let [_, r0, g0, b0] = pixel.to_be_bytes().map(u32::from);
                let share = |s: u8| (s as u32 * alpha as u32 + 127) / 255;
                *pixel = mix(r, r0, share(shares[0])) << 16 | mix(g, g0, share(shares[1])) << 8 | mix(b, b0, share(shares[2]));
            }
        }
    }
}

/// A picture of quads that cover all of it.
pub fn capture((width, height): (u32, u32), text: &Text, quads: &[Quad]) -> Shot {
    let mut pixels = vec![0; (width * height) as usize];
    draw(&mut pixels, (width, height), text, quads);
    let pixels = pixels.into_iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]).collect();
    Shot { width, height, pixels }
}
