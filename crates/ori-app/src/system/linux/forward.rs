//! Wayland lets a window come forward only with a token that the desktop gave for a click,
//! and the window library has no way to use one for a window that is there already.

use super::foreign;
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
use winit::window::Window;

/// Says whether the window system knows of such tokens.
pub fn bring(window: &Window, token: String) -> bool {
    let asked = foreign::ask(window, |activation: XdgActivationV1, surface| {
        activation.activate(token, surface);
        activation.destroy();
    });
    asked.is_some()
}
