//! What the window library has of Wayland, lent to those who ask the desktop for more than it can.

use std::marker::PhantomData;
use std::ops::Deref;
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use winit::raw_window_handle::{DisplayHandle, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowHandle};
use winit::window::Window;

/// The connection of the window library, for no longer than its display is borrowed.
struct Lent<'a>(Connection, PhantomData<DisplayHandle<'a>>);

impl<'a> Lent<'a> {
    /// `None` where the window system is another.
    fn of(display: &'a impl HasDisplayHandle) -> Option<Self> {
        let RawDisplayHandle::Wayland(display) = display.display_handle().ok()?.as_raw() else { return None };
        // SAFETY: the display is there for as long as it is borrowed, and this goes before.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        Some(Self(Connection::from_backend(backend), PhantomData))
    }
}

/// The connection of the window library, to be kept. That holds only because `main` never lets
/// the event loop go, which owns the display.
pub fn connection(display: &impl HasDisplayHandle) -> Option<Connection> {
    Lent::of(display).map(|lent| lent.0)
}

/// The surface of a window, for no longer than that is borrowed.
pub struct Surface<'a>(WlSurface, PhantomData<WindowHandle<'a>>);

impl Deref for Surface<'_> {
    type Target = WlSurface;

    fn deref(&self) -> &WlSurface {
        &self.0
    }
}

/// `connection` has to be that of the window library, or there is none.
pub fn surface<'a>(window: &'a Window, connection: &Connection) -> Option<Surface<'a>> {
    let RawWindowHandle::Wayland(surface) = window.window_handle().ok()?.as_raw() else { return None };
    // SAFETY: the surface is that of the window, which is borrowed for as long as this is there.
    let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()) }.ok()?;
    Some(Surface(WlSurface::from_id(connection, id).ok()?, PhantomData))
}

/// Hears no events.
struct Nothing;

impl Dispatch<WlRegistry, GlobalListContents> for Nothing {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl<I: Proxy> Dispatch<I, ()> for Nothing {
    fn event(_: &mut Self, _: &I, _: I::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

/// Asks one thing for a window, of a part of the desktop that answers nothing. `None` where the
/// desktop lacks that part.
pub fn ask<I: Proxy + 'static>(window: &Window, ask: impl FnOnce(I, &WlSurface)) -> Option<()> {
    let Lent(connection, _) = &Lent::of(window)?;
    let (globals, queue) = registry_queue_init::<Nothing>(connection).ok()?;
    let part = globals.bind(&queue.handle(), 1..=1, ()).ok()?;
    ask(part, &*surface(window, connection)?);
    connection.flush().ok()
}
