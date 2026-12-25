//! A window that hangs on the pointer while a tab or pane is dragged, and news
//! of which window the pointer is over. On Wayland only the compositor knows
//! both, and tells them only during a drag of its own kind.
//!
//! The window library shares its connection but not its events, so this listens
//! on a queue of its own: to presses, and to the drag itself, on a thread that
//! lives as long as the drag. Another program comes before our windows only with a
//! token that names the press it was asked for with, which the library leaves out.

use super::foreign;
use super::gift::{Desk, Gift};
use crate::app::Signal;
use crate::giving::{Giving, Hears};
use crate::system::{Carry, Files, News};
use std::sync::Arc;
use std::io::Read;
use std::os::fd::AsFd;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::JoinHandle;
use wayland_backend::client::ObjectId;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_callback::WlCallback;
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_data_source::{self, WlDataSource};
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_pointer::{self, WlPointer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::protocol::wl_shm::WlShm;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{self, XdgActivationTokenV1};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;
use wayland_protocols::xdg::toplevel_drag::v1::client::xdg_toplevel_drag_manager_v1::XdgToplevelDragManagerV1;
use wayland_protocols::xdg::toplevel_drag::v1::client::xdg_toplevel_drag_v1::XdgToplevelDragV1;
use winit::event_loop::EventLoopProxy;
use winit::platform::wayland::WindowExtWayland;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// Only our own windows know what to do with it.
const KIND: &str = "application/x-ori-term-part";

/// What is taken of other programs, the best first.
const TAKEN: [&str; 5] = [LIST, "text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT"];
const LIST: &str = "text/uri-list";
/// More than that is no list of files, nor text that anybody means to type.
const MOST: u64 = 4 << 20;

/// Tells windows apart. Nothing is ever read through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceId(usize);

impl SurfaceId {
    pub fn of(window: &Window) -> Option<Self> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Wayland(handle) => Some(Self(handle.surface.as_ptr() as usize)),
            _ => None,
        }
    }
}

struct State {
    proxy: EventLoopProxy<Signal>,
    /// The serial of a press that is still held, or 0.
    press: Arc<AtomicU32>,
    /// The serial of the last press of a button or a key, or 0.
    last: u32,
    token: Option<String>,
    device: WlDataDevice,
    offer: Option<WlDataOffer>,
    /// What the newest offer can be had as.
    kinds: Vec<String>,
    /// What it is taken as, if another program made it.
    taken: Option<&'static str>,
    /// Whether something of another program is over a window.
    foreign: Arc<AtomicBool>,
    connection: Connection,
    over: Option<SurfaceId>,
    dropped: bool,
    ended: bool,
}

impl State {
    fn tell(&self, news: Carry) {
        // The loop is gone only when the app is ending.
        let _ = self.proxy.send_event(Signal::System(News::Carry(news)));
    }

    fn say(&self, news: Files) {
        let _ = self.proxy.send_event(Signal::System(News::Files(news)));
    }

    fn moved(&self, x: f64, y: f64) {
        match self.over {
            Some(over) if self.taken.is_some() => self.say(Files::Hang(over, x, y, self.taken == Some(LIST))),
            Some(over) if !self.foreign.load(Ordering::Relaxed) => self.tell(Carry::Over(over, x, y)),
            _ => {}
        }
    }

    /// Reads what fell. The program it comes from may be slow with it or never end, so
    /// nothing else waits for that.
    fn fetch(&self, offer: WlDataOffer, kind: &'static str) {
        let (proxy, connection) = (self.proxy.clone(), self.connection.clone());
        let read = move || {
            let mut bytes = Vec::new();
            let result = std::io::pipe().and_then(|(from, to)| {
                offer.receive(kind.into(), to.as_fd());
                connection.flush().map_err(std::io::Error::other)?;
                drop(to);
                from.take(MOST).read_to_end(&mut bytes)
            });
            if result.is_ok() {
                offer.finish();
            }
            offer.destroy();
            let _ = connection.flush();
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let news = match result {
                Ok(_) if kind == LIST => Files::List(text),
                Ok(_) => Files::Text(text),
                Err(_) => Files::Away,
            };
            let _ = proxy.send_event(Signal::System(News::Files(news)));
        };
        if let Err(error) = std::thread::Builder::new().name("dropped".into()).stack_size(1 << 17).spawn(read) {
            eprintln!("ori-term: Could not read the content dragged onto the window: {error}");
        }
    }
}

/// Hears of what other programs drag.
struct Heeding {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<(EventQueue<State>, State)>,
}

struct Running {
    source: WlDataSource,
    drag: XdgToplevelDragV1,
    attached: Option<XdgToplevel>,
    thread: JoinHandle<(EventQueue<State>, State)>,
}

pub struct TearOff {
    proxy: EventLoopProxy<Signal>,
    connection: Connection,
    handle: QueueHandle<State>,
    /// With the thread while a drag goes on.
    idle: Option<(EventQueue<State>, State)>,
    running: Option<Running>,
    heeding: Option<Heeding>,
    foreign: Arc<AtomicBool>,
    /// Whether something out of a pane is on its way, which may come to a window of ours.
    flies: Arc<AtomicBool>,
    press: Arc<AtomicU32>,
    seat: WlSeat,
    pointer: Option<WlPointer>,
    /// Only while a press of a key may open something.
    keyboard: Option<WlKeyboard>,
    /// Not every desktop has it.
    activation: Option<XdgActivationV1>,
    data: WlDataDeviceManager,
    desk: Desk,
    /// Not every desktop has it. Without, tabs are not carried, and files still fall.
    drags: Option<XdgToplevelDragManagerV1>,
    device: WlDataDevice,
}

impl TearOff {
    /// `None` where the window system has no such thing.
    pub fn new(display: &impl HasDisplayHandle, proxy: EventLoopProxy<Signal>) -> Option<Self> {
        let connection = foreign::connection(display)?;
        let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
        let handle = queue.handle();
        let drags = globals.bind(&handle, 1..=1, ()).ok();
        let activation = globals.bind(&handle, 1..=1, ()).ok();
        let seat: WlSeat = globals.bind(&handle, 1..=5, ()).ok()?;
        let data: WlDataDeviceManager = globals.bind(&handle, 3..=3, ()).ok()?;
        let device = data.get_data_device(&seat, &handle, ());
        let desk = Desk { connection: connection.clone(), data: data.clone(), device: device.clone(), compositor: globals.bind(&handle, 4..=4, ()).ok()?, memory: globals.bind(&handle, 1..=1, ()).ok()? };
        let press = Arc::new(AtomicU32::new(0));
        let foreign = Arc::new(AtomicBool::new(false));
        let state = State { proxy: proxy.clone(), press: press.clone(), last: 0, token: None, device: device.clone(), offer: None, kinds: Vec::new(), taken: None, foreign: foreign.clone(), connection: connection.clone(), over: None, dropped: false, ended: false };
        Some(Self { proxy, connection, handle, idle: Some((queue, state)), running: None, heeding: None, foreign, flies: Arc::default(), press, seat, pointer: None, keyboard: None, activation, data, desk, drags, device })
    }

    /// Listens for presses, from the first call on and everywhere: a hand that comes to
    /// a tab and presses at once is faster than the compositor hears of a new listener,
    /// and the tab would not come along. What has arrived is taken in each time, so
    /// that it does not pile up.
    pub fn listen(&mut self) {
        self.heed(false);
        if self.running.is_some() {
            return;
        }
        if self.pointer.is_none() {
            self.pointer = Some(self.seat.get_pointer(&self.handle, ()));
            let _ = self.connection.flush();
        }
        self.catch_up();
    }

    /// Waits for what other programs drag, or no longer. It goes on while something is over
    /// a window, which can get the keyboard meanwhile.
    pub fn heed(&mut self, wanted: bool) {
        let wanted = wanted || self.flies.load(Ordering::Relaxed);
        if wanted && let Some((mut queue, mut state)) = self.idle.take_if(|_| self.running.is_none()) {
            let stop = Arc::new(AtomicBool::new(false));
            let stopped = stop.clone();
            let run = move || {
                while !stopped.load(Ordering::Relaxed) && queue.blocking_dispatch(&mut state).is_ok() {}
                (queue, state)
            };
            match std::thread::Builder::new().name("drops".into()).stack_size(1 << 17).spawn(run) {
                Ok(thread) => self.heeding = Some(Heeding { stop, thread }),
                Err(error) => eprintln!("ori-term: listening for dropped files: {error}"),
            }
        } else if !wanted && let Some(heeding) = self.heeding.take_if(|_| !self.foreign.load(Ordering::Relaxed)) {
            heeding.stop.store(true, Ordering::Relaxed);
            // The answer to this wakes it.
            self.connection.display().sync(&self.handle, ());
            let _ = self.connection.flush();
            self.idle = heeding.thread.join().ok();
        }
    }

    /// Listens for keys as well, or no longer.
    pub fn heed_keys(&mut self, wanted: bool) {
        if wanted == self.keyboard.is_some() {
            return;
        }
        // Before it is let go, as what is still waiting would go with it.
        self.catch_up();
        if wanted {
            self.keyboard = Some(self.seat.get_keyboard(&self.handle, ()));
        } else if let Some(keyboard) = self.keyboard.take() {
            keyboard.release();
        }
        let _ = self.connection.flush();
    }

    /// What lets another program come before this window because of the last press.
    pub fn token(&mut self, window: &Window) -> Option<String> {
        self.heed(false);
        self.catch_up();
        let activation = self.activation.clone()?;
        let surface = foreign::surface(window, &self.connection)?;
        let (queue, state) = self.idle.as_mut().filter(|(_, state)| state.last != 0)?;
        let token = activation.get_activation_token(&self.handle, ());
        token.set_serial(state.last, &self.seat);
        token.set_surface(&surface);
        token.commit();
        // The answer to the token comes before the one to this.
        let result = queue.roundtrip(state);
        token.destroy();
        state.token.take().filter(|_| result.is_ok())
    }

    /// Takes in what has arrived. The window library reads for both.
    fn catch_up(&mut self) {
        if let Some((queue, state)) = &mut self.idle {
            let _ = queue.dispatch_pending(state);
        }
    }

    /// Starts a drag from a window in which a button is held. Without one, or
    /// while another goes on, it says no.
    pub fn begin(&mut self, from: &Window) -> bool {
        self.heed(false);
        self.catch_up();
        let Some(drags) = self.drags.clone() else { return false };
        let serial = self.press.swap(0, Ordering::Relaxed);
        let Some(origin) = foreign::surface(from, &self.connection).filter(|_| serial != 0) else { return false };
        let Some((mut queue, mut state)) = self.idle.take() else { return false };
        (state.offer, state.over, state.dropped, state.ended) = (None, None, false, false);
        let source = self.data.create_data_source(&self.handle, ());
        source.offer(KIND.into());
        source.set_actions(DndAction::Move);
        let drag = drags.get_xdg_toplevel_drag(&source, &self.handle, ());
        self.device.start_drag(Some(&source), &origin, None, serial);
        let _ = self.connection.flush();
        let run = move || {
            while !state.ended {
                if queue.blocking_dispatch(&mut state).is_err() {
                    state.tell(Carry::Cancelled);
                    break;
                }
            }
            state.tell(Carry::Ended);
            (queue, state)
        };
        match std::thread::Builder::new().name("drag".into()).spawn(run) {
            Ok(thread) => self.running = Some(Running { source, drag, attached: None, thread }),
            Err(error) => eprintln!("ori-term: following a drag: {error}"),
        }
        self.running.is_some()
    }

    /// Has the desktop carry what a program gives away, from a window in which a button is held.
    pub fn give(&mut self, from: &Window, giving: Arc<Giving>, hears: Hears) -> Option<super::Gift> {
        self.heed(false);
        self.catch_up();
        let serial = self.press.swap(0, Ordering::Relaxed);
        let origin = foreign::surface(from, &self.connection).filter(|_| serial != 0)?;
        let gift = Gift::begin(&self.desk, &origin, serial, from.scale_factor() as u32, giving, hears);
        let gift = gift.inspect_err(|e| eprintln!("ori-term: following a drag: {e}")).ok()?;
        self.flies = gift.flies();
        self.heed(true);
        Some(super::Gift::Wayland(gift))
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Hangs a window on the pointer, which is at `grip` in it, in logical
    /// pixels. It is let go when it closes, which the window library does a
    /// little after it was told to. Until then no other may be attached: that is
    /// an error for which the compositor ends the app. False means to try again.
    pub fn attach(&mut self, window: &Window, grip: (i32, i32)) -> bool {
        let Some(running) = &mut self.running else { return true };
        let Some(toplevel) = window.xdg_toplevel() else { return true };
        // SAFETY: the pointer is that of a window that is borrowed here.
        let id = unsafe { ObjectId::from_ptr(XdgToplevel::interface(), toplevel.as_ptr().cast()) };
        let Some(toplevel) = id.ok().and_then(|id| XdgToplevel::from_id(&self.connection, id).ok()) else { return true };
        if let Some(attached) = running.attached.as_ref().filter(|a| a.is_alive()) {
            if *attached == toplevel {
                return true;
            }
            let _ = self.proxy.send_event(Signal::System(News::Carry(Carry::Again)));
            return false;
        }
        running.drag.attach(&toplevel, grip.0, grip.1);
        running.attached = Some(toplevel);
        let _ = self.connection.flush();
        true
    }

    /// Clears up after [`Carry::Ended`].
    pub fn end(&mut self) {
        if let Some(Running { source, drag, thread, .. }) = self.running.take() {
            self.idle = thread.join().ok();
            drag.destroy();
            source.destroy();
            let _ = self.connection.flush();
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(state: &mut Self, _: &WlPointer, event: wl_pointer::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_pointer::Event::Button { serial, state: button, .. } = event {
            let held = button == WEnum::Value(wl_pointer::ButtonState::Pressed);
            state.press.store(if held { serial } else { 0 }, Ordering::Relaxed);
            if held {
                state.last = serial;
            }
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(state: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_keyboard::Event::Key { serial, state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } = event {
            state.last = serial;
        }
    }
}

impl Dispatch<XdgActivationTokenV1, ()> for State {
    fn event(state: &mut Self, _: &XdgActivationTokenV1, event: xdg_activation_token_v1::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.token = Some(token);
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(state: &mut Self, _: &WlDataDevice, event: wl_data_device::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_device::Event::Enter { serial, surface, x, y, id } => {
                let ours = state.kinds.iter().any(|k| k == KIND);
                state.taken = TAKEN.into_iter().find(|t| !ours && state.kinds.iter().any(|k| k == t));
                if let Some(offer) = &id {
                    let action = if ours { DndAction::Move } else { DndAction::Copy };
                    offer.accept(serial, if ours { Some(KIND.into()) } else { state.taken.map(String::from) });
                    offer.set_actions(action, action);
                }
                state.offer = id;
                state.over = Some(SurfaceId(surface.id().as_ptr() as usize));
                state.foreign.store(!ours, Ordering::Relaxed);
                state.moved(x, y);
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                state.moved(x, y);
            }
            wl_data_device::Event::Leave => {
                state.over = None;
                if let Some(offer) = state.offer.take() {
                    offer.destroy();
                }
                if state.foreign.swap(false, Ordering::Relaxed) {
                    state.taken = None;
                    state.say(Files::Away);
                } else if !state.dropped {
                    state.tell(Carry::Away);
                }
            }
            wl_data_device::Event::Drop => {
                state.over = None;
                state.foreign.store(false, Ordering::Relaxed);
                match (state.offer.take(), state.taken.take()) {
                    (Some(offer), Some(kind)) => state.fetch(offer, kind),
                    (Some(offer), None) => offer.destroy(),
                    _ => {}
                }
            }
            // One is made before it is said what it is for.
            wl_data_device::Event::DataOffer { .. } => state.kinds.clear(),
            // The clipboard, which is read elsewhere.
            wl_data_device::Event::Selection { id: Some(offer) } => offer.destroy(),
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataSource, ()> for State {
    fn event(state: &mut Self, _: &WlDataSource, event: wl_data_source::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_data_source::Event::DndDropPerformed => {
                // Whether and when more is said after a drop depends on where it
                // fell, and nothing more is needed.
                (state.dropped, state.ended) = (true, true);
                state.tell(Carry::Dropped);
            }
            wl_data_source::Event::Cancelled if !state.ended => {
                state.ended = true;
                state.tell(Carry::Cancelled);
            }
            // Nothing is ever sent: closing the pipe says so.
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlSeat, ()> for State {
    fn event(_: &mut Self, _: &WlSeat, _: wl_seat::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(state: &mut Self, _: &WlDataOffer, event: wl_data_offer::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            state.kinds.push(mime_type);
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if self.device.version() >= 2 {
            self.device.release();
        }
    }
}

delegate_noop!(State: ignore XdgActivationV1);
delegate_noop!(State: ignore WlCallback);
delegate_noop!(State: WlDataDeviceManager);
delegate_noop!(State: WlCompositor);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: XdgToplevelDragManagerV1);
delegate_noop!(State: XdgToplevelDragV1);
