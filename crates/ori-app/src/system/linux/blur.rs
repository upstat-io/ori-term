//! Has the desktop blur what is behind a window. KDE has had three ways to be asked: a
//! property under X11, a protocol of its own on Wayland, and since 6.7 only the one that is
//! common to all desktops.

use super::foreign;
use std::sync::Arc;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_region::WlRegion;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
use x11rb::wrapper::ConnectionExt as _;

const PROPERTY: &[u8] = b"_KDE_NET_WM_BLUR_BEHIND_REGION";

/// It ends when this goes, which has to be before the window does.
pub enum Blur {
    Effect(ExtBackgroundEffectSurfaceV1, Connection),
    /// KDE's own protocol, which the window library knows.
    Older(Arc<Window>),
    Property(u32),
}

impl Drop for Blur {
    fn drop(&mut self) {
        match self {
            Self::Effect(effect, connection) => {
                effect.destroy();
                let _ = connection.flush();
            }
            Self::Older(window) => window.set_blur(false),
            Self::Property(window) => drop(mark(*window, false)),
        }
    }
}

/// Asks for it. It shows with the next picture of the window. None if the desktop says that it
/// does not blur, as KDE does while the person has its effect turned off.
pub fn blur(window: &Arc<Window>) -> Option<Blur> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Wayland(_) => effect(window).unwrap_or_else(|| {
            window.set_blur(true);
            Some(Blur::Older(window.clone()))
        }),
        RawWindowHandle::Xlib(handle) => mark(handle.window as u32, true),
        RawWindowHandle::Xcb(handle) => mark(handle.window.get(), true),
        _ => None,
    }
}

/// An empty list of places stands for all of the window.
fn mark(window: u32, on: bool) -> Option<Blur> {
    let (connection, _) = x11rb::connect(None).ok()?;
    let property = connection.intern_atom(false, PROPERTY).ok()?.reply().ok()?.atom;
    if on {
        connection.change_property32(PropMode::REPLACE, window, property, AtomEnum::CARDINAL, &[]).ok()?.check().ok()?;
    } else {
        connection.delete_property(window, property).ok()?.check().ok()?;
    }
    connection.flush().ok()?;
    on.then_some(Blur::Property(window))
}

/// Whether the desktop says that it can.
#[derive(Default)]
struct Can(bool);

impl Dispatch<WlRegistry, GlobalListContents> for Can {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for Can {
    fn event(state: &mut Self, _: &ExtBackgroundEffectManagerV1, event: ext_background_effect_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let ext_background_effect_manager_v1::Event::Capabilities { flags } = event {
            state.0 = u32::from(flags) & u32::from(ext_background_effect_manager_v1::Capability::Blur) != 0;
        }
    }
}

delegate_noop!(Can: WlCompositor);
delegate_noop!(Can: WlRegion);
delegate_noop!(Can: ExtBackgroundEffectSurfaceV1);

/// None if the desktop does not know the common protocol, and within that none if it knows it
/// and does not blur.
fn effect(window: &Window) -> Option<Option<Blur>> {
    let connection = foreign::connection(window)?;
    let (globals, mut queue) = registry_queue_init::<Can>(&connection).ok()?;
    let handle = queue.handle();
    let manager: ExtBackgroundEffectManagerV1 = globals.bind(&handle, 1..=1, ()).ok()?;
    let compositor: WlCompositor = globals.bind(&handle, 1..=6, ()).ok()?;
    let mut can = Can::default();
    queue.roundtrip(&mut can).ok()?;
    let surface = foreign::surface(window, &connection)?;
    let effect = can.0.then(|| {
        let effect = manager.get_background_effect(&surface, &handle, ());
        // The desktop cuts it to the size that the window has at the time.
        let all = compositor.create_region(&handle, ());
        all.add(0, 0, i32::MAX, i32::MAX);
        effect.set_blur_region(Some(&all));
        all.destroy();
        effect
    });
    manager.destroy();
    connection.flush().ok()?;
    Some(effect.map(|effect| Blur::Effect(effect, connection)))
}
