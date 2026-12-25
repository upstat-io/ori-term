//! What windows are drawn on. The GPU, whose driver takes longer to start than
//! all else together, does so on a thread of its own, and until it is ready the
//! processor draws. Where there is no usable GPU it goes on doing so.

use crate::system;
use crate::drivers;
use anyhow::{Context, Result, anyhow, bail};
use ori_render::capture::Shot;
use ori_render::effect::{Effects, Given, Stage, Through};
use ori_render::gpu::{Gpu, Renderer};
use ori_render::quad::{Quad, Rect};
use ori_render::text::Text;
use ori_render::{software, wgpu};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event_loop::OwnedDisplayHandle;
use winit::raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};
use winit::window::Window;

pub struct Graphics {
    instance: wgpu::Instance,
    pub gpu: Gpu,
    pub renderer: Renderer,
    format: wgpu::TextureFormat,
    since: Instant,
    /// Those that the person has on, once they are made.
    pub effects: Option<Effects>,
    /// The files that they were asked to be made of.
    pub asked: Vec<PathBuf>,
}

/// What of a window is drawn through effects.
pub struct Layer<'a> {
    pub stage: &'a mut Option<Stage>,
    pub area: Rect,
    /// How many of the quads are under them.
    pub under: usize,
    pub given: &'a Given,
}

/// A driver that fails again sooner than this is left alone.
const PROVEN: Duration = Duration::from_secs(60);

/// What came of starting the driver, with the surface of the window it was
/// started for. That is not set up yet: from then on the driver tells the desktop
/// when each picture is ready, and one drawn by the processor, which does not, would
/// be an error that ends the app. So it is done where the processor draws, between
/// two pictures.
pub struct Started(pub Result<(Graphics, wgpu::Surface<'static>)>);

impl std::fmt::Debug for Started {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_ok() { "Started(Ok)" } else { "Started(Err)" })
    }
}

pub enum Canvas {
    Gpu(Surface),
    Cpu(softbuffer::Surface<OwnedDisplayHandle, Arc<Window>>),
}

impl Canvas {
    pub fn on_cpu(display: OwnedDisplayHandle, window: &Arc<Window>) -> Result<Self> {
        let failed = |e: softbuffer::SoftBufferError| anyhow!("drawing without the GPU: {e}");
        let context = softbuffer::Context::new(display).map_err(failed)?;
        Ok(Self::Cpu(softbuffer::Surface::new(&context, window.clone()).map_err(failed)?))
    }

    /// The processor's follows the window by itself.
    pub fn resize(&mut self, graphics: Option<&Graphics>, width: u32, height: u32) {
        if let (Self::Gpu(surface), Some(graphics)) = (self, graphics) {
            graphics.resize(surface, width, height);
        }
    }

    pub fn show(&mut self, graphics: Option<&mut Graphics>, window: &Window, text: &mut Text, quads: &[Quad], layer: Option<Layer>) -> Shown {
        match (self, graphics) {
            (Self::Gpu(surface), Some(graphics)) => graphics.show(surface, window, text, quads, layer),
            (Self::Gpu(_), None) => Shown::Later,
            (Self::Cpu(surface), _) => {
                let size = window.inner_size();
                let (Some(width), Some(height)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return Shown::Later };
                let mut show = || {
                    surface.resize(width, height)?;
                    let mut pixels = surface.buffer_mut()?;
                    software::draw(&mut pixels, size.into(), text, quads);
                    window.pre_present_notify();
                    pixels.present()
                };
                match show() {
                    Ok(()) => Shown::Yes,
                    Err(error) => {
                        eprintln!("ori-term: Could not use the GPU: {error}. The app will draw with the CPU instead, which is slower.");
                        Shown::Later
                    }
                }
            }
        }
    }
}

const MOST_REFUSED: u32 = 8;

/// A window's place on the screen.
pub struct Surface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// How often in a row it could not be drawn on.
    refused: u32,
    /// Whether the desktop can show what is behind the window.
    clear: bool,
    /// Nothing has been shown on it yet.
    fresh: bool,
}

impl Surface {
    /// Whether what is drawn half through shows what is behind the window.
    pub fn is_see_through(&self) -> bool {
        self.config.alpha_mode == wgpu::CompositeAlphaMode::PreMultiplied
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Yes,
    /// The window cannot be drawn on now, or not before it is drawn again.
    Later,
    Again,
}

impl Graphics {
    /// Starts the driver and tells when that is done, and when it fails later.
    pub fn start(display: OwnedDisplayHandle, window: Arc<Window>, failed: impl Fn() + Clone + Send + Sync + 'static, tell: impl FnOnce(Started) + Send + 'static) -> Result<()> {
        let run = move || tell(Started(Self::new((&display, &window), failed)));
        if system::DRAWS_ANYWHERE {
            std::thread::Builder::new().name("graphics".into()).spawn(run)?;
        } else {
            run();
        }
        Ok(())
    }

    /// Whether it worked for long enough to be started again.
    pub fn is_proven(&self) -> bool {
        self.since.elapsed() >= PROVEN
    }

    fn new(on: (&OwnedDisplayHandle, &Arc<Window>), failed: impl Fn() + Clone + Send + Sync + 'static) -> Result<(Self, wgpu::Surface<'static>)> {
        // Starting every kind of driver takes twice as long as starting one, so
        // the second is tried only where the first fails.
        let mut order = [wgpu::Backends::PRIMARY, wgpu::Backends::GL];
        if drivers::opengl_first() {
            order.reverse();
        }
        let (instance, surface, gpu) = Self::connect(on, order[0], failed.clone()).or_else(|_| Self::connect(on, order[1], failed))?;
        let formats = surface.get_capabilities(&gpu.adapter).formats;
        // Text is blended as it is stored, so the format must not convert.
        let format = formats.iter().copied().find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm));
        let format = format.with_context(|| format!("the screen and GPU share no image format (only {formats:?})"))?;
        let renderer = Renderer::new(&gpu, format);
        let graphics = Self { instance, gpu, renderer, format, since: Instant::now(), effects: None, asked: Vec::new() };
        if let Some(why) = graphics.gpu.failure() {
            bail!("the GPU: {why}");
        }
        Ok((graphics, surface))
    }

    fn connect((display, window): (&OwnedDisplayHandle, &Arc<Window>), backends: wgpu::Backends, failed: impl Fn() + Send + Sync + 'static) -> Result<(wgpu::Instance, wgpu::Surface<'static>, Gpu)> {
        let mut options = wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(display.clone())) };
        // What a window showed by the usual way stays under it for good, and would be seen
        // where the window is made see-through later.
        options.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
        let instance = wgpu::Instance::new(options);
        let surface = instance.create_surface(Anywhere(window.clone()))?;
        let gpu = Gpu::new(&instance, Some(&surface), failed)?;
        Ok((instance, surface, gpu))
    }

    pub fn surface(&self, window: &Arc<Window>) -> Result<Surface> {
        self.configure(self.instance.create_surface(window.clone())?, window)
    }

    pub fn configure(&self, surface: wgpu::Surface<'static>, window: &Window) -> Result<Surface> {
        let size = window.inner_size();
        let (width, height) = self.within(size.width, size.height);
        let mut config = surface.get_default_config(&self.gpu.adapter, width, height).context("the GPU cannot draw to this window")?;
        config.format = self.format;
        config.view_formats = vec![];
        // The newest picture replaces one still waiting, so typing never queues
        // behind old frames.
        let can = surface.get_capabilities(&self.gpu.adapter);
        let modes = can.present_modes;
        config.present_mode = if modes.contains(&wgpu::PresentMode::Mailbox) { wgpu::PresentMode::Mailbox } else { wgpu::PresentMode::Fifo };
        config.desired_maximum_frame_latency = 1;
        surface.configure(&self.gpu.device, &config);
        let clear = can.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied);
        Ok(Surface { surface, config, refused: 0, clear, fresh: true })
    }

    /// Has what is behind the window show through, or not. That costs the desktop work, so
    /// it is on only while it is wanted.
    pub fn let_through(&self, surface: &mut Surface, on: bool) {
        let mode = if on && surface.clear { wgpu::CompositeAlphaMode::PreMultiplied } else { wgpu::CompositeAlphaMode::Auto };
        if surface.config.alpha_mode != mode {
            surface.config.alpha_mode = mode;
            surface.surface.configure(&self.gpu.device, &surface.config);
        }
    }

    /// A larger one would be an error.
    fn within(&self, width: u32, height: u32) -> (u32, u32) {
        let most = self.gpu.texture_limit();
        (width.clamp(1, most), height.clamp(1, most))
    }

    pub fn resize(&self, surface: &mut Surface, width: u32, height: u32) {
        let size = self.within(width, height);
        // The driver makes all its pictures anew for this, even at the size they have.
        if size == (surface.config.width, surface.config.height) {
            return;
        }
        (surface.config.width, surface.config.height) = size;
        surface.surface.configure(&self.gpu.device, &surface.config);
    }

    /// The picture of a window as it is shown.
    pub fn capture(&mut self, size: (u32, u32), text: &mut Text, quads: &[Quad], layer: Option<Layer>) -> Result<Shot, ori_render::gpu::Error> {
        match (&self.effects, layer) {
            (Some(effects), Some(Layer { stage, area, under, given })) => self.renderer.capture_through(&self.gpu, size, text, quads, Through { effects, stage, area, under, given }),
            _ => self.renderer.capture(&self.gpu, size, text, quads, [0; 4], 0.0),
        }
    }

    pub fn show(&mut self, surface: &mut Surface, window: &Window, text: &mut Text, quads: &[Quad], layer: Option<Layer>) -> Shown {
        use wgpu::CurrentSurfaceTexture as Current;
        let (frame, stale) = match surface.surface.get_current_texture() {
            Current::Success(frame) => (frame, false),
            Current::Suboptimal(frame) => (frame, true),
            Current::Timeout | Current::Occluded => return Shown::Later,
            Current::Outdated | Current::Lost | Current::Validation => {
                // One that stays so would be tried for ever.
                surface.refused += 1;
                if surface.refused > MOST_REFUSED || self.gpu.failure().is_some() {
                    self.gpu.fail("a window can be drawn on no longer");
                    return Shown::Later;
                }
                surface.surface.configure(&self.gpu.device, &surface.config);
                return Shown::Again;
            }
        };
        surface.refused = 0;
        match (&self.effects, layer) {
            (Some(effects), Some(Layer { stage, area, under, given })) => self.renderer.draw_through(&self.gpu, &frame.texture, text, quads, [0; 4], Through { effects, stage, area, under, given }),
            _ => self.renderer.draw(&self.gpu, &frame.texture, text, quads, [0; 4], 0.0),
        }
        window.pre_present_notify();
        self.gpu.queue.present(frame);
        if std::mem::take(&mut surface.fresh) {
            system::taken_over(window);
        }
        if stale {
            surface.surface.configure(&self.gpu.device, &surface.config);
        }
        Shown::Yes
    }
}

/// A window whose handle may be taken on any thread.
struct Anywhere(Arc<Window>);

impl HasWindowHandle for Anywhere {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        system::drawable(&self.0)
    }
}

impl HasDisplayHandle for Anywhere {
    fn display_handle(&self) -> std::result::Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}
