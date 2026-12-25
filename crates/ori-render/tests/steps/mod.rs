//! What a card draws, held against what the processor does.

use ori_render::capture::Shot;
use ori_render::quad::{Quad, Rect};
use ori_render::software;
use ori_render::text::Text;

/// For each channel, how many layers let through what lies under them, counted from the last
/// that hides it.
fn layers((width, height): (u32, u32), text: &Text, quads: &[Quad]) -> Vec<u8> {
    let whole = Rect { x: 0, y: 0, width: width as i32, height: height as i32 };
    let mut layers = vec![0; (width * height * 4) as usize];
    for quad in quads.iter().filter_map(|q| q.placed(0, 0, whole)) {
        // Alone over black and over white: what differs is what it lets through.
        let alone = [quad.moved(-(quad.x as i32), -(quad.y as i32))];
        let size = (quad.width as u32, quad.height as u32);
        let [black, white] = [0, 0xff_ffff].map(|ground| {
            let mut pixels = vec![ground; (size.0 * size.1) as usize];
            software::draw(&mut pixels, size, text, &alone);
            pixels
        });
        for (at, (black, white)) in black.iter().zip(&white).enumerate() {
            let (x, y) = (quad.x as usize + at % size.0 as usize, quad.y as usize + at / size.0 as usize);
            let start = (y * width as usize + x) * 4;
            for (channel, shift) in [16, 8, 0].into_iter().enumerate() {
                let layers = &mut layers[start + channel];
                match (white >> shift & 255) - (black >> shift & 255) {
                    0 => *layers = 0,
                    255 => {}
                    _ => *layers += 1,
                }
            }
        }
    }
    layers
}

/// A card may round down after each layer where the processor rounds to the nearest, so they
/// may be one step apart for each half-clear layer over a pixel (two where a circle lies over
/// the edge of its letter), and not at all where there is none.
pub fn assert_same(card: &Shot, text: &Text, quads: &[Quad]) {
    let size = (card.width, card.height);
    let processor = software::capture(size, text, quads);
    assert_eq!(card.pixels.len(), processor.pixels.len(), "the pictures have other sizes");
    let layers = layers(size, text, quads);
    for (at, ((a, b), layers)) in card.pixels.iter().zip(&processor.pixels).zip(layers).enumerate() {
        let (x, y) = (at / 4 % size.0 as usize, at / 4 / size.0 as usize);
        assert!(a.abs_diff(*b) <= layers, "{a} on the card and {b} on the processor, under {layers} half-clear layers, in channel {} at {x}, {y}", at % 4);
    }
}
