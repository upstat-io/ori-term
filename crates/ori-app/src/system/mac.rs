//! macOS.

mod board;
mod composing;
mod defaults;
mod dropdown;
mod font;
mod frame;
mod gift;
mod keys;
mod large;
mod menu;
mod notices;
mod play;
mod secure;
mod services;
mod shared;
mod sshlink;
mod trash;

pub use board::Board;
pub use defaults::{Handed, USUAL, handed, in_place, open_with, openers, was_handed};
pub use sshlink::read as ssh_link;
pub use composing::{left_over, was_given};
pub use gift::Gift;
pub use dropdown::{Hung, beginning, hung, list};
pub use frame::{call_up, free as free_of};
pub use keys::{Claim, heed_option, option_keys};
pub use notices::Service;
pub use play::{play, ring};
pub use secure::Secret;
pub use shared::direct;
pub use trash::{identifier, is_open, own_app, trash};

pub use font::{GUESSES_FONTS, font_rules, fonts};
pub use super::without::{Adapter, Carrier, READERS_ASK, SHOWN_AT_ONCE, SurfaceId, ask_for_token, mixes, raise};
pub use super::unix::{Folder, containers, drawable, free, is_local, is_minimized, keep_private, leave, let_through, permissions, read_same, settle_file, shells, silence};

use super::{Area, without};
use crate::system::Tell;
use crate::buttons::Controls;
use crate::system::Buttons;
use anyhow::Result;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, class, msg_send};
use objc2_app_kit::NSView;
use objc2_foundation::NSArray;
use objc2_quartz_core::CALayer;
use ori_mux::WindowId;
use ori_render::quad::{Rect, Rgba};
use std::path::Path;
use std::sync::Arc;
use winit::dpi::PhysicalPosition;
use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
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
pub fn asked_for() -> crate::system::Shown {
    crate::system::Shown::default()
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
    pub fn watch(proxy: &Tell) -> Self {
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
    pub fn new(window: &Window, id: WindowId, proxy: &Tell, ground: Rgba) -> Self {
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

    /// Has the system move the window with the pointer.
    pub fn drag(&self, window: &Window) {
        match &self.0 {
            Some(frame) => frame.drag(),
            None => {
                let _ = window.drag_window();
            }
        }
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

/// Takes away what the processor drew. The library that showed it leaves its layer in the
/// window for good, under that of the GPU: it would hide the desktop where the window is
/// see-through, show at the edge while the window changes its size, and keep its pixels.
pub fn taken_over(window: &Window) {
    let Ok(RawWindowHandle::AppKit(handle)) = window.window_handle().map(|h| h.as_raw()) else { return };
    // SAFETY: the view is that of a window that is borrowed here, on the thread of windows.
    // The methods exist with these types since the first systems that had layers.
    unsafe {
        let view = handle.ns_view.cast::<NSView>().as_ref();
        let Some(root) = view.layer() else { return };
        let layers: Option<Retained<NSArray<CALayer>>> = msg_send![&*root, sublayers];
        let _: () = msg_send![class!(CATransaction), begin];
        let _: () = msg_send![class!(CATransaction), setDisableActions: true];
        // From the top down. The GPU's is of a class of its own, and those of views have the view
        // for a delegate. A GPU that failed has left one too, below that of the one that draws.
        // Copied in one go: the newest systems touch this list while somebody walks through it,
        // which counts as a change and would end the app.
        let (all, mut drawing) = (layers.map(|all| all.to_vec()).unwrap_or_default(), true);
        for layer in all.iter().rev() {
            let owner: Option<Retained<AnyObject>> = msg_send![&**layer, delegate];
            if owner.is_none() && (AnyObject::class(layer) == CALayer::class() || !std::mem::take(&mut drawing)) {
                layer.removeFromSuperlayer();
            }
        }
        let _: () = msg_send![class!(CATransaction), commit];
    }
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

pub fn hand_over(what: &str, _: crate::system::Token, failed: impl FnOnce(String) + Send + 'static) -> Result<()> {
    crate::system::set_off(vec!["/usr/bin/open".into(), what.into()], None, failed)
}

/// Many programs are folders, and opening one starts it, so what is found is only shown.
pub fn reveal(path: &Path, _: bool, _: crate::system::Token, failed: impl FnOnce(String) + Send + 'static) -> Result<()> {
    crate::system::set_off(vec!["/usr/bin/open".into(), "-R".into(), path.display().to_string()], None, failed)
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
    crate::system::home().map(|home| home.join("Downloads"))
}
