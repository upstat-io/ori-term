//! What windows are drawn on. The GPU, whose driver takes longer to start than
//! all else together, does so on a thread of its own, and until it is ready the
//! processor draws. Where there is no usable GPU it goes on doing so.

pub use crate::system::Shows;
use crate::system;
use crate::drivers;
use anyhow::{Context, Result, anyhow, bail};
use ori_render::capture::Shot;
use ori_render::effect::{Effects, Given, Stage, Through};
use ori_render::gpu::{Gpu, Renderer};
use ori_render::quad::{Quad, Rect};
use ori_render::software::{Bands, Past};
use ori_render::text::Text;
use ori_render::wgpu;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use winit::event_loop::OwnedDisplayHandle;
use winit::raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, WindowHandle};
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
    /// It draws on the processor, and is here only for what we cannot do there ourselves.
    pub stands_in: bool,
}

/// The only drivers there are draw on the processor. We do that ourselves with a fraction of the
/// work, memory and threads.
#[derive(Debug)]
pub struct NoneFaster;

impl std::fmt::Display for NoneFaster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the graphics driver draws on the processor")
    }
}

impl std::error::Error for NoneFaster {}

fn is_slower(kind: wgpu::DeviceType) -> bool {
    kind == wgpu::DeviceType::Cpu
}

/// What of a window is drawn through effects.
pub struct Layer<'a> {
    pub stage: &'a mut Option<Stage>,
    pub area: Rect,
    /// How many of the quads are under them.
    pub under: usize,
    pub given: &'a Given,
}

/// Whether a driver is being started. The app hears only later what came of it.
static STARTING: AtomicBool = AtomicBool::new(false);

pub fn is_starting() -> bool {
    STARTING.load(Ordering::Relaxed)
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
    Cpu(Processor),
}

pub struct Processor {
    surface: softbuffer::Surface<OwnedDisplayHandle, Arc<Window>>,
    past: Past,
    tries: Tries,
}

/// The wait before the first new try of a picture that failed. It doubles with each.
const AGAIN: Duration = Duration::from_millis(50);

/// How often in a row a picture could not be shown.
#[derive(Debug, Default)]
struct Tries(u32);

impl Tries {
    /// One failed. Says whether it is the first in a row, and how long to wait before the next.
    /// After some it is left to whatever changes next, or a window that can never be drawn would
    /// keep the processor awake.
    fn failed(&mut self) -> (bool, Option<Duration>) {
        let before = self.0;
        self.0 = before.saturating_add(1);
        (before == 0, (before < MOST_REFUSED).then(|| AGAIN * (1 << before)))
    }
}

impl Canvas {
    pub fn on_cpu(display: OwnedDisplayHandle, window: &Arc<Window>) -> Result<Self> {
        let failed = |e: softbuffer::SoftBufferError| anyhow!("drawing without the GPU: {e}");
        let context = softbuffer::Context::new(display).map_err(failed)?;
        let surface = softbuffer::Surface::new(&context, window.clone()).map_err(failed)?;
        Ok(Self::Cpu(Processor { surface, past: Past::default(), tries: Tries::default() }))
    }

    /// The processor's follows the window by itself.
    pub fn resize(&mut self, graphics: Option<&Graphics>, width: u32, height: u32) {
        if let (Self::Gpu(surface), Some(graphics)) = (self, graphics) {
            graphics.resize(surface, width, height);
        }
    }

    /// `lines` says where the first line of text begins and how tall each is, as text that
    /// scrolls is moved and not drawn again.
    pub fn show(&mut self, graphics: Option<&mut Graphics>, window: &Window, text: &mut Text, quads: &[Quad], lines: (i32, i32), layer: Option<Layer>) -> Shown {
        match (self, graphics) {
            (Self::Gpu(surface), Some(graphics)) => graphics.show(surface, window, text, quads, layer),
            (Self::Gpu(_), None) => Shown::Later,
            (Self::Cpu(Processor { surface, past, tries }), _) => {
                let size = window.inner_size();
                let (Some(width), Some(height)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return Shown::Later };
                let mut show = || {
                    surface.resize(width, height)?;
                    let mut pixels = surface.buffer_mut()?;
                    let age = pixels.age();
                    past.draw(&mut pixels, age, Bands::of(size.into(), lines, quads, text.generation()), text, quads);
                    window.pre_present_notify();
                    // Always all of it: X11 without a compositor forgets what was covered, and
                    // tells no more than that the window is to be drawn.
                    pixels.present()
                };
                match show() {
                    Ok(()) => {
                        *tries = Tries::default();
                        Shown::Yes
                    }
                    Err(error) => {
                        past.forget();
                        let (first, wait) = tries.failed();
                        if first {
                            eprintln!("ori-term: the processor's picture could not be shown, and is tried again: {error}");
                        }
                        wait.map_or(Shown::Later, Shown::After)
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
    clear: Clear,
    /// Whether that was wanted when it was last asked for, and whether it is so.
    wanted: bool,
    through: Shows,
    /// So many pictures are still to be shown before what the processor drew goes.
    fresh: u8,
}

/// On a Mac the processor's picture is a layer of its own. If that went before the first picture
/// of the GPU is seen, there would be nothing for a moment, so it goes with the second.
const FRESH: u8 = if cfg!(target_os = "macos") { 2 } else { 1 };

impl Surface {
    /// Whether what is drawn half through shows what is behind the window.
    pub fn is_see_through(&self) -> bool {
        self.through == Shows::Yes
    }

    /// The same with the reason. None if it is not wanted or was not asked for yet.
    pub fn through(&self) -> Option<Shows> {
        self.wanted.then_some(self.through)
    }
}

/// How a window comes to show what is behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clear {
    Never,
    /// The driver offers it and has to be told.
    Told,
    /// The driver hands on how much each pixel covers without a word, and the desktop goes by
    /// that if the window was made for it.
    Anyway(RawWindowHandle),
    /// The driver offers it only to windows that were made for it, and this one may not be.
    Made(RawWindowHandle),
}

impl Clear {
    /// The drawing library says of OpenGL that it can never do this, without asking. With Mesa's
    /// it does. Of others that is not known, and a window that is solid is better than one
    /// whose ground only turns dark.
    fn of(modes: &[wgpu::CompositeAlphaMode], driver: &wgpu::AdapterInfo, window: Option<RawWindowHandle>) -> Self {
        if modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
            return Self::Told;
        }
        match (window, driver.backend) {
            (Some(window), wgpu::Backend::Gl) if cfg!(target_os = "linux") && driver.driver_info.contains("Mesa") => Self::Anyway(window),
            (Some(window), wgpu::Backend::Vulkan) => Self::Made(window),
            _ => Self::Never,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Yes,
    /// The window cannot be drawn on now, or not before it is drawn again.
    Later,
    /// It failed, and is worth another try after this time.
    After(Duration),
    Again,
}

impl Graphics {
    /// Starts the driver and tells when that is done, and when it fails later. One that draws on
    /// the processor is taken only if `needed`, and else it ends with [`NoneFaster`].
    pub fn start(display: OwnedDisplayHandle, window: Arc<Window>, needed: bool, failed: impl Fn() + Clone + Send + Sync + 'static, tell: impl FnOnce(Started) + Send + 'static) -> Result<()> {
        STARTING.store(true, Ordering::Relaxed);
        let run = move || {
            let started = Started(Self::new((&display, &window), needed, failed));
            STARTING.store(false, Ordering::Relaxed);
            tell(started);
        };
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

    fn new(on: (&OwnedDisplayHandle, &Arc<Window>), needed: bool, failed: impl Fn() + Clone + Send + Sync + 'static) -> Result<(Self, wgpu::Surface<'static>)> {
        // Starting every kind of driver takes twice as long as starting one, so
        // the second is tried only where the first fails.
        let mut order = [wgpu::Backends::PRIMARY, wgpu::Backends::GL];
        if drivers::opengl_first() {
            order.reverse();
        }
        let always = drivers::software_too();
        let any = needed || always;
        let (instance, surface, gpu) = Self::connect(on, order[0], any, failed.clone()).or_else(|first| {
            let slow = first.is::<NoneFaster>();
            if slow && !drivers::has_hardware() {
                return Err(first);
            }
            // That the first was slow says more than that there is no second.
            Self::connect(on, order[1], any, failed).map_err(|second| if slow { first } else { second })
        })?;
        let formats = surface.get_capabilities(&gpu.adapter).formats;
        // Text is blended as it is stored, so the format must not convert.
        let format = formats.iter().copied().find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm));
        let format = format.with_context(|| format!("the screen and GPU share no image format (only {formats:?})"))?;
        let renderer = Renderer::new(&gpu, format);
        let stands_in = !always && is_slower(gpu.adapter.get_info().device_type);
        let graphics = Self { instance, gpu, renderer, format, since: Instant::now(), effects: None, asked: Vec::new(), stands_in };
        if let Some(why) = graphics.gpu.failure() {
            bail!("the GPU: {why}");
        }
        Ok((graphics, surface))
    }

    fn connect((display, window): (&OwnedDisplayHandle, &Arc<Window>), backends: wgpu::Backends, any: bool, failed: impl Fn() + Send + Sync + 'static) -> Result<(wgpu::Instance, wgpu::Surface<'static>, Gpu)> {
        let mut options = wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(display.clone())) };
        // What a window showed by the usual way stays under it for good, and would be seen
        // where the window is made see-through later.
        options.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
        let instance = wgpu::Instance::new(options);
        let surface = instance.create_surface(Anywhere(window.clone()))?;
        let adapter = Gpu::adapter(&instance, Some(&surface))?;
        if !any && is_slower(adapter.get_info().device_type) {
            bail!(NoneFaster);
        }
        let mut gpu = Gpu::on(adapter, failed)?;
        gpu.direct = system::direct(&gpu.device);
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
        let clear = Clear::of(&can.alpha_modes, &self.gpu.adapter.get_info(), window.window_handle().ok().map(|h| h.as_raw()));
        Ok(Surface { surface, config, refused: 0, clear, wanted: false, through: Shows::No, fresh: FRESH })
    }

    /// Has what is behind the window show through, or not. That costs the desktop work, so
    /// it is on only while it is wanted.
    pub fn let_through(&self, surface: &mut Surface, on: bool) {
        // This is said for every picture, and the answer may be a question to the desktop.
        if surface.wanted == on {
            return;
        }
        surface.wanted = on;
        surface.through = match surface.clear {
            _ if !on => Shows::No,
            Clear::Never => Shows::No,
            Clear::Told => Shows::Yes,
            Clear::Anyway(window) => system::mixes(window),
            // The driver has refused this one, whatever the desktop says.
            Clear::Made(window) => if system::mixes(window) == Shows::Anew { Shows::Anew } else { Shows::No },
        };
        let mode = if surface.is_see_through() && surface.clear == Clear::Told { wgpu::CompositeAlphaMode::PreMultiplied } else { wgpu::CompositeAlphaMode::Auto };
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
        if stale {
            surface.surface.configure(&self.gpu.device, &surface.config);
        }
        if surface.fresh > 0 {
            surface.fresh -= 1;
            if surface.fresh > 0 {
                return Shown::Again;
            }
            system::taken_over(window);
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::ptr::NonNull;
    use wgpu::{AdapterInfo, Backend, CompositeAlphaMode, DeviceType};
    use winit::raw_window_handle::WaylandWindowHandle;

    #[test]
    fn a_picture_that_fails_is_told_once_and_tried_again_but_not_for_ever() {
        let mut tries = Tries::default();
        let all: Vec<_> = (0..MOST_REFUSED + 3).map(|_| tries.failed()).collect();
        assert_eq!(all.iter().filter(|t| t.0).count(), 1, "it is told each time");
        assert!(all[0].0);
        let waits: Vec<_> = all.iter().map_while(|t| t.1).collect();
        assert_eq!(waits.len(), MOST_REFUSED as usize);
        assert!(waits[0] == AGAIN && waits.windows(2).all(|w| w[1] == w[0] * 2));
        assert!(all[waits.len()..].iter().all(|t| t.1.is_none()), "it never rests");
        tries = Tries::default();
        assert_eq!(tries.failed(), (true, Some(AGAIN)), "one after a picture that was shown is another failure");
    }

    #[test]
    fn only_a_driver_that_is_known_to_draw_on_the_processor_is_slower() {
        let kinds = [DeviceType::Other, DeviceType::IntegratedGpu, DeviceType::DiscreteGpu, DeviceType::VirtualGpu, DeviceType::Cpu];
        assert_eq!(kinds.map(is_slower), [false, false, false, false, true]);
        assert!(anyhow!(NoneFaster).is::<NoneFaster>(), "whoever hears of it can tell it from a failure");
    }

    #[test]
    fn a_window_is_see_through_only_where_that_is_known() {
        let window = RawWindowHandle::Wayland(WaylandWindowHandle::new(NonNull::dangling()));
        let driver = |backend, says: &str| {
            let mut info = AdapterInfo::new(DeviceType::Other, backend);
            info.driver_info = says.into();
            info
        };
        let clear = |modes: &[_], driver| Clear::of(modes, &driver, Some(window));
        let solid = [CompositeAlphaMode::Opaque];

        let mesa = "OpenGL ES 3.2 Mesa 26.2.8";
        assert_eq!(clear(&solid, driver(Backend::Gl, mesa)), Clear::Anyway(window));
        assert_eq!(clear(&solid, driver(Backend::Gl, "OpenGL ES 3.2 NVIDIA 620.85.02")), Clear::Never);
        // Vulkan is asked and believed, whoever made the driver.
        assert_eq!(clear(&solid, driver(Backend::Vulkan, mesa)), Clear::Made(window));
        assert_eq!(clear(&solid, driver(Backend::Metal, "")), Clear::Never);
        assert_eq!(clear(&[CompositeAlphaMode::Opaque, CompositeAlphaMode::PreMultiplied], driver(Backend::Vulkan, mesa)), Clear::Told);
    }
}
