//! The device, and the few pipelines that draw every quad.

use crate::atlas::Atlas;
use crate::image::Picture;
use crate::quad::{Fill, Quad, Rect, Rgba};
use crate::text::Text;
use std::collections::HashMap;
use std::mem::size_of;
use std::ops::Range;
use std::sync::{Arc, OnceLock};
use thiserror::Error;
use wgpu::util::DeviceExt;

#[derive(Debug, Error)]
pub enum Error {
    #[error("no compatible GPU found ({0})")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("the GPU refused to start ({0})")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("could not read the window image from the GPU: {0}")]
    Read(String),
    #[error("could not convert the window image to PNG: {0}")]
    Write(#[from] png::EncodingError),
}

/// Memory is taken from the driver in blocks of this size, and the last of each kind is
/// kept. All that a window needs at rest fits in one. What is larger, such as a picture or
/// a full atlas, gets a block of its own and gives it back; with blocks that grow, one
/// picture would leave a large one behind for good.
const BLOCK: u64 = 4 << 20;

/// Fills textures without the GPU's help, on systems where that is cheaper and the processor
/// gets at the same memory.
pub trait Direct: Send + Sync {
    /// A texture as described, of which all is written before it is used. `None` if this is not
    /// the way to have such a one.
    fn texture(&self, device: &wgpu::Device, about: &wgpu::TextureDescriptor) -> Option<wgpu::Texture>;
    /// Writes a part of one of those, whose rows begin `stride` bytes apart. What the GPU still
    /// reads of it must stay as it was.
    fn write(&self, texture: &wgpu::Texture, part: Rect, pixels: &[u8], stride: u32);
}

pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// Whether each colour channel can have a coverage of its own.
    pub subpixel: bool,
    /// Set before the first renderer is made, if at all.
    pub direct: Option<Box<dyn Direct>>,
    failure: Arc<OnceLock<String>>,
    fail: Arc<dyn Fn(String) + Send + Sync>,
}

impl Gpu {
    /// A device that can present to `surface`, if one is given. `failed` is told
    /// once, on any thread, when it can be used no longer.
    pub fn new(instance: &wgpu::Instance, surface: Option<&wgpu::Surface<'_>>, failed: impl Fn() + Send + Sync + 'static) -> Result<Self, Error> {
        Self::on(Self::adapter(instance, surface)?, failed)
    }

    /// The driver that [`Self::new`] takes, for one who looks at it first.
    pub fn adapter(instance: &wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Result<wgpu::Adapter, Error> {
        let options = wgpu::RequestAdapterOptions { compatible_surface: surface, ..Default::default() };
        Ok(pollster::block_on(instance.request_adapter(&options))?)
    }

    /// The same as [`Self::new`] with that driver.
    pub fn on(adapter: wgpu::Adapter, failed: impl Fn() + Send + Sync + 'static) -> Result<Self, Error> {
        let mut wanted = adapter.features() & wgpu::Features::DUAL_SOURCE_BLENDING;
        let subpixel = !wanted.is_empty();
        if cfg!(target_os = "macos") {
            wanted |= adapter.features() & wgpu::Features::MAPPABLE_PRIMARY_BUFFERS;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: wanted,
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::Manual { suballocated_device_memory_block_size: BLOCK..BLOCK },
            ..Default::default()
        }))?;
        let failure = Arc::new(OnceLock::new());
        let keep = failure.clone();
        let fail = Arc::new(move |why: String| {
            if keep.set(why).is_ok() {
                failed();
            }
        });
        // Left alone, wgpu ends the program at an error, and says nothing of a
        // device that is gone.
        let (lost, wrong) = (fail.clone(), fail.clone());
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| wrong(error.to_string())));
        device.set_device_lost_callback(move |_, why| lost(format!("the GPU stopped working ({why})")));
        Ok(Self { adapter, device, queue, subpixel, direct: None, failure, fail })
    }

    /// A buffer with this in it.
    fn filled(&self, label: &str, contents: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let own = if self.direct.is_some() { wgpu::BufferUsages::MAP_WRITE } else { wgpu::BufferUsages::COPY_DST };
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage: usage | own })
    }

    /// A texture whose content is given with [`Self::write`], all of it before it is used.
    fn texture(&self, about: &wgpu::TextureDescriptor) -> wgpu::Texture {
        self.direct.as_ref().and_then(|d| d.texture(&self.device, about)).unwrap_or_else(|| self.device.create_texture(about))
    }

    fn write(&self, texture: &wgpu::Texture, part: Rect, pixels: &[u8], stride: u32) {
        if let Some(direct) = &self.direct {
            return direct.write(texture, part, pixels, stride);
        }
        let target = wgpu::TexelCopyTextureInfo { origin: wgpu::Origin3d { x: part.x as u32, y: part.y as u32, z: 0 }, ..texture.as_image_copy() };
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None };
        self.queue.write_texture(target, pixels, layout, extent((part.width as u32, part.height as u32)));
    }

    /// Why the device can be used no longer, if so. What is drawn with it then
    /// goes nowhere, without harm.
    pub fn failure(&self) -> Option<&str> {
        self.failure.get().map(String::as_str)
    }

    /// For what the device itself does not call a failure.
    pub fn fail(&self, why: &str) {
        (self.fail)(why.into());
    }

    pub fn texture_limit(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }
}

/// An atlas's copy on the GPU.
struct Sheet {
    texture: wgpu::Texture,
    format: wgpu::TextureFormat,
}

impl Sheet {
    fn new(gpu: &Gpu, side: u32, format: wgpu::TextureFormat) -> Self {
        let texture = gpu.texture(&wgpu::TextureDescriptor {
            label: Some("atlas"),
            size: extent((side, side)),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Self { texture, format }
    }

    /// Brings the copy up to date. Says whether it is a new texture.
    fn follow(&mut self, gpu: &Gpu, atlas: &mut Atlas) -> bool {
        // What the GPU may still be reading is not written over with something else.
        let grown = self.texture.width() != atlas.side() || gpu.direct.is_some() && atlas.is_new();
        if grown {
            *self = Self::new(gpu, atlas.side(), self.format);
            // Another renderer may have had what is in it so far.
            atlas.resend();
        }
        if let Some((band, pixels)) = atlas.take_dirty() {
            gpu.write(&self.texture, band, pixels, pixels.len() as u32 / band.height as u32);
        }
        grown
    }
}

pub(crate) fn extent((width, height): (u32, u32)) -> wgpu::Extent3d {
    wgpu::Extent3d { width, height, depth_or_array_layers: 1 }
}

pub struct Renderer {
    pub(crate) format: wgpu::TextureFormat,
    flat: wgpu::RenderPipeline,
    mixed: wgpu::RenderPipeline,
    /// Made when it is first needed, as most people never have such text.
    apart: Option<wgpu::RenderPipeline>,
    layout: wgpu::BindGroupLayout,
    globals: wgpu::Buffer,
    /// What is in them.
    given: [f32; 4],
    masks: Sheet,
    colors: Sheet,
    bindings: wgpu::BindGroup,
    quads: wgpu::Buffer,
    /// Programs' pictures by number, each bound in place of the atlases.
    pictures: HashMap<u32, (wgpu::Texture, wgpu::BindGroup)>,
}

/// How a run of quads reaches the target. Most GPUs of laptops share their memory with the
/// processor, so what is read and written for nothing slows the programs down too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// Written over what is there, which is not read.
    Flat,
    /// Blended, with one coverage for all channels.
    Mixed,
    /// Blended channel by channel, for which each pixel sends the blender twice as much.
    Apart,
    /// A picture by its number, blended.
    Picture(u32),
}

/// Another pipeline for fewer pixels than this gains nothing.
const LARGE: u64 = 1 << 14;

/// The quads in runs that are drawn alike, those with letters as `letters` says.
fn runs(quads: &[Quad], known: impl Fn(u32) -> bool, letters: How) -> Vec<(Range<u32>, How)> {
    let picture = |q: &Quad| q.fill == Fill::Picture as u32;
    let mut runs: Vec<(Range<u32>, How)> = Vec::new();
    let mut at = 0;
    while let Some(first) = quads.get(at) {
        let rest = &quads[at..];
        let until = |ends: fn(&Quad) -> bool| rest.iter().position(ends).unwrap_or(rest.len());
        let id = u32::from_le_bytes(first.under);
        let (count, how) = if first.is_opaque() {
            let count = until(|q| !q.is_opaque());
            let area: u64 = rest[..count].iter().map(|q| q.width as u64 * q.height as u64).sum();
            (count, if area >= LARGE { How::Flat } else { letters })
        } else if picture(first) {
            (1, if known(id) { How::Picture(id) } else { letters })
        } else {
            (until(|q| q.fill == Fill::Picture as u32 || q.is_opaque()), letters)
        };
        let end = (at + count) as u32;
        match runs.last_mut() {
            Some((last, before)) if *before == how && !matches!(how, How::Picture(_)) => last.end = end,
            _ => runs.push((at as u32..end, how)),
        }
        at += count;
    }
    runs
}

const FLAT: &str = "
@fragment fn pixel(in: Corner) -> @location(0) vec4f { return in.color; }";

/// With a second output, coverage reaches the blender channel by channel.
const DUAL: &str = "
struct Out { @location(0) @blend_src(0) color: vec4f, @location(0) @blend_src(1) share: vec4f }
@fragment fn pixel(in: Corner) -> Out { let p = paint(in); return Out(p.color, p.share); }";

/// Without one, the channels share the mean of their coverage.
const SINGLE: &str = "
@fragment fn pixel(in: Corner) -> @location(0) vec4f {
    let p = paint(in);
    if in.fill >= 3u { return p.color; }
    let share = (p.share.r + p.share.g + p.share.b) / 3.0;
    return vec4f(in.color.rgb, 1.0) * share;
}";

impl Renderer {
    /// `format` must not be an sRGB one: colours are written as they are given.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let sheet = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let uniform = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[uniform, sheet(1), sheet(2)] });
        let [flat, mixed] = [How::Flat, How::Mixed].map(|how| pipeline(device, &layout, format, how));
        let globals = gpu.filled("globals", bytemuck::bytes_of(&[0f32; 4]), wgpu::BufferUsages::UNIFORM);
        let masks = Sheet::new(gpu, 1, wgpu::TextureFormat::R8Unorm);
        let colors = Sheet::new(gpu, 1, wgpu::TextureFormat::Rgba8Unorm);
        let bindings = bind(device, &layout, &globals, &masks.texture, &colors.texture);
        Self { format, flat, mixed, apart: None, layout, globals, given: [0.0; 4], masks, colors, bindings, quads: room(device, 1 << 16), pictures: HashMap::new() }
    }

    /// Draws quads in order over a cleared target. `linear` runs from blending
    /// as colours are stored (0) to blending as light adds up (1).
    pub fn draw(&mut self, gpu: &Gpu, target: &wgpu::Texture, text: &mut Text, quads: &[Quad], clear: Rgba, linear: f32) {
        self.lay(gpu, target, text, quads, Some(clear), linear);
    }

    /// Draws quads over what is there.
    pub(crate) fn draw_over(&mut self, gpu: &Gpu, target: &wgpu::Texture, text: &mut Text, quads: &[Quad]) {
        if !quads.is_empty() {
            self.lay(gpu, target, text, quads, None, 0.0);
        }
    }

    fn lay(&mut self, gpu: &Gpu, target: &wgpu::Texture, text: &mut Text, quads: &[Quad], clear: Option<Rgba>, linear: f32) {
        let (masks, colors) = text.atlases();
        let mut renewed = [self.masks.follow(gpu, masks), self.colors.follow(gpu, colors)].contains(&true);
        let globals = [target.width() as f32, target.height() as f32, linear, 0.0];
        if globals != self.given {
            if gpu.direct.is_some() {
                self.globals = gpu.filled("globals", bytemuck::bytes_of(&globals), wgpu::BufferUsages::UNIFORM);
                for (texture, bindings) in self.pictures.values_mut() {
                    *bindings = bind(&gpu.device, &self.layout, &self.globals, texture, texture);
                }
                renewed = true;
            } else {
                gpu.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
            }
            self.given = globals;
        }
        if renewed {
            self.bindings = bind(&gpu.device, &self.layout, &self.globals, &self.masks.texture, &self.colors.texture);
        }
        let bytes: &[u8] = bytemuck::cast_slice(quads);
        if gpu.direct.is_some() {
            // The GPU may still read the last ones.
            if !bytes.is_empty() {
                self.quads = gpu.filled("quads", bytes, wgpu::BufferUsages::VERTEX);
            }
        } else {
            if bytes.len() as u64 > self.quads.size() {
                self.quads = room(&gpu.device, (bytes.len() as u64).next_power_of_two());
            }
            gpu.queue.write_buffer(&self.quads, 0, bytes);
        }
        // Each picture has a texture of its own.
        let pictures = text.pictures();
        self.pictures.retain(|id, _| pictures.has(*id));
        // Grey letters have one coverage for all channels, unless each is corrected by itself.
        let letters = if gpu.subpixel && (linear > 0.0 || text.has_subpixels()) { How::Apart } else { How::Mixed };
        let runs = runs(quads, |id| pictures.get(id).is_some(), letters);
        for (_, how) in &runs {
            match how {
                How::Picture(id) => {
                    let Some(picture) = pictures.get(*id) else { continue };
                    self.pictures.entry(*id).or_insert_with(|| {
                        let texture = send(gpu, picture);
                        let bindings = bind(&gpu.device, &self.layout, &self.globals, &texture, &texture);
                        (texture, bindings)
                    });
                }
                How::Apart if self.apart.is_none() => self.apart = Some(pipeline(&gpu.device, &self.layout, self.format, How::Apart)),
                _ => {}
            }
        }

        let view = target.create_view(&Default::default());
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let load = clear.map_or(wgpu::LoadOp::Load, |[r, g, b, a]| {
            let a = a as f64 / 255.0;
            let [r, g, b] = [r, g, b].map(|c| c as f64 / 255.0 * a);
            wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a })
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("quads"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_vertex_buffer(0, self.quads.slice(..));
            for (run, how) in runs {
                let (pipeline, bindings) = match how {
                    How::Flat => (&self.flat, &self.bindings),
                    How::Mixed => (&self.mixed, &self.bindings),
                    How::Apart => (self.apart.as_ref().unwrap_or(&self.mixed), &self.bindings),
                    How::Picture(id) => (&self.mixed, &self.pictures[&id].1),
                };
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bindings, &[]);
                pass.draw(0..4, run);
            }
        }
        gpu.queue.submit([encoder.finish()]);
    }
}

fn pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, format: wgpu::TextureFormat, how: How) -> wgpu::RenderPipeline {
    let core = include_str!("shader.wgsl");
    let source = match how {
        How::Flat => format!("{core}{FLAT}"),
        How::Mixed | How::Picture(_) => format!("{core}{SINGLE}"),
        How::Apart => format!("enable dual_source_blending;\n{core}{DUAL}"),
    };
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("quads"), source: wgpu::ShaderSource::Wgsl(source.into()) });
    let over = |dst_factor| wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor, operation: wgpu::BlendOperation::Add };
    let blend = match how {
        How::Flat => None,
        How::Mixed | How::Picture(_) => Some(wgpu::BlendState { color: over(wgpu::BlendFactor::OneMinusSrcAlpha), alpha: over(wgpu::BlendFactor::OneMinusSrcAlpha) }),
        How::Apart => Some(wgpu::BlendState { color: over(wgpu::BlendFactor::OneMinusSrc1), alpha: over(wgpu::BlendFactor::OneMinusSrc1Alpha) }),
    };
    let attributes = wgpu::vertex_attr_array![0 => Sint16x2, 1 => Uint16x2, 2 => Uint16x2, 3 => Uint32, 4 => Unorm8x4, 5 => Unorm8x4];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("quads"),
        layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(layout)], immediate_size: 0 })),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("corner"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout { array_stride: size_of::<Quad>() as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &attributes })],
        },
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("pixel"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// A picture's pixels on the GPU.
fn send(gpu: &Gpu, picture: &Picture) -> wgpu::Texture {
    let size = extent((picture.part.width, picture.part.height));
    let texture = gpu.texture(&wgpu::TextureDescriptor {
        label: Some("picture"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let all = Rect { x: 0, y: 0, width: size.width as i32, height: size.height as i32 };
    gpu.write(&texture, all, &picture.pixels[picture.at(0, 0)..], picture.stride * 4);
    texture
}

fn room(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("quads"),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, globals: &wgpu::Buffer, masks: &wgpu::Texture, colors: &wgpu::Texture) -> wgpu::BindGroup {
    let [masks, colors] = [masks, colors].map(|t| t.create_view(&Default::default()));
    let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            entry(0, globals.as_entire_binding()),
            entry(1, wgpu::BindingResource::TextureView(&masks)),
            entry(2, wgpu::BindingResource::TextureView(&colors)),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quad::Rect;

    #[test]
    fn only_what_hides_much_is_drawn_without_a_look_at_what_is_there() {
        let quad = |side, fill, alpha, id: u32| Quad::textured(Rect { x: 0, y: 0, width: side, height: side }, (0, 0), fill, [1, 2, 3, alpha], id.to_le_bytes());
        let (ground, bar, letter) = (quad(200, Fill::Solid, 255, 0), quad(10, Fill::Solid, 255, 0), quad(10, Fill::Mask, 255, 0));
        let (veil, known, gone) = (quad(200, Fill::Solid, 128, 0), quad(200, Fill::Picture, 255, 7), quad(200, Fill::Picture, 255, 8));
        let quads = [ground, bar, letter, bar, letter, veil, known, known, gone, letter, ground, letter];
        let wanted = [(0..2, How::Flat), (2..6, How::Mixed), (6..7, How::Picture(7)), (7..8, How::Picture(7)), (8..10, How::Mixed), (10..11, How::Flat), (11..12, How::Mixed)];
        assert_eq!(runs(&quads, |id| id == 7, How::Mixed), wanted);
        assert!(runs(&[], |_| true, How::Mixed).is_empty());
    }
}
