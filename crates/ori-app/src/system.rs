//! What the systems do each in their own way. There is one file for each with the same
//! names in it, so nothing outside this folder asks which system it runs on to do a thing.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;
#[cfg(not(target_os = "macos"))]
mod bare;
#[cfg(unix)]
mod unix;
#[cfg(not(target_os = "linux"))]
mod without;
mod below;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use mac::*;
#[cfg(windows)]
pub use windows::*;

pub use below::*;

use ori_core::System;
use ori_mux::WindowId;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::monitor::MonitorHandle;

/// The part of a screen that windows can have, in the pixels that the system places them by.
#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    pub name: String,
    pub corner: (f64, f64),
    pub size: (f64, f64),
    /// Whether those are logical pixels.
    pub logical: bool,
}

/// How the app begins, without a word to the desktop if it is there for one key only.
#[cfg(not(target_os = "macos"))]
pub fn beginning<T>(builder: winit::event_loop::EventLoopBuilder<T>, _: bool) -> winit::event_loop::EventLoopBuilder<T> {
    builder
}

/// Whether the app is among those that the desktop lists. Elsewhere windows are listed.
#[cfg(not(target_os = "macos"))]
pub fn list(_: bool) {}

/// Where a window may have an edge and buttons of ours.
pub const FRAME: &[System] = &[System::Linux, System::Windows];
const _: () = assert!(OWN_FRAME == System::is_among(FRAME));

/// Where Ctrl and Alt together type what AltGr does.
pub const CTRL_ALT: &[System] = &[System::Windows];
pub const CTRL_ALT_TYPES: bool = System::is_among(CTRL_ALT);

/// Where one that takes all memory can end what was started beside it.
pub const SCOPES: &[System] = &[System::Linux];

#[cfg(not(target_os = "linux"))]
pub fn keep_apart(_: bool) {}

#[cfg(not(target_os = "linux"))]
pub fn set_apart(_: u32, _: &str, _: bool) {}

#[cfg(not(target_os = "linux"))]
pub fn has_printed(_: impl FnOnce() -> Option<u32>) {}

#[cfg(not(target_os = "linux"))]
pub fn was_drawn(_: &winit::window::Window, _: &Native) {}

/// Where a console stands between a shell and the app, and there are two to choose from.
pub const CONSOLES: &[System] = &[System::Windows];

crate::choice::words! {
    /// Which console new shells run in.
    pub enum Console {
        /// The one that the app brings along. The system's is taken where it does not start.
        Newer = "newer",
        System = "system",
    }
}

/// Only a Mac has keys that are Alt for one person and part of the layout for another.
pub const OPTION: &[System] = &[System::Macos];
pub const HAS_OPTION: bool = System::is_among(OPTION);

#[cfg(not(target_os = "macos"))]
pub fn heed_option(_: &std::sync::Arc<winit::window::Window>, _: crate::keys::OptionKeys, _: Vec<(char, bool)>, _: bool) {}

#[cfg(not(target_os = "macos"))]
pub fn option_keys() -> Option<crate::keys::OptionKeys> {
    None
}

/// Only a Mac's window library loses what comes after a composition, or tells it twice.
#[cfg(not(target_os = "macos"))]
pub fn left_over() -> Option<(String, Option<(char, bool)>)> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn was_given(_: &str) -> bool {
    false
}

/// Elsewhere no program can ask that others do not read the keyboard.
pub const SECRETS: &[System] = &[System::Macos];
pub const KEEPS_SECRETS: bool = System::is_among(SECRETS);

#[cfg(not(target_os = "macos"))]
pub enum Secret {}

#[cfg(not(target_os = "macos"))]
impl Secret {
    pub fn keep() -> Option<Self> {
        None
    }
}

/// Where the app itself can become what the system opens files and links of a terminal with.
/// Elsewhere the installer does that.
pub const HANDS: &[System] = &[System::Macos];

// It knows no system, so it is tried on all of them.
#[cfg(all(test, not(target_os = "macos")))]
#[path = "system/mac/sshlink.rs"]
mod sshlink;

/// The part `free` of the screen that is meant by a name, by `first`, or by `pointer`.
pub fn pointed(event_loop: &ActiveEventLoop, wanted: &str, free: fn(&MonitorHandle) -> (PhysicalPosition<f64>, PhysicalSize<f64>)) -> Option<Area> {
    let screens: Vec<_> = event_loop.available_monitors().collect();
    let holds = |s: &&MonitorHandle, at: PhysicalPosition<i32>| {
        let (corner, size) = (s.position(), s.size());
        (0..size.width as i32).contains(&(at.x - corner.x)) && (0..size.height as i32).contains(&(at.y - corner.y))
    };
    let below = || Pointer::new().place().and_then(|at| screens.iter().find(|s| holds(s, at)));
    let named = screens.iter().find(|s| s.name().as_deref() == Some(wanted));
    let screen = named.or_else(|| if wanted == "first" { None } else { below() }).cloned().or_else(|| event_loop.primary_monitor()).or_else(|| screens.first().cloned())?;
    let (corner, size) = free(&screen);
    Some(Area { name: screen.name().unwrap_or_default(), corner: corner.into(), size: size.into(), logical: false })
}

/// What the system says that the window library does not pass on. No system says all of it.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(windows, allow(dead_code))]
pub enum News {
    /// A screen reader or the like came or went.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Reader(bool),
    /// The desktop turned light or dark.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Light(bool),
    /// It turned one or the other, which has to be asked for.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Turned,
    /// The buttons of windows are others, or elsewhere.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Buttons,
    /// It is set to this font, or leaves it to others.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Font(ori_render::ori_font::Font, Option<Wish>),
    /// The person quit by the menu or the Dock.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Quit,
    /// They want a window at this folder, by the menu of the file manager.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Open(String),
    /// There are files or links that they opened with the app.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Handed,
    /// The system's buttons or its menu bar came to a window or left it.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Reframed(WindowId),
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Carry(Carry),
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Files(Files),
}

/// What it says of files and text that another program drags.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub enum Files {
    /// At a point of a window, in logical pixels, and whether they are files.
    Hang(SurfaceId, f64, f64, bool),
    Away,
    /// They fell where they were last over: addresses, one to a line.
    List(String),
    Text(String),
}

/// What it says about a drag that it carries. Points are logical pixels of a window.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub enum Carry {
    Over(SurfaceId, f64, f64),
    /// Over no window of ours.
    Away,
    Dropped,
    Cancelled,
    /// The last word on a drag, after either.
    Ended,
    /// Time to try again what [`Carrier::attach`] could not do yet.
    Again,
}
