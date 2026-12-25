//! What a program gives away, as a drag of the desktop on Wayland.
//!
//! Each has a queue and a thread of its own, for a target may read long after it fell, and
//! tabs can be dragged and files dropped meanwhile.

use crate::giving::{Giving, Hears};
use ori_vt::terminal::drags::Tell;
use ori_vt::picture::Pixels;
use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use wayland_client::protocol::wl_buffer::{self, WlBuffer};
use wayland_client::protocol::wl_callback::WlCallback;
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_source::{self, WlDataSource};
use wayland_client::protocol::wl_shm::{Format, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};

/// Letting go of it ends the drag, wherever it is.
pub struct Gift {
    /// The number of the picture to show.
    shown: Arc<AtomicU32>,
    /// Until it falls.
    flies: Arc<AtomicBool>,
    source: WlDataSource,
    connection: Connection,
    handle: QueueHandle<Course>,
    over: Arc<AtomicBool>,
}

/// What a drag and the picture at the pointer are made with.
pub struct Desk {
    pub connection: Connection,
    pub data: WlDataDeviceManager,
    pub device: WlDataDevice,
    pub compositor: WlCompositor,
    pub memory: WlShm,
}

/// The picture at the pointer.
struct Icon {
    surface: WlSurface,
    memory: WlShm,
    /// How many pixels of it go into one of the desktop's, each way.
    scale: u32,
}

impl Icon {
    fn show(&self, picture: Option<Pixels>, handle: &QueueHandle<Course>) -> std::io::Result<()> {
        let Some(picture) = picture else {
            self.surface.attach(None, 0, 0);
            self.surface.commit();
            return Ok(());
        };
        // The desktop wants whole pixels of its own.
        let (width, height) = (picture.width.next_multiple_of(self.scale), picture.height.next_multiple_of(self.scale));
        let mut bytes = vec![0; (width * height * 4) as usize];
        for (from, to) in picture.data.chunks_exact(picture.width as usize * 4).zip(bytes.chunks_exact_mut(width as usize * 4)) {
            for (from, to) in from.chunks_exact(4).zip(to.chunks_exact_mut(4)) {
                let part = |c: u8| (c as u32 * from[3] as u32 / 255) as u8;
                to.copy_from_slice(&u32::from_be_bytes([from[3], part(from[0]), part(from[1]), part(from[2])]).to_le_bytes());
            }
        }
        let mut file = File::from(rustix::fs::memfd_create("drag", rustix::fs::MemfdFlags::CLOEXEC)?);
        file.write_all(&bytes)?;
        let pool = self.memory.create_pool(file.as_fd(), bytes.len() as i32, handle, ());
        let buffer = pool.create_buffer(0, width as i32, height as i32, width as i32 * 4, Format::Argb8888, handle, ());
        pool.destroy();
        self.surface.set_buffer_scale(self.scale as i32);
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, width as i32, height as i32);
        self.surface.commit();
        Ok(())
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        self.surface.destroy();
    }
}

/// How far it has come.
struct Course {
    giving: Arc<Giving>,
    kinds: Vec<String>,
    hears: Hears,
    /// What the target would do now, or did once it has said that it is through.
    does: u32,
    flies: Arc<AtomicBool>,
    over: Arc<AtomicBool>,
}

fn number(action: DndAction) -> u32 {
    if action.contains(DndAction::Move) {
        2
    } else {
        action.contains(DndAction::Copy) as u32
    }
}

impl Gift {
    /// `press` is the serial of the button that is held in `from`, and `scale` how many pixels
    /// of a picture go into one of the desktop's, each way.
    pub fn begin(desk: &Desk, from: &WlSurface, press: u32, scale: u32, giving: Arc<Giving>, hears: Hears) -> std::io::Result<Self> {
        let mut queue = desk.connection.new_event_queue::<Course>();
        let handle = queue.handle();
        let (kinds, copies, moves) = giving.offer();
        if !kinds.iter().any(|k| giving.hands(k)) {
            return Err(std::io::Error::other("files of another computer cannot be dragged yet"));
        }
        let source = desk.data.create_data_source(&handle, ());
        kinds.iter().filter(|k| giving.hands(k)).for_each(|k| source.offer(k.clone()));
        let mut actions = DndAction::empty();
        actions.set(DndAction::Copy, copies || !moves);
        actions.set(DndAction::Move, moves);
        source.set_actions(actions);
        let over = Arc::new(AtomicBool::new(false));
        let flies = Arc::new(AtomicBool::new(true));
        let mut course = Course { giving, kinds, hears, does: 0, flies: flies.clone(), over: over.clone() };
        let shown = Arc::new(AtomicU32::new(0));
        let icon = Icon { surface: desk.compositor.create_surface(&handle, ()), memory: desk.memory.clone(), scale: scale.max(1) };
        let surface = icon.surface.clone();
        let (wanted, own, line) = (shown.clone(), handle.clone(), desk.connection.clone());
        let run = move || {
            let mut last = None;
            while !course.over.load(Ordering::Relaxed) {
                let number = wanted.load(Ordering::Relaxed);
                if last.replace(number) != Some(number) {
                    if let Err(error) = icon.show(course.giving.picture(number), &own) {
                        eprintln!("ori-term: the picture of a drag: {error}");
                    }
                    let _ = line.flush();
                }
                if queue.blocking_dispatch(&mut course).is_err() {
                    course.ends(Tell::Cancelled);
                }
            }
        };
        let gift = Self { shown, flies, source, connection: desk.connection.clone(), handle, over };
        // Until it is the picture of a drag, nothing may be in it.
        desk.device.start_drag(Some(&gift.source), from, Some(&surface), press);
        std::thread::Builder::new().name("gift".into()).stack_size(256 << 10).spawn(run)?;
        let _ = desk.connection.flush();
        Ok(gift)
    }

    /// Has another picture hang at the pointer, or none if there is no such.
    pub fn shows(&self, number: u32) {
        self.shown.store(number, Ordering::Relaxed);
        self.wake();
    }

    /// The answer to this wakes the thread, which nobody waits for.
    fn wake(&self) {
        self.connection.display().sync(&self.handle, ());
        let _ = self.connection.flush();
    }

    /// Becomes false once it has fallen or is over.
    pub fn flies(&self) -> Arc<AtomicBool> {
        self.flies.clone()
    }
}

impl Drop for Gift {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
        self.flies.store(false, Ordering::Relaxed);
        self.source.destroy();
        self.wake();
    }
}

impl Course {
    fn ends(&mut self, how: Tell<'static>) {
        self.flies.store(false, Ordering::Relaxed);
        if !self.over.swap(true, Ordering::Relaxed) {
            (self.hears)(how);
        }
    }

    fn place(&self, kind: &str) -> Option<u32> {
        let kind = Some(kind).filter(|k| self.giving.hands(k))?;
        self.kinds.iter().position(|k| k == kind).map(|at| at as u32)
    }
}

impl Dispatch<WlDataSource, ()> for Course {
    fn event(course: &mut Self, _: &WlDataSource, event: wl_data_source::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        if course.over.load(Ordering::Relaxed) {
            return;
        }
        match event {
            wl_data_source::Event::Target { mime_type } => {
                if let Some(kind) = mime_type.and_then(|k| course.place(&k)) {
                    (course.hears)(Tell::Accepted(kind));
                }
            }
            wl_data_source::Event::Action { dnd_action } => {
                let does = if let WEnum::Value(action) = dnd_action { number(action) } else { 0 };
                if std::mem::replace(&mut course.does, does) != does {
                    (course.hears)(Tell::Would(does));
                }
            }
            wl_data_source::Event::Send { mime_type, fd } => {
                // Without this the pipe closes, and the target sees that nothing comes.
                if let Some(kind) = course.place(&mime_type) {
                    course.giving.give(kind, Box::new(File::from(fd)));
                }
            }
            wl_data_source::Event::DndDropPerformed => {
                course.flies.store(false, Ordering::Relaxed);
                (course.hears)(Tell::Dropped);
            }
            // Comes only when the target has said that it is through.
            wl_data_source::Event::DndFinished => course.ends(Tell::Done(Some(course.does).filter(|d| *d > 0))),
            wl_data_source::Event::Cancelled => course.ends(Tell::Cancelled),
            _ => {}
        }
    }
}

impl Dispatch<WlBuffer, ()> for Course {
    fn event(_: &mut Self, buffer: &WlBuffer, event: wl_buffer::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
        }
    }
}

delegate_noop!(Course: ignore WlCallback);
delegate_noop!(Course: ignore WlSurface);
delegate_noop!(Course: WlShmPool);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_target_does_has_the_numbers_of_the_protocol() {
        assert_eq!([DndAction::empty(), DndAction::Copy, DndAction::Move, DndAction::Ask].map(number), [0, 1, 2, 0]);
    }
}
