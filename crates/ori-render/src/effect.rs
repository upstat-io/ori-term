//! Effects that people write: small programs for the GPU which are given the picture of the
//! panes and say what colour each pixel has instead. They are those that Ghostty and
//! Shadertoy take, a function `mainImage` in GLSL.
//!
//! What is drawn over the panes, such as a menu, is drawn after them and stays as it is.

use crate::gpu::{Gpu, Renderer, extent};
use crate::quad::{Quad, Rect, Rgba};
use crate::text::Text;
use bytemuck::{Pod, Zeroable};
use std::mem::size_of;
use wgpu::util::DeviceExt;

const NAMES: &str = include_str!("effect.glsl");
const END: &str = "
void main() {
    mainImage(ori_color, gl_FragCoord.xy);
    if (ori_solid > 0.5) { ori_color.a = 1.0; }
}
";
/// One triangle that is larger than the picture.
const CORNERS: &str = "
@vertex fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}";
/// Brings the finished picture where it is shown, pixel by pixel.
const COPY: &str = "
@group(0) @binding(1) var picture: texture_2d<f32>;
@fragment fn copy(@builtin(position) at: vec4f) -> @location(0) vec4f { return textureLoad(picture, vec2i(at.xy), 0); }";

/// What an effect is told, laid out as it reads it.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Given {
    /// The third is always 1.
    pub size: [f32; 3],
    /// All times are in seconds since the start.
    pub time: f32,
    pub since_last: f32,
    pub rate: f32,
    pub frame: i32,
    pub focused: i32,
    pub mouse: [f32; 4],
    /// Year, month from 0, day, and seconds of the day.
    pub date: [f32; 4],
    /// Left and lower edge, width and height.
    pub cursor: [f32; 4],
    pub cursor_before: [f32; 4],
    pub cursor_color: [f32; 4],
    pub cursor_color_before: [f32; 4],
    pub cursor_style: i32,
    pub cursor_style_before: i32,
    pub cursor_shows: i32,
    pub cursor_changed: f32,
    pub focus_came: f32,
    /// Whether nothing behind the window shows. Many effects say nothing sensible of that.
    pub solid: f32,
    pub unused: [f32; 2],
    pub background: [f32; 4],
    pub foreground: [f32; 4],
    pub cursor_ground: [f32; 4],
    pub cursor_text: [f32; 4],
    pub selection_text: [f32; 4],
    pub selection: [f32; 4],
    pub channels: [[f32; 4]; 4],
    pub palette: [[f32; 4]; 256],
}

impl Default for Given {
    fn default() -> Self {
        Self::zeroed()
    }
}

/// When there is something new to draw although nothing else changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Moves {
    Never,
    /// After the cursor or the focus did.
    After,
    Always,
}

impl Moves {
    fn of(source: &str) -> Self {
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let has = |names: &[&str]| source.split(|c| !word(c)).any(|w| names.contains(&w));
        if !has(&["iTime", "iTimeDelta", "iFrame", "iDate"]) {
            Self::Never
        } else if has(&["iTimeCursorChange", "iTimeFocus"]) {
            Self::After
        } else {
            Self::Always
        }
    }
}

pub struct Effect {
    pipeline: wgpu::RenderPipeline,
    pub moves: Moves,
}

/// All effects in the order in which each gets what the one before made.
pub struct Effects {
    list: Vec<Effect>,
    copy: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    smooth: wgpu::Sampler,
    given: wgpu::Buffer,
}

/// Makes effects on any thread, which can take the driver a while.
pub struct Maker {
    device: wgpu::Device,
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    corners: wgpu::ShaderModule,
}

impl Maker {
    pub fn new(gpu: &Gpu, renderer: &Renderer) -> Self {
        let device = gpu.device.clone();
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("effect"),
            entries: &[
                entry(0, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }),
                entry(1, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }),
                entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            ],
        });
        let corners = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("effect"), source: wgpu::ShaderSource::Wgsl(format!("{CORNERS}{COPY}").into()) });
        Self { device, format: renderer.format, layout, corners }
    }

    /// Compiles one, or says what is wrong with it, with the lines counted as in the file.
    pub fn effect(&self, source: &str) -> Result<Effect, String> {
        // Of no use here, and it may only stand first.
        let source: String = source.split_inclusive('\n').map(|line| if line.trim_start().starts_with("#version") { "\n" } else { line }).collect();
        if !source.contains("mainImage") {
            return Err("missing `mainImage`".into());
        }
        let whole = format!("{NAMES}{source}{END}");
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("effect"),
            source: wgpu::ShaderSource::Glsl { shader: whole.as_str().into(), stage: wgpu::naga::ShaderStage::Fragment, defines: &[] },
        });
        let info = pollster::block_on(module.get_compilation_info());
        let wrong = info.messages.iter().find(|m| m.message_type == wgpu::CompilationMessageType::Error);
        let wrong = wrong.map(|m| {
            let line = m.location.map(|l| (l.line_number as usize).saturating_sub(NAMES.lines().count()));
            line.map_or(m.message.clone(), |line| format!("shader error on line {line}: {}", m.message))
        });
        let pipeline = wrong.is_none().then(|| self.pipeline(&module, "main"));
        let refused = pollster::block_on(scope.pop());
        match (wrong, pipeline, refused) {
            (Some(wrong), ..) => Err(wrong),
            (_, _, Some(error)) => Err(error.to_string()),
            (_, Some(pipeline), None) => Ok(Effect { pipeline, moves: Moves::of(&source) }),
            (None, None, None) => Err("shader was rejected without a reason".into()),
        }
    }

    fn pipeline(&self, module: &wgpu::ShaderModule, entry: &str) -> wgpu::RenderPipeline {
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("effect"),
            layout: Some(&self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&self.layout)], immediate_size: 0 })),
            vertex: wgpu::VertexState { module: &self.corners, entry_point: Some("corner"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: self.format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    pub fn finish(self, list: Vec<Effect>) -> Effects {
        let copy = self.pipeline(&self.corners, "copy");
        let smooth = self.device.create_sampler(&wgpu::SamplerDescriptor { label: Some("effect"), mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let given = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("effect"),
            contents: &[0; size_of::<Given>()],
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        Effects { list, copy, layout: self.layout, smooth, given }
    }
}

/// What a window needs for its size: the picture of all of it, and two of the panes, of which
/// one is read while the other is drawn on.
pub struct Stage {
    whole: wgpu::Texture,
    turns: [wgpu::Texture; 2],
}

impl Stage {
    fn new(gpu: &Gpu, format: wgpu::TextureFormat, whole: (u32, u32), area: (u32, u32)) -> Self {
        let texture = |size| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("effect"),
                size: extent(size),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        Self { whole: texture(whole), turns: [texture(area), texture(area)] }
    }
}

/// How a window is drawn with effects.
pub struct Through<'a> {
    pub effects: &'a Effects,
    pub stage: &'a mut Option<Stage>,
    /// The place of the panes.
    pub area: Rect,
    /// How many of the quads are under the effects.
    pub under: usize,
    pub given: &'a Given,
}

impl Effects {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn moves(&self) -> Moves {
        self.list.iter().map(|e| e.moves).max().unwrap_or(Moves::Never)
    }

    fn bind(&self, gpu: &Gpu, texture: &wgpu::Texture) -> wgpu::BindGroup {
        let view = texture.create_view(&Default::default());
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[entry(0, self.given.as_entire_binding()), entry(1, wgpu::BindingResource::TextureView(&view)), entry(2, wgpu::BindingResource::Sampler(&self.smooth))],
        })
    }
}

fn pass(encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::RenderPipeline, from: &wgpu::BindGroup, onto: &wgpu::Texture) {
    let view = onto.create_view(&Default::default());
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("effect"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, from, &[]);
    pass.draw(0..3, 0..1);
}

impl Renderer {
    /// Draws quads as [`Self::draw`] does, with effects on what is in the panes.
    pub fn draw_through(&mut self, gpu: &Gpu, target: &wgpu::Texture, text: &mut Text, quads: &[Quad], clear: Rgba, through: Through) {
        let Through { effects, stage, area, under, given } = through;
        let (width, height) = (target.width(), target.height());
        let (left, top) = (area.x.clamp(0, width as i32) as u32, area.y.clamp(0, height as i32) as u32);
        let place = (area.width.clamp(0, (width - left) as i32) as u32, area.height.clamp(0, (height - top) as i32) as u32);
        if effects.list.is_empty() || place.0 == 0 || place.1 == 0 {
            return self.draw(gpu, target, text, quads, clear, 0.0);
        }
        let fits = |s: &&mut Stage| s.whole.size() == extent((width, height)) && s.turns[0].size() == extent(place);
        if stage.as_mut().filter(fits).is_none() {
            *stage = Some(Stage::new(gpu, self.format, (width, height), place));
        }
        let Some(Stage { whole, turns }) = stage else { return };
        let (below, over) = quads.split_at(under.min(quads.len()));
        self.draw(gpu, whole, text, below, clear, 0.0);
        gpu.queue.write_buffer(&effects.given, 0, bytemuck::bytes_of(given));
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let there = wgpu::TexelCopyTextureInfo { origin: wgpu::Origin3d { x: left, y: top, z: 0 }, ..whole.as_image_copy() };
        encoder.copy_texture_to_texture(there, turns[0].as_image_copy(), extent(place));
        let bound = [effects.bind(gpu, &turns[0]), effects.bind(gpu, &turns[1])];
        for (turn, effect) in effects.list.iter().enumerate() {
            pass(&mut encoder, &effect.pipeline, &bound[turn % 2], &turns[(turn + 1) % 2]);
        }
        encoder.copy_texture_to_texture(turns[effects.list.len() % 2].as_image_copy(), there, extent(place));
        pass(&mut encoder, &effects.copy, &effects.bind(gpu, whole), target);
        gpu.queue.submit([encoder.finish()]);
        self.draw_over(gpu, target, text, over);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_effect_reads_says_when_it_moves() {
        assert_eq!(Moves::of("vec4 a = texture(iChannel0, uv); // myiTime"), Moves::Never);
        assert_eq!(Moves::of("float t = iTime-iTimeCursorChange;"), Moves::After);
        assert_eq!(Moves::of("float t = sin(iTime);"), Moves::Always);
        assert_eq!(Moves::of("int f = iFrame;"), Moves::Always);
    }

    #[test]
    fn what_is_given_is_laid_out_as_it_is_read() {
        use std::mem::offset_of;
        let places = [
            (offset_of!(Given, since_last), 16),
            (offset_of!(Given, mouse), 32),
            (offset_of!(Given, cursor), 64),
            (offset_of!(Given, cursor_style), 128),
            (offset_of!(Given, focus_came), 144),
            (offset_of!(Given, background), 160),
            (offset_of!(Given, channels), 256),
            (offset_of!(Given, palette), 320),
        ];
        assert!(places.iter().all(|(is, wanted)| is == wanted), "{places:?}");
    }
}
