//! macOS.

mod board;
mod composing;
mod dropdown;
mod font;
mod frame;
mod keys;
mod notices;
mod play;
mod secure;
mod services;

pub use board::Board;
pub use composing::{left_over, was_given};
pub use dropdown::{Hung, beginning, hung, list};
pub use keys::{Claim, heed_option, option_keys};
pub use notices::Service;
pub use play::{play, ring};
pub use secure::Secret;

pub use font::{GUESSES_FONTS, font_rules, fonts};
pub use super::without::{Adapter, Carrier, Gift, READERS_ASK, SHOWN_AT_ONCE, SurfaceId, ask_for_token, raise};
pub use super::unix::{Folder, containers, drawable, free, is_local, is_minimized, keep_private, leave, let_through, permissions, read_same, settle_file, shells, silence, taken_over};

use super::{Area, without};
use crate::app::Signal;
use crate::buttons::Controls;
use crate::chrome::Buttons;
use crate::opening;
use anyhow::Result;
use ori_mux::WindowId;
use ori_render::quad::{Rect, Rgba};
use std::path::Path;
use std::sync::Arc;
use winit::dpi::PhysicalPosition;
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::{Window, WindowAttributes, WindowLevel};

/// The system draws the edge of every window, and its buttons over our bar.
pub const OWN_FRAME: bool = false;
pub const LOWERS_WINDOWS: bool = false;
/// It shows a new size at once, also while it takes the window to full screen, with
/// whatever was drawn by then.
pub const STRETCHES: bool = true;
/// Whether text that fingers let go of goes on only if the app sees to it. macOS sees
/// to it.
pub const FINGERS_STOP: bool = false;
/// Windows may be touched only from the main thread.
pub const DRAWS_ANYWHERE: bool = false;

/// The system starts what is to be hidden like all else, and hides it.
pub fn asked_for() -> crate::workspace::Shown {
    crate::workspace::Shown::default()
}

/// Shows a window for the first time.
pub fn show(window: &Window, _: bool) {
    window.set_visible(true);
}

/// Each pane takes several files here and in the daemon.
pub fn start() {
    ori_pty::open_more();
}

/// A window goes to a screen of its own from one that it was seen on.
pub const FILLS_LATER: bool = true;

pub struct Desktop;

impl Desktop {
    pub fn watch(proxy: &EventLoopProxy<Signal>) -> Self {
        frame::watch_shade(proxy);
        frame::watch_quitting(proxy);
        services::offer(proxy);
        Self
    }

    pub fn is_light(&mut self, event_loop: &ActiveEventLoop) -> Option<bool> {
        without::is_light(event_loop)
    }

    /// It draws them itself.
    pub fn controls(&self) -> Option<Controls> {
        None
    }
}

/// The system's own buttons and menu bar, if the window can be asked for them.
pub struct Native(Option<frame::Frame>);

impl Native {
    pub fn new(window: &Window, id: WindowId, proxy: &EventLoopProxy<Signal>, ground: Rgba) -> Self {
        Self(frame::Frame::new(window, id, proxy, ground))
    }

    pub fn buttons(&self, _: &Window, _: bool) -> Buttons {
        let (left, right) = self.0.as_ref().map_or((0.0, 0.0), |f| f.taken());
        Buttons::Native { left, right }
    }

    /// How far the menu bar reaches into the window, in logical pixels.
    pub fn covered(&self) -> f64 {
        self.0.as_ref().map_or(0.0, |f| f.covered())
    }

    /// The command for a double click on the bar.
    pub fn double_click(&self) -> Option<&'static str> {
        match self.0.as_ref().map(|f| f.double_click()) {
            Some(frame::DoubleClick::Nothing) => None,
            Some(frame::DoubleClick::Minimize) => Some("window.minimize"),
            _ => Some("window.maximize"),
        }
    }

    pub fn color(&self, window: &Window, ground: Rgba) {
        if let Some(frame) = &self.0 {
            frame.color(window, ground);
        }
    }

    /// The system asks nobody where the button for maximizing is.
    pub fn maximizes_at(&self, _: Option<Rect>) {}
}

/// A window goes to a screen of its own from one that it has to be on already, so none can
/// begin there.
pub fn attributes(attributes: WindowAttributes, _: bool) -> WindowAttributes {
    frame::attributes(attributes)
}

pub fn area(event_loop: &ActiveEventLoop, wanted: &str) -> Option<Area> {
    super::pointed(event_loop, wanted, frame::free)
}

/// It ends when this goes.
pub struct Blur(Arc<Window>);

impl Drop for Blur {
    fn drop(&mut self) {
        self.0.set_blur(false);
    }
}

/// Has the system blur what is behind the window.
pub fn blur(window: &Arc<Window>) -> Option<Blur> {
    window.set_blur(true);
    Some(Blur(window.clone()))
}

pub fn dropping(attributes: WindowAttributes, _: Option<String>) -> WindowAttributes {
    attributes.with_window_level(WindowLevel::AlwaysOnTop)
}

/// Lets another app of ours bring its window forward, which needs no leave.
pub fn let_forward() {}

pub struct Pointer;

impl Pointer {
    pub fn new() -> Self {
        Self
    }

    pub fn place(&self) -> Option<PhysicalPosition<i32>> {
        frame::pointer()
    }
}

pub fn hand_over(what: &str, _: opening::Token, failed: impl FnOnce(String) + Send + 'static) -> Result<()> {
    opening::start(vec!["/usr/bin/open".into(), what.into()], None, failed)
}

/// Many programs are folders, and opening one starts it, so what is found is only shown.
pub fn reveal(path: &Path, _: bool, _: opening::Token, failed: impl FnOnce(String) + Send + 'static) -> Result<()> {
    opening::start(vec!["/usr/bin/open".into(), "-R".into(), path.display().to_string()], None, failed)
}

/// What tells this computer from others, as programs know it.
pub fn machine() -> Option<String> {
    unsafe extern "C" {
        fn gethostuuid(id: *mut u8, wait: *const libc::timespec) -> libc::c_int;
    }
    let mut id = [0u8; 16];
    let wait = libc::timespec { tv_sec: 1, tv_nsec: 0 };
    // SAFETY: both live through the call, and an id has 16 bytes.
    let failed = unsafe { gethostuuid(id.as_mut_ptr(), &wait) } != 0;
    let part = |range: std::ops::Range<usize>| id[range].iter().map(|b| format!("{b:02X}")).collect::<String>();
    (!failed).then(|| [part(0..4), part(4..6), part(6..8), part(8..10), part(10..16)].join("-"))
}

/// Where the person keeps files that came from elsewhere.
pub fn downloads() -> Option<std::path::PathBuf> {
    crate::settings::home().map(|home| home.join("Downloads"))
}
