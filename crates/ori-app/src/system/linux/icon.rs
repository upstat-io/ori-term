//! The icon that the program carries. A desktop finds the installed one by the name of the app,
//! and has none for a program that was only copied somewhere.

use super::foreign;
use crate::app::Signal;
use crate::system::bare;
use ori_mux::WindowId;
use ori_render::quad::Rgba;
use ori_vt::picture;
use std::cell::Cell;
use std::fs::File;
use std::io::Write;
use std::ops::Deref;
use std::os::fd::AsFd;
use wayland_backend::client::ObjectId;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_shm::{Format, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;
use wayland_protocols::xdg::toplevel_icon::v1::client::xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1;
use wayland_protocols::xdg::toplevel_icon::v1::client::xdg_toplevel_icon_v1::XdgToplevelIconV1;
use winit::event_loop::EventLoopProxy;
use winit::platform::wayland::WindowExtWayland;
use winit::window::{Icon, Window};

/// Holds a PNG for each size.
const FILE: &[u8] = include_bytes!("../../../../../assets/icon/ori-term.ico");
/// X11 gets one size, from which the desktop makes the others.
const ON_X11: u32 = 64;
const LARGEST: u32 = 256;

/// The icon is given after this picture of a window. The first shows the window and the next what
/// the program in it says, and neither waits for the desktop and the unpacking.
const FOLLOWS: u8 = 2;

/// What a window has from the system besides its handle.
pub struct Native {
    all: bare::Native,
    /// How many pictures it had, up to the one with the icon.
    drawn: Cell<u8>,
}

impl Native {
    pub fn new(window: &Window, id: WindowId, proxy: &EventLoopProxy<Signal>, ground: Rgba) -> Self {
        Self { all: bare::Native::new(window, id, proxy, ground), drawn: Cell::new(0) }
    }

    pub fn was_drawn(&self, window: &Window) {
        if self.drawn.get() == FOLLOWS {
            return;
        }
        self.drawn.set(self.drawn.get() + 1);
        if self.drawn.get() < FOLLOWS {
        } else if window.xdg_toplevel().is_some() {
            give(window);
        } else {
            window.set_window_icon(own());
        }
    }
}

impl Deref for Native {
    type Target = bare::Native;

    fn deref(&self) -> &bare::Native {
        &self.all
    }
}

/// The files in it, each with its side in pixels.
fn files() -> impl Iterator<Item = (u32, &'static [u8])> {
    let count = u16::from_le_bytes([FILE[4], FILE[5]]);
    FILE[6..].as_chunks::<16>().0.iter().take(count.into()).filter_map(|entry| {
        let number = |at: usize| u32::from_le_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]]) as usize;
        // One byte has no room for the largest side, which is written as 0.
        let side = if entry[0] == 0 { LARGEST } else { entry[0].into() };
        Some((side, FILE.get(number(12)..)?.get(..number(8))?))
    })
}

/// For X11, where the window library passes it on.
fn own() -> Option<Icon> {
    let (side, file) = files().find(|(side, _)| *side == ON_X11)?;
    Icon::from_rgba(picture::small(file, side).ok()?.data, side, side).ok()
}

/// Makes them what shared memory has on Wayland, where they are: a copy would stay in the memory
/// of the app for good.
fn to_argb(data: &mut [u8]) {
    for pixel in data.as_chunks_mut::<4>().0 {
        let [red, green, blue, alpha] = *pixel;
        let part = |c: u8| (c as u32 * alpha as u32 / 255) as u8;
        *pixel = u32::from_be_bytes([alpha, part(red), part(green), part(blue)]).to_le_bytes();
    }
}

struct Nothing;

impl Dispatch<WlRegistry, GlobalListContents> for Nothing {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(Nothing: ignore WlShm);
delegate_noop!(Nothing: ignore WlBuffer);
delegate_noop!(Nothing: ignore XdgToplevelIconManagerV1);
delegate_noop!(Nothing: WlShmPool);
delegate_noop!(Nothing: XdgToplevelIconV1);

/// Gives it to a window on Wayland. It shows with the next picture of the window. `None` where
/// the desktop takes no icons from programs.
fn give(window: &Window) -> Option<()> {
    let toplevel = window.xdg_toplevel()?;
    let connection = foreign::connection(window)?;
    // SAFETY: the pointer is that of a window that is borrowed here.
    let id = unsafe { ObjectId::from_ptr(XdgToplevel::interface(), toplevel.as_ptr().cast()) }.ok()?;
    let toplevel = XdgToplevel::from_id(&connection, id).ok()?;
    let (globals, queue) = registry_queue_init::<Nothing>(&connection).ok()?;
    let handle = queue.handle();
    let manager: XdgToplevelIconManagerV1 = globals.bind(&handle, 1..=1, ()).ok()?;
    let memory: WlShm = globals.bind(&handle, 1..=1, ()).ok()?;

    let mut shared = File::from(rustix::fs::memfd_create("icon", rustix::fs::MemfdFlags::CLOEXEC).ok()?);
    let mut sides = Vec::new();
    // One after the other, so that no more than one is held.
    for (side, file) in files() {
        let mut picture = picture::small(file, side).ok()?;
        to_argb(&mut picture.data);
        shared.write_all(&picture.data).ok()?;
        sides.push(side as i32);
    }

    let icon = manager.create_icon(&handle, ());
    // One that is installed comes first: the person's set of icons may have its own.
    icon.set_name("ori-term".into());
    let pool = memory.create_pool(shared.as_fd(), sides.iter().map(|side| side * side * 4).sum(), &handle, ());
    let mut at = 0;
    let mut buffers = Vec::with_capacity(sides.len());
    for side in sides {
        let buffer = pool.create_buffer(at, side, side, side * 4, Format::Argb8888, &handle, ());
        icon.add_buffer(&buffer, 1);
        buffers.push(buffer);
        at += side * side * 4;
    }
    pool.destroy();
    manager.set_icon(&toplevel, Some(&icon));
    // The icon has to go before what it is made of.
    icon.destroy();
    buffers.iter().for_each(WlBuffer::destroy);
    manager.destroy();
    connection.flush().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_size_in_the_file_is_a_picture_of_that_size() {
        let sides: Vec<_> = files().map(|(side, file)| (side, picture::small(file, side).map(|p| (p.width, p.height)).unwrap())).collect();
        assert!(sides.iter().all(|&(side, real)| real == (side, side)), "{sides:?}");
        assert!([16, 32, 48, ON_X11, LARGEST].iter().all(|side| sides.iter().any(|(s, _)| s == side)), "{sides:?}");
        assert!(own().is_some());
    }

    #[test]
    fn colours_are_in_the_order_of_the_desktop_and_thinned_by_their_opacity() {
        let mut data = [1, 2, 3, 255, 200, 100, 50, 0];
        to_argb(&mut data);
        assert_eq!(data, [3, 2, 1, 255, 0, 0, 0, 0]);
    }
}
