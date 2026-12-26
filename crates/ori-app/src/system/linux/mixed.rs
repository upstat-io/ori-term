//! Whether the desktop goes by how much each pixel of a window covers.

use crate::graphics::Shows;
use winit::raw_window_handle::RawWindowHandle;
use x11rb::protocol::xproto::ConnectionExt as _;

/// Under Wayland every desktop does. Under X11 only a window that was made for it is mixed with
/// what is behind it, and only while a program runs that does so. Without one its ground would
/// turn dark and show nothing.
pub fn mixes(window: RawWindowHandle) -> Shows {
    match window {
        RawWindowHandle::Wayland(_) => Shows::Yes,
        RawWindowHandle::Xlib(handle) => mixed(handle.window as u32).unwrap_or(Shows::No),
        RawWindowHandle::Xcb(handle) => mixed(handle.window.get()).unwrap_or(Shows::No),
        _ => Shows::No,
    }
}

fn mixed(window: u32) -> Option<Shows> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let mixer = connection.intern_atom(false, format!("_NET_WM_CM_S{screen}").as_bytes()).ok()?.reply().ok()?.atom;
    let runs = connection.get_selection_owner(mixer).ok()?.reply().ok()?.owner != x11rb::NONE;
    if !runs {
        return Some(Shows::No);
    }
    Some(if connection.get_geometry(window).ok()?.reply().ok()?.depth == 32 { Shows::Yes } else { Shows::Anew })
}
