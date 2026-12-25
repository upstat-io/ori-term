//! Two pictures side by side.

use ori_render::capture::Shot;

/// By how much a channel differs at the most, of 255. Blenders round in their own ways, so
/// what the card draws may be apart from what the processor does by one step for each layer.
pub fn apart(a: &Shot, b: &Shot) -> u8 {
    assert_eq!((a.width, a.height, a.pixels.len()), (b.width, b.height, b.pixels.len()), "the pictures have other sizes");
    a.pixels.iter().zip(&b.pixels).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)
}
