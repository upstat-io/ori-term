//! Where a window can go that drops down. Wayland places windows as it likes, and KDE has a
//! way to be told. Elsewhere rules of the desktop can place it, by a name of its own.

use super::{bus, foreign};
use crate::system::Area;
use std::io::{BufReader, Write};
use std::time::Duration;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1;
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::{self, ZxdgOutputV1};
use wayland_protocols_plasma::plasma_shell::client::org_kde_plasma_shell::OrgKdePlasmaShell;
use wayland_protocols_plasma::plasma_shell::client::org_kde_plasma_surface::{self, OrgKdePlasmaSurface};
use winit::event_loop::ActiveEventLoop;
use winit::platform::startup_notify::WindowAttributesExtStartupNotify;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};
use winit::window::{ActivationToken, Window, WindowAttributes, WindowLevel};

/// What rules of a desktop know the window by.
const NAME: &str = "ori-term-dropdown";
/// The longest that showing it waits for the desktop to say which screen the person is at.
const ANSWER: Duration = Duration::from_millis(100);

/// The screens, in logical pixels.
#[derive(Default)]
struct Screens(Vec<Area>);

impl Dispatch<WlRegistry, GlobalListContents> for Screens {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlOutput, usize> for Screens {
    fn event(state: &mut Self, _: &WlOutput, event: wl_output::Event, at: &usize, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Name { name } = event {
            state.0[*at].name = name;
        }
    }
}

impl Dispatch<ZxdgOutputV1, usize> for Screens {
    fn event(state: &mut Self, _: &ZxdgOutputV1, event: zxdg_output_v1::Event, at: &usize, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => state.0[*at].corner = (x.into(), y.into()),
            zxdg_output_v1::Event::LogicalSize { width, height } => state.0[*at].size = (width.into(), height.into()),
            _ => {}
        }
    }
}

delegate_noop!(Screens: ignore ZxdgOutputManagerV1);
delegate_noop!(Screens: ignore OrgKdePlasmaShell);

impl Dispatch<OrgKdePlasmaSurface, ()> for Screens {
    fn event(_: &mut Self, _: &OrgKdePlasmaSurface, _: org_kde_plasma_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

/// The connection of the window library, if this is Wayland.
fn connect(display: &impl HasDisplayHandle) -> Option<(Connection, GlobalList, EventQueue<Screens>)> {
    let connection = foreign::connection(display)?;
    let (globals, queue) = registry_queue_init(&connection).ok()?;
    Some((connection, globals, queue))
}

fn screens(display: &impl HasDisplayHandle) -> Option<Vec<Area>> {
    let (_connection, globals, mut queue) = connect(display)?;
    let handle = queue.handle();
    let manager: ZxdgOutputManagerV1 = globals.bind(&handle, 1..=3, ()).ok()?;
    let listed = globals.contents().clone_list();
    let outputs = listed.iter().filter(|g| g.interface == WlOutput::interface().name && g.version >= 4);
    let mut found = Screens::default();
    let bound: Vec<_> = outputs.map(|global| {
        let at = found.0.len();
        found.0.push(Area { name: String::new(), corner: (0.0, 0.0), size: (0.0, 0.0), logical: true });
        let output: WlOutput = globals.registry().bind(global.name, 4, &handle, at);
        (manager.get_xdg_output(&output, &handle, at), output)
    }).collect();
    let answered = queue.roundtrip(&mut found);
    for (more, output) in bound {
        more.destroy();
        output.release();
    }
    manager.destroy();
    answered.ok()?;
    found.0.retain(|a| a.size.0 > 0.0 && a.size.1 > 0.0);
    Some(found.0)
}

/// The name of the screen that the person is at, which KDE tells.
fn active() -> Option<String> {
    let stream = bus::connect().ok()?;
    stream.set_read_timeout(Some(ANSWER)).ok()?;
    let mut out = stream.try_clone().ok()?;
    let mut stream = BufReader::with_capacity(1024, stream);
    bus::greet(&mut stream, &mut out).ok()?;
    let ask = bus::call(2, false, ["org.kde.KWin", "/KWin", "org.kde.KWin", "activeOutputName"], "", &bus::Body::default());
    out.write_all(&[bus::message("Hello", &[]), ask].concat()).ok()?;
    loop {
        match bus::read(&mut stream).ok()? {
            bus::Heard::Answer { to: 2, body } => return bus::text(&body),
            bus::Heard::Refusal { to: 2 } => return None,
            _ => {}
        }
    }
}

/// The screen that is meant by a name, by `first` or by `pointer`.
pub fn area(event_loop: &ActiveEventLoop, wanted: &str) -> Option<Area> {
    let Some(screens) = screens(event_loop) else { return crate::system::pointed(event_loop, wanted, super::free) };
    let named = |name: &str| screens.iter().find(|a| a.name == name);
    let found = named(wanted).or_else(|| if wanted == "first" { None } else { named(&active()?) });
    let first = || screens.iter().min_by(|a, b| a.corner.0.hypot(a.corner.1).total_cmp(&b.corner.0.hypot(b.corner.1)));
    found.or_else(first).cloned()
}

pub fn dropping(attributes: WindowAttributes, token: Option<String>) -> WindowAttributes {
    use winit::platform::wayland::WindowAttributesExtWayland;
    use winit::platform::x11::{WindowAttributesExtX11, WindowType};
    let attributes = WindowAttributesExtWayland::with_name(attributes, NAME, NAME).with_window_level(WindowLevel::AlwaysOnTop);
    // The kind that lists of windows leave out.
    let attributes = attributes.with_x11_window_type(vec![WindowType::Utility, WindowType::Normal]);
    match token {
        Some(token) => attributes.with_activation_token(ActivationToken::from_raw(token)),
        None => attributes,
    }
}

/// What KDE knows of the window beyond any other. It has to go before the window does.
pub struct Hung {
    surface: OrgKdePlasmaSurface,
    connection: Connection,
}

impl Drop for Hung {
    fn drop(&mut self) {
        self.surface.destroy();
        let _ = self.connection.flush();
    }
}

/// Has the window begin at a place, and be in no list of windows.
pub fn hung(window: &Window, (x, y): (f64, f64)) -> Option<Hung> {
    let (connection, globals, queue) = connect(window)?;
    let shell: OrgKdePlasmaShell = globals.bind(&queue.handle(), 5..=8, ()).ok()?;
    let surface = shell.get_surface(&*foreign::surface(window, &connection)?, &queue.handle(), ());
    surface.set_position(x as i32, y as i32);
    surface.set_skip_taskbar(1);
    surface.set_skip_switcher(1);
    connection.flush().ok()?;
    Some(Hung { surface, connection })
}

/// Brings a window forward. False where the system leaves that to the person.
pub fn raise(window: &Window, token: Option<String>) -> bool {
    if super::bring(window, token) {
        return true;
    }
    let free = !matches!(window.window_handle().map(|h| h.as_raw()), Ok(RawWindowHandle::Wayland(_)));
    if free {
        window.focus_window();
    }
    free
}
