//! What Linux and Windows do alike.

use crate::app::Signal;
use crate::chrome::Buttons;
use anyhow::Result;
use ori_mux::WindowId;
use ori_render::quad::{Rect, Rgba};
use std::path::Path;
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

/// Windows may have an edge and buttons of ours.
pub const OWN_FRAME: bool = true;

/// What a window has from the system besides its handle.
pub struct Native;

impl Native {
    pub fn new(_: &Window, _: WindowId, _: &EventLoopProxy<Signal>, _: Rgba) -> Self {
        Self
    }

    pub fn buttons(&self, window: &Window, ours: bool) -> Buttons {
        if ours { Buttons::Ours { maximized: window.is_maximized() } } else { Buttons::Native { left: 0.0, right: 0.0 } }
    }

    pub fn covered(&self) -> f64 {
        0.0
    }

    /// Has the system move the window with the pointer. If it refuses, nothing is lost.
    pub fn drag(&self, window: &Window) {
        let _ = window.drag_window();
    }

    pub fn double_click(&self) -> Option<&'static str> {
        Some("window.maximize")
    }

    #[cfg_attr(windows, allow(dead_code))]
    pub fn color(&self, _: &Window, _: Rgba) {}

    /// The system asks nobody where the button for maximizing is.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn maximizes_at(&self, _: Option<Rect>) {}
}

/// Copies by the GPU cost nothing that lasts.
pub fn direct(_: &ori_render::wgpu::Device) -> Option<Box<dyn ori_render::gpu::Direct>> {
    None
}

/// Shows a folder, or a file in its folder.
pub fn reveal(path: &Path, folder: bool, token: crate::opening::Token, failed: impl FnOnce(String) + Send + 'static) -> Result<()> {
    let folder = if folder { path } else { path.parent().unwrap_or(path) };
    super::hand_over(&folder.display().to_string(), token, failed)
}
