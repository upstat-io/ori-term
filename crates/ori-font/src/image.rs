//! What drawing a glyph gives, whichever way it is drawn.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    /// One byte of coverage per pixel.
    Mask,
    /// Four bytes per pixel: coverage for red, green and blue.
    Subpixel,
    /// Four bytes per pixel: straight-alpha colour.
    Color,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Raster {
    pub content: Content,
    /// From the pen position to the image's left edge.
    pub left: i32,
    /// From the baseline up to the image's top edge.
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}
