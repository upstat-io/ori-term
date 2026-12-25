//! Pictures of what the app draws, taken from the GPU itself. They need no
//! window on show, no desktop and no permission, and hold exactly the pixels a
//! window would get, since the same quads go through the same pipeline.

use crate::effect::Through;
use crate::gpu::{Error, Gpu, Renderer, extent};
use crate::quad::{Quad, Rgba};
use crate::text::Text;
use std::borrow::Cow;

/// Four bytes for each pixel, red first, with colours multiplied by alpha.
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Shot {
    pub fn at(&self, x: u32, y: u32) -> Rgba {
        let i = (y * self.width + x) as usize * 4;
        std::array::from_fn(|c| self.pixels[i + c])
    }

    /// As a PNG file, whose alpha is straight.
    pub fn png(&self) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_compression(png::Compression::Fast);
        // A window that hides what is behind it has nothing to convert.
        let clear = self.pixels.chunks_exact(4).any(|p| p[3] != u8::MAX);
        let straight = if clear { Cow::Owned(self.straight()) } else { Cow::Borrowed(&self.pixels) };
        encoder.write_header()?.write_image_data(&straight)?;
        Ok(out)
    }

    fn straight(&self) -> Vec<u8> {
        let mut pixels = self.pixels.clone();
        for p in pixels.chunks_exact_mut(4).filter(|p| p[3] != u8::MAX) {
            let alpha = p[3] as u32;
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + alpha / 2).checked_div(alpha).unwrap_or(0)).min(255) as u8;
            }
        }
        pixels
    }
}

impl Renderer {
    /// Draws quads as for a window of this size, into a picture instead.
    pub fn capture(&mut self, gpu: &Gpu, size: (u32, u32), text: &mut Text, quads: &[Quad], clear: Rgba, linear: f32) -> Result<Shot, Error> {
        self.captured(gpu, size, |renderer, target| renderer.draw(gpu, target, text, quads, clear, linear))
    }

    /// The same with effects.
    pub fn capture_through(&mut self, gpu: &Gpu, size: (u32, u32), text: &mut Text, quads: &[Quad], through: Through) -> Result<Shot, Error> {
        self.captured(gpu, size, |renderer, target| renderer.draw_through(gpu, target, text, quads, [0; 4], through))
    }

    fn captured(&mut self, gpu: &Gpu, (width, height): (u32, u32), draw: impl FnOnce(&mut Self, &wgpu::Texture)) -> Result<Shot, Error> {
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("capture"),
            size: extent((width, height)),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        draw(self, &target);
        let mut pixels = read(gpu, &target)?;
        if matches!(self.format, wgpu::TextureFormat::Bgra8Unorm) {
            pixels.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        }
        Ok(Shot { width, height, pixels })
    }
}

/// The bytes of a texture, once the GPU is done with it.
fn read(gpu: &Gpu, texture: &wgpu::Texture) -> Result<Vec<u8>, Error> {
    let (row, height) = (texture.width() * 4, texture.height());
    let stride = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("capture"),
        size: stride as u64 * height as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None };
    encoder.copy_texture_to_buffer(texture.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buffer, layout }, texture.size());
    gpu.queue.submit([encoder.finish()]);
    let failed = |e: &dyn std::fmt::Display| Error::Read(e.to_string());
    let (send, receive) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        let _ = send.send(result);
    });
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| failed(&e))?;
    receive.recv().map_err(|e| failed(&e))?.map_err(|e| failed(&e))?;
    let mapped = buffer.get_mapped_range(..).map_err(|e| failed(&e))?;
    let mut pixels = Vec::with_capacity(row as usize * height as usize);
    mapped.chunks_exact(stride as usize).for_each(|line| pixels.extend_from_slice(&line[..row as usize]));
    Ok(pixels)
}
