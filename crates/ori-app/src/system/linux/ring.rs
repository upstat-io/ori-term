//! The bell that the desktop rings itself, as the person set it there: a sound of its theme, a
//! flash for those who do not hear, or nothing.

use super::foreign;
use std::path::PathBuf;
use wayland_protocols::xdg::system_bell::v1::client::xdg_system_bell_v1::XdgSystemBellV1;
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use winit::window::Window;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::ConnectionExt as _;

/// What every theme of sounds falls back on, where desktops keep them.
const USUAL: &str = "/usr/share/sounds/freedesktop/stereo/bell.oga";

/// Returns what to play instead if the desktop has none.
pub fn ring(window: &Window) -> Option<PathBuf> {
    let rang = match window.display_handle().ok()?.as_raw() {
        RawDisplayHandle::Wayland(_) => on_wayland(window),
        _ => on_x11(),
    };
    if rang.is_some() { None } else { Some(USUAL.into()) }
}

fn on_wayland(window: &Window) -> Option<()> {
    foreign::ask(window, |bell: XdgSystemBellV1, surface| {
        bell.ring(Some(surface));
        bell.destroy();
    })
}

fn on_x11() -> Option<()> {
    let (connection, _) = x11rb::connect(None).ok()?;
    // As loud as the person has it.
    connection.bell(0).ok()?;
    connection.flush().ok()
}
