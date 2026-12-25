//! Files with a picture in them, read into pixels. The size is looked at before any
//! room is made for it.

mod bmp;
mod gif;

use crate::graphics::{Fault, Film, MOST_HELD, MOST_SIDE, bytes};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

/// The most bytes of a file that are taken.
pub const MOST_FILE: usize = 64 << 20;

/// Red, green, blue and alpha of each pixel, row by row.
#[derive(Debug, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// The pixels to begin with, and what follows them if it moves.
pub(crate) type Opened = (Pixels, Option<Film>);

/// Reads a file of any kind that is known, by how it begins. Of a film it is the first frame.
pub fn read(file: &[u8]) -> Result<Pixels, Fault> {
    match file {
        [b'G', b'I', b'F', b'8', ..] => gif::read(file, MOST_HELD, true).map(|(first, _)| first),
        _ => still(file, MOST_HELD),
    }
}

/// The same, with the whole of a film. Nothing that takes more than `most` is read.
pub(crate) fn open(file: &[u8], most: usize) -> Result<Opened, Fault> {
    match file {
        [b'G', b'I', b'F', b'8', ..] => gif::read(file, most, false),
        _ => Ok((still(file, most)?, None)),
    }
}

fn still(file: &[u8], most: usize) -> Result<Pixels, Fault> {
    match file {
        [0x89, b'P', b'N', b'G', ..] => png(file, most),
        [0xff, 0xd8, ..] => jpeg(file, MOST_SIDE as usize, most),
        [b'B', b'M', ..] => bmp::read(file, most),
        [b'I', b'I', 42, 0, ..] => tiff(file, most, u16::from_le_bytes, u32::from_le_bytes),
        [b'M', b'M', 0, 42, ..] => tiff(file, most, u16::from_be_bytes, u32::from_be_bytes),
        _ => Err(Fault::Unsupported),
    }
}

/// Reads a PNG or JPEG file that is meant to be small, whatever its bytes would unpack to.
pub fn small(file: &[u8], side: u32) -> Result<Pixels, Fault> {
    match file {
        // Its size stands at the same place in every one.
        [0x89, b'P', b'N', b'G', _, _, _, _, _, _, _, _, _, _, _, _, w1, w2, w3, w4, h1, h2, h3, h4, ..] => {
            let (width, height) = (u32::from_be_bytes([*w1, *w2, *w3, *w4]), u32::from_be_bytes([*h1, *h2, *h3, *h4]));
            if width.max(height) > side { Err(Fault::TooLarge) } else { png(file, MOST_HELD) }
        }
        [0xff, 0xd8, ..] => jpeg(file, side as usize, MOST_HELD),
        _ => Err(Fault::Unsupported),
    }
}

/// Gives pixels of three bytes a fourth.
pub fn opaque(pixels: &[u8]) -> Vec<u8> {
    let pixels = pixels.as_chunks::<3>().0;
    let mut data = vec![255; pixels.len() * 4];
    // One that grows while it is filled takes twice the work.
    data.as_chunks_mut::<4>().0.iter_mut().zip(pixels).for_each(|(to, from)| to[..3].copy_from_slice(from));
    data
}

pub(crate) fn png(file: &[u8], most: usize) -> Result<Pixels, Fault> {
    let mut decoder = png::Decoder::new_with_limits(std::io::Cursor::new(file), png::Limits { bytes: most });
    // What gives each pixel its colour can give it an opacity at once.
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|_| Fault::Invalid)?;
    let (width, height) = reader.info().size();
    let whole = bytes(width, height, most)?;
    let mut data = vec![0; reader.output_buffer_size().ok_or(Fault::TooLarge)?];
    let shape = reader.next_frame(&mut data).map_err(|_| Fault::Invalid)?;
    data.truncate(shape.buffer_size());
    let data = match shape.color_type {
        png::ColorType::Rgba => data,
        png::ColorType::GrayscaleAlpha => data.as_chunks::<2>().0.iter().flat_map(|&[l, a]| [l, l, l, a]).collect(),
        _ => return Err(Fault::Invalid),
    };
    if data.len() == whole { Ok(Pixels { width, height, data }) } else { Err(Fault::Invalid) }
}

fn jpeg(file: &[u8], side: usize, most: usize) -> Result<Pixels, Fault> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA).set_max_width(side).set_max_height(side);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(file), options);
    decoder.decode_headers().map_err(|_| Fault::Invalid)?;
    let info = decoder.info().ok_or(Fault::Invalid)?;
    let (width, height) = (info.width as u32, info.height as u32);
    let whole = bytes(width, height, most)?;
    // One that comes in ever finer passes is held a second time, as two bytes for each
    // colour of a pixel.
    if info.sof.is_progressive() && whole + whole / 2 * info.components as usize > most {
        return Err(Fault::TooLarge);
    }
    let mut data = vec![0; whole];
    decoder.decode_into(&mut data).map_err(|_| Fault::Invalid)?;
    Ok(Pixels { width, height, data })
}

/// Reads the kind that is not compressed, which some programs send as they need no
/// library to write it.
fn tiff(file: &[u8], most: usize, short: fn([u8; 2]) -> u16, long: fn([u8; 4]) -> u32) -> Result<Pixels, Fault> {
    let short = |at: usize| Some(short(*file.get(at..)?.first_chunk()?) as u32);
    let long = |at: usize| Some(long(*file.get(at..)?.first_chunk()?));
    let directory = long(4).ok_or(Fault::Invalid)? as usize;
    let count = short(directory).ok_or(Fault::Invalid)? as usize;
    // One value of an entry, which holds them itself if they fit into four bytes.
    let value = |tag: u32, index: usize| {
        let entry = (0..count).map(|n| directory + 2 + n * 12).find(|&at| short(at) == Some(tag))?;
        let size = if short(entry + 2)? == 3 { 2 } else { 4 };
        let held = long(entry + 4)? as usize;
        let start = if held <= 4 / size { entry + 8 } else { long(entry + 8)? as usize };
        let at = start + index * size;
        (index < held).then(|| if size == 2 { short(at) } else { long(at) })?
    };
    let or = |tag, usual| value(tag, 0).unwrap_or(usual);
    let (width, height, samples) = (or(256, 0), or(257, 0), or(277, 1));
    let whole = bytes(width, height, most)?;
    let plain = or(259, 1) == 1 && or(262, 2) == 2 && or(274, 1) == 1 && or(284, 1) == 1;
    if !plain || !matches!(samples, 3 | 4) || (0..samples as usize).any(|n| value(258, n) != Some(8)) {
        return Err(Fault::Unsupported);
    }
    let line = width as usize * samples as usize;
    let rows = or(278, height).clamp(1, height) as usize;
    if file.len() < line * height as usize {
        return Err(Fault::TooLittle);
    }
    let mut data = Vec::with_capacity(whole);
    for strip in 0..(height as usize).div_ceil(rows) {
        let start = value(273, strip).ok_or(Fault::Invalid)? as usize;
        let length = rows.min(height as usize - strip * rows) * line;
        let part = file.get(start..start + length).ok_or(Fault::TooLittle)?;
        if samples == 4 { data.extend_from_slice(part) } else { data.extend(opaque(part)) }
    }
    Ok(Pixels { width, height, data })
}

#[cfg(test)]
mod tests {
    use super::*;
    use png::{BitDepth, ColorType};

    fn file(color: ColorType, depth: BitDepth, colors: Option<(&[u8], &[u8])>, data: &[u8]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, 2, 1);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if let Some((colors, clear)) = colors {
            encoder.set_palette(colors);
            if !clear.is_empty() {
                encoder.set_trns(clear);
            }
        }
        encoder.write_header().unwrap().write_image_data(data).unwrap();
        file
    }

    #[test]
    fn a_small_picture_is_no_larger_than_it_may_be() {
        let png = file(ColorType::Grayscale, BitDepth::Eight, None, &[1, 2]);
        let read = read(&png).unwrap();
        let side = read.width.max(read.height);
        assert_eq!(small(&png, side).unwrap(), read);
        assert_eq!((small(&png, side - 1), small(&png[..20], 9), small(b"GIF89a", 9)), (Err(Fault::TooLarge), Err(Fault::Unsupported), Err(Fault::Unsupported)));
    }

    #[test]
    fn every_kind_of_png_becomes_four_bytes_a_pixel() {
        let colors: &[u8] = &[1, 2, 3, 4, 5, 6];
        for (file, expected) in [
            (file(ColorType::Rgb, BitDepth::Eight, None, &[1, 2, 3, 4, 5, 6]), [1, 2, 3, 255, 4, 5, 6, 255]),
            (file(ColorType::Rgba, BitDepth::Eight, None, &[1, 2, 3, 9, 4, 5, 6, 0]), [1, 2, 3, 9, 4, 5, 6, 0]),
            (file(ColorType::Rgb, BitDepth::Sixteen, None, &[1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0]), [1, 2, 3, 255, 4, 5, 6, 255]),
            (file(ColorType::Rgba, BitDepth::Sixteen, None, &[1, 0, 2, 0, 3, 0, 9, 0, 4, 0, 5, 0, 6, 0, 8, 0]), [1, 2, 3, 9, 4, 5, 6, 8]),
            (file(ColorType::Grayscale, BitDepth::Eight, None, &[7, 8]), [7, 7, 7, 255, 8, 8, 8, 255]),
            (file(ColorType::Grayscale, BitDepth::One, None, &[0b0100_0000]), [0, 0, 0, 255, 255, 255, 255, 255]),
            (file(ColorType::GrayscaleAlpha, BitDepth::Eight, None, &[7, 1, 8, 2]), [7, 7, 7, 1, 8, 8, 8, 2]),
            (file(ColorType::Indexed, BitDepth::Eight, Some((colors, &[])), &[1, 0]), [4, 5, 6, 255, 1, 2, 3, 255]),
            (file(ColorType::Indexed, BitDepth::Two, Some((colors, &[9])), &[0b0100_0000]), [4, 5, 6, 255, 1, 2, 3, 9]),
        ] {
            assert_eq!(png(&file, MOST_HELD), Ok(Pixels { width: 2, height: 1, data: expected.to_vec() }));
        }
    }
}
