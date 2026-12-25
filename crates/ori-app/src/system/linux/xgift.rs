//! What a program gives away, as a drag of the desktop under X11, where the program that a
//! drag comes from does all of it: it finds the target under the pointer and talks with it.
//! <https://www.freedesktop.org/wiki/Specifications/XDND/>
//!
//! Each has a connection and a thread of its own. The connection takes the pointer, the key and
//! the data with it when it goes, so nothing stays taken however the drag ends. No answer of a
//! target is waited for by the clock: one that is silent keeps only its own drag, which the next
//! one ends, and the hand is free as soon as the button is up.

mod talk;

use self::talk::{NEWEST, Say, Spot, Talk, Target};
use super::kinds;
use crate::giving::{Giving, Hears};
use anyhow::{Context, Result, bail};
use ori_vt::picture::Pixels;
use ori_vt::terminal::drags::Tell;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use winit::window::Window;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::cursor::Handle as Cursors;
use x11rb::protocol::Event;
use x11rb::protocol::shape::{self, SK, SO};
use x11rb::protocol::xproto::{Atom, AtomEnum, ButtonIndex, ChangeWindowAttributesAux, ClientMessageEvent, ClipOrdering, ConfigureWindowAux, ConnectionExt, CreateWindowAux, Cursor, EventMask, GrabMode, GrabStatus, ImageFormat, ImageOrder, KeyButMask, ModMask, PropMode, Property, SELECTION_NOTIFY_EVENT, Screen, SelectionNotifyEvent, SelectionRequestEvent, StackMode, VisualClass, WindowClass};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    Names: NamesCookie {
        XdndActionCopy,
        XdndActionMove,
        XdndAware,
        XdndDrop,
        XdndEnter,
        XdndFinished,
        XdndLeave,
        XdndPosition,
        XdndProxy,
        XdndSelection,
        XdndStatus,
        XdndTypeList,
        INCR,
        TARGETS,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DND,
        ORI_TERM_GIFT,
    }
}

/// Targets before this speak another protocol.
const OLDEST: u32 = 3;
/// Of data in one piece. Up to here it goes over whole, which is all that some targets know.
const PIECE: usize = 64 << 10;
/// Requests of targets that are answered at once.
const MOST: usize = 64;
/// After so long a target that says no is asked again while the pointer rests. The protocol has
/// no sign for a target that thinks otherwise by now, and Chromium does the same.
const AGAIN: Duration = Duration::from_millis(350);
const ESCAPE: u32 = 0xff1b;
/// So far from the pointer, both ways, its picture does not hide what it points at.
const ASIDE: i32 = 8;

/// Letting go of it ends the drag, wherever it is.
pub struct Gift {
    shown: Arc<AtomicU32>,
    over: Arc<AtomicBool>,
    bell: Bell,
}

/// Wakes the thread of a drag.
#[derive(Clone)]
struct Bell {
    connection: Arc<RustConnection>,
    window: u32,
    name: Atom,
}

impl Bell {
    fn ring(&self) {
        let event = ClientMessageEvent::new(32, self.window, self.name, [0_u32; 5]);
        let _ = self.connection.send_event(false, self.window, EventMask::NO_EVENT, event);
        let _ = self.connection.flush();
    }
}

/// Has the window library let go of the pointer. It is the library's from the press on, and
/// nobody else can have it until then.
fn let_go(window: &Window) -> Result<()> {
    let RawDisplayHandle::Xlib(handle) = window.display_handle()?.as_raw() else { bail!("no display of X11") };
    let display = handle.display.context("no connection to the display")?.as_ptr().cast();
    let xlib = x11_dl::xlib::Xlib::open()?;
    // SAFETY: the window library keeps this connection open for as long as there is a window, and
    // had Xlib made ready for use by several threads before it opened it.
    unsafe {
        (xlib.XUngrabPointer)(display, x11rb::CURRENT_TIME.into());
        (xlib.XSync)(display, 0);
    }
    Ok(())
}

impl Gift {
    /// Whether windows are of this kind.
    pub fn is_for(window: &Window) -> bool {
        window.display_handle().is_ok_and(|h| matches!(h.as_raw(), RawDisplayHandle::Xlib(_)))
    }

    /// From a window in which a button is held. None if it is not.
    pub fn begin(from: &Window, giving: Arc<Giving>, hears: Hears) -> Result<Option<Self>> {
        let (course, gift) = Course::new(giving, hears)?;
        let_go(from)?;
        if !course.take_pointer()? {
            return Ok(None);
        }
        std::thread::Builder::new().name("gift".into()).stack_size(256 << 10).spawn(move || course.run())?;
        Ok(Some(gift))
    }

    /// Has another picture hang at the pointer, or none if there is no such.
    pub fn shows(&self, number: u32) {
        self.shown.store(number, Ordering::Relaxed);
        self.bell.ring();
    }
}

impl Drop for Gift {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
        self.bell.ring();
    }
}

/// Between the thread that has the data of a program and the one of the drag.
#[derive(Default)]
struct Pipe {
    held: Mutex<Held>,
    read: Condvar,
}

#[derive(Default)]
struct Held {
    bytes: Vec<u8>,
    /// All has come.
    whole: bool,
    /// Nobody reads it any more.
    left: bool,
}

impl Pipe {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The end at which the data comes in.
struct Mouth {
    pipe: Arc<Pipe>,
    bell: Bell,
}

impl Write for Mouth {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let held = self.pipe.held();
        let mut held = self.pipe.read.wait_while(held, |h| h.bytes.len() >= PIECE && !h.left).unwrap_or_else(PoisonError::into_inner);
        if held.left {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        let before = held.bytes.len();
        let taken = bytes.len().min(PIECE);
        held.bytes.extend_from_slice(&bytes[..taken]);
        let after = held.bytes.len();
        drop(held);
        // The first piece goes once it is full, and all others as soon as there is anything.
        if before == 0 || (before..after).contains(&(PIECE - 1)) {
            self.bell.ring();
        }
        Ok(taken)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Mouth {
    fn drop(&mut self) {
        self.pipe.held().whole = true;
        self.bell.ring();
    }
}

/// Data on its way to a target.
struct Sending {
    asked: SelectionRequestEvent,
    pipe: Arc<Pipe>,
    /// It goes over in pieces.
    pieces: bool,
    /// The target has not taken the last one yet.
    waits: bool,
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.pipe.held().left = true;
        self.pipe.read.notify_all();
    }
}

/// The picture at the pointer: a window that is one picture, and lets the pointer through.
struct Icon(u32);

/// How far it has come, and the wire.
struct Course {
    connection: Arc<RustConnection>,
    screen: usize,
    /// Never shown. It has what is given away, and hears the answers.
    window: u32,
    names: Names,
    bell: Bell,
    giving: Arc<Giving>,
    hears: Hears,
    /// What targets may ask for, with the place it has with the program.
    kinds: Vec<(Atom, u32)>,
    talk: Talk,
    copies: bool,
    /// Where the pointer is, when, and with which keys held, if that is news.
    pointer: Option<(i16, i16, KeyButMask)>,
    place: (i16, i16),
    time: u32,
    sendings: Vec<Sending>,
    shown: Arc<AtomicU32>,
    over: Arc<AtomicBool>,
    icon: Option<Icon>,
    icon_of: Option<u32>,
    cursors: [Cursor; 3],
    looks: u32,
}

impl Course {
    fn new(giving: Arc<Giving>, hears: Hears) -> Result<(Self, Gift)> {
        let (connection, screen) = x11rb::connect(None)?;
        let names = Names::new(&connection)?;
        let resources = x11rb::resource_manager::new_from_default(&connection)?;
        let cursors = Cursors::new(&connection, screen, &resources)?;
        let (names, cursors) = (names.reply()?, cursors.reply()?);
        let (window, root) = (connection.generate_id()?, connection.setup().roots[screen].root);
        connection.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())?;
        let (offered, copies, moves) = giving.offer();
        let mut kinds = Vec::new();
        for (kind, place) in offered.iter().zip(0..).filter(|(k, _)| giving.hands(k)) {
            for name in kinds::offered(std::slice::from_ref(kind)) {
                kinds.push((connection.intern_atom(false, name.as_bytes())?, place));
            }
        }
        let kinds: Vec<(Atom, u32)> = kinds.into_iter().filter_map(|(a, place)| Some((a.reply().ok()?.atom, place))).collect();
        let atoms: Vec<Atom> = kinds.iter().map(|k| k.0).collect();
        connection.change_property32(PropMode::REPLACE, window, names.XdndTypeList, AtomEnum::ATOM, &atoms)?;
        connection.set_selection_owner(window, names.XdndSelection, x11rb::CURRENT_TIME)?;
        let shape = |all: &[&str]| all.iter().find_map(|n| cursors.load_cursor(&connection, n).ok().filter(|c| *c != x11rb::NONE)).unwrap_or(x11rb::NONE);
        let cursors = [shape(&["dnd-no-drop", "no-drop", "not-allowed"]), shape(&["dnd-copy", "copy"]), shape(&["dnd-move", "move"])];
        let connection = Arc::new(connection);
        let bell = Bell { connection: connection.clone(), window, name: names.ORI_TERM_GIFT };
        let (shown, over) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicBool::new(false)));
        let gift = Gift { shown: shown.clone(), over: over.clone(), bell: bell.clone() };
        let talk = Talk::new(moves);
        let copies = copies || !moves;
        Ok((Self { connection, screen, window, names, bell, giving, hears, kinds, talk, copies, pointer: None, place: (0, 0), time: x11rb::CURRENT_TIME, sendings: Vec::new(), shown, over, icon: None, icon_of: None, cursors, looks: 0 }, gift))
    }

    fn screen(&self) -> &Screen {
        &self.connection.setup().roots[self.screen]
    }

    /// Has the pointer and its button from here on, if the button is still held.
    fn take_pointer(&self) -> Result<bool> {
        let (connection, root) = (&self.connection, self.screen().root);
        let mask = EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
        let taken = connection.grab_pointer(false, root, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, self.cursors[0], x11rb::CURRENT_TIME)?.reply()?;
        if taken.status != GrabStatus::SUCCESS {
            bail!("another program has the pointer");
        }
        // One that came up before is never told of.
        if !connection.query_pointer(root)?.reply()?.mask.contains(KeyButMask::BUTTON1) {
            return Ok(false);
        }
        // Only this key: the window would lose the keyboard with all of them, and its programs
        // hear of that. If another program has it, the drag goes on without.
        let (first, last) = (connection.setup().min_keycode, connection.setup().max_keycode);
        let map = connection.get_keyboard_mapping(first, last - first + 1)?.reply()?;
        if let Some(place) = map.keysyms.chunks(usize::from(map.keysyms_per_keycode).max(1)).position(|of| of.first() == Some(&ESCAPE)) {
            // One by one, with what a hand may hold and the two locks: all at once are refused if
            // a desktop has Escape with any other key, as many do.
            let locks = [ModMask::default(), ModMask::LOCK, ModMask::M2, ModMask::LOCK | ModMask::M2];
            for held in [ModMask::default(), ModMask::SHIFT, ModMask::CONTROL] {
                for lock in locks {
                    connection.grab_key(false, root, held | lock, first + place as u8, GrabMode::ASYNC, GrabMode::ASYNC)?;
                }
            }
        }
        connection.flush()?;
        Ok(true)
    }

    fn run(mut self) {
        let _ = self.follow();
        if !self.over.load(Ordering::Relaxed) && !self.talk.ended {
            // The display is gone.
            (self.hears)(Tell::Cancelled);
        }
    }

    fn follow(&mut self) -> Result<()> {
        let root = self.screen().root;
        let first = self.connection.query_pointer(root)?.reply()?;
        self.pointer = Some((first.root_x, first.root_y, first.mask));
        loop {
            if self.over.load(Ordering::Relaxed) {
                let says = self.talk.stops().into_iter().filter(|s| !matches!(s, Say::Tell(_))).collect();
                self.say(says)?;
                return Ok(self.connection.sync()?);
            }
            self.shows()?;
            // Only where it is now counts, however often it moved.
            if let Some((x, y, held)) = self.pointer.take() {
                self.place = (x, y);
                self.moves_icon()?;
                let says = self.talk.comes(self.under(x, y), Spot { x, y, wants: self.wants(held) });
                self.say(says)?;
            }
            self.send()?;
            self.connection.flush()?;
            if self.talk.ended {
                return Ok(self.connection.sync()?);
            }
            let mut event = self.next()?;
            while let Some(next) = event {
                self.hear(next)?;
                event = self.connection.poll_for_event()?;
            }
        }
    }

    /// Waits for what comes next. Nothing does if a target is to be asked again.
    fn next(&mut self) -> Result<Option<Event>> {
        if !self.talk.doubts() {
            return Ok(Some(self.connection.wait_for_event()?));
        }
        if let Some(event) = self.connection.poll_for_event()? {
            return Ok(Some(event));
        }
        let mut waits = [PollFd::new(self.connection.stream(), PollFlags::IN)];
        let more = match poll(&mut waits, Some(&Timespec::try_from(AGAIN)?)) {
            Ok(ready) => ready > 0,
            Err(Errno::INTR) => true,
            Err(error) => return Err(error.into()),
        };
        if more {
            return Ok(self.connection.poll_for_event()?);
        }
        let says = self.talk.asks_again();
        self.say(says)?;
        Ok(None)
    }

    /// What the person wants: what may be done, and with Shift or Control what they choose of it.
    fn wants(&self, held: KeyButMask) -> u32 {
        let moves = self.talk.moves && (!self.copies || held.contains(KeyButMask::SHIFT) && !held.contains(KeyButMask::CONTROL));
        1 + u32::from(moves)
    }

    fn hear(&mut self, event: Event) -> Result<()> {
        let says = match event {
            Event::MotionNotify(moved) if !self.talk.released => {
                (self.pointer, self.time) = (Some((moved.root_x, moved.root_y, moved.state)), moved.time);
                return Ok(());
            }
            Event::ButtonRelease(up) if up.detail == u8::from(ButtonIndex::M1) && !self.talk.released => {
                self.time = up.time;
                self.connection.ungrab_pointer(x11rb::CURRENT_TIME)?;
                self.connection.ungrab_key(0_u8, self.screen().root, ModMask::ANY)?;
                self.icon = self.icon.take().and_then(|i| self.connection.destroy_window(i.0).err().map(|_| i));
                (self.pointer, self.place) = (None, (up.root_x, up.root_y));
                let mut says = self.talk.comes(self.under(up.root_x, up.root_y), Spot { x: up.root_x, y: up.root_y, wants: self.wants(up.state) });
                says.extend(self.talk.lets_go());
                says
            }
            Event::KeyPress(_) if !self.talk.released => self.talk.stops(),
            Event::ClientMessage(told) if told.format == 32 => {
                let data = told.data.as_data32();
                let does = |action| if action == self.names.XdndActionMove { 2 } else { u32::from(action == self.names.XdndActionCopy) };
                if told.type_ == self.names.XdndStatus {
                    self.talk.status(data[0], data[1] & 1 != 0, does(data[4]))
                } else if told.type_ == self.names.XdndFinished {
                    self.talk.finished(data[0], data[1] & 1 != 0, does(data[2]))
                } else {
                    return Ok(());
                }
            }
            Event::SelectionRequest(asked) => return self.answer(asked),
            // Another program drags something now.
            Event::SelectionClear(_) if !self.talk.fallen => self.talk.stops(),
            Event::PropertyNotify(told) if told.state == Property::DELETE => {
                let taken = self.sendings.iter_mut().find(|s| s.pieces && (s.asked.requestor, s.asked.property) == (told.window, told.atom));
                taken.into_iter().for_each(|s| s.waits = false);
                return Ok(());
            }
            Event::DestroyNotify(gone) => {
                self.sendings.retain(|s| s.asked.requestor != gone.window);
                self.talk.gone(gone.window)
            }
            // A window may go while it is spoken to.
            _ => return Ok(()),
        };
        self.say(says)
    }

    fn say(&mut self, says: Vec<Say>) -> Result<()> {
        let names = self.names;
        for say in says {
            let source = self.window;
            let (target, kind, data) = match say {
                Say::Tell(tell) => {
                    if let Tell::Would(does) = tell {
                        self.looks(does)?;
                    }
                    if !self.over.load(Ordering::Relaxed) {
                        (self.hears)(tell);
                    }
                    continue;
                }
                Say::Enter(target) => {
                    let first = |n: usize| self.kinds.get(n).map_or(x11rb::NONE, |k| k.0);
                    // Whether there are more than fit in here.
                    let more = u32::from(self.kinds.len() > 3);
                    self.watch(target.window)?;
                    self.watch(target.ear)?;
                    (target, names.XdndEnter, [source, target.version << 24 | more, first(0), first(1), first(2)])
                }
                Say::Position(target, spot) => {
                    let action = if spot.wants == 2 { names.XdndActionMove } else { names.XdndActionCopy };
                    (target, names.XdndPosition, [source, 0, u32::from(spot.x as u16) << 16 | u32::from(spot.y as u16), self.time, action])
                }
                Say::Leave(target) => (target, names.XdndLeave, [source, 0, 0, 0, 0]),
                Say::Drop(target) => (target, names.XdndDrop, [source, 0, self.time, 0, 0]),
            };
            let event = ClientMessageEvent::new(32, target.window, kind, data);
            self.connection.send_event(false, target.ear, EventMask::NO_EVENT, event)?;
        }
        Ok(())
    }

    /// Has the pointer say what would be done here.
    fn looks(&mut self, does: u32) -> Result<()> {
        if std::mem::replace(&mut self.looks, does) != does && !self.talk.released {
            let mask = EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
            self.connection.change_active_pointer_grab(self.cursors[does.min(2) as usize], x11rb::CURRENT_TIME, mask)?;
        }
        Ok(())
    }

    /// Hears of the end of a window, and of what is taken out of it.
    fn watch(&self, window: u32) -> Result<()> {
        // For our own window that would end other news.
        if window != self.window {
            let mask = EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE;
            self.connection.change_window_attributes(window, &ChangeWindowAttributesAux::new().event_mask(mask))?;
        }
        Ok(())
    }

    fn number(&self, window: u32, name: Atom, kind: AtomEnum) -> Option<u32> {
        self.connection.get_property(false, window, name, kind, 0, 1).ok()?.reply().ok()?.value32()?.next()
    }

    /// The target that a window is, if it is one.
    fn target(&self, window: u32) -> Option<Target> {
        let proxy = |of| self.number(of, self.names.XdndProxy, AtomEnum::WINDOW);
        // One that does not name itself was left behind by a program that is gone.
        let ear = proxy(window).filter(|p| proxy(*p) == Some(*p)).unwrap_or(window);
        let version = self.number(ear, self.names.XdndAware, AtomEnum::ATOM).filter(|v| *v >= OLDEST)?;
        Some(Target { window, ear, version: version.min(NEWEST) })
    }

    /// The target at a point, which is the outermost window there that is one.
    fn under(&self, x: i16, y: i16) -> Option<Target> {
        let root = self.screen().root;
        let mut window = root;
        loop {
            let child = self.connection.translate_coordinates(root, window, x, y).ok()?.reply().ok()?.child;
            if child == x11rb::NONE {
                return self.target(root);
            }
            if let Some(target) = self.target(child) {
                return Some(target);
            }
            window = child;
        }
    }

    /// A target asks for data, or for what there is.
    fn answer(&mut self, mut asked: SelectionRequestEvent) -> Result<()> {
        if asked.property == x11rb::NONE {
            asked.property = asked.target;
        }
        if asked.target == self.names.TARGETS {
            let all: Vec<Atom> = std::iter::once(self.names.TARGETS).chain(self.kinds.iter().map(|k| k.0)).collect();
            self.connection.change_property32(PropMode::REPLACE, asked.requestor, asked.property, AtomEnum::ATOM, &all)?;
            return self.answered(&asked, true);
        }
        let place = self.kinds.iter().find(|k| k.0 == asked.target).map(|k| k.1);
        let Some(place) = place.filter(|_| asked.selection == self.names.XdndSelection && self.sendings.len() < MOST) else { return self.answered(&asked, false) };
        self.watch(asked.requestor)?;
        // Who asks anew for the same place has given up the first.
        self.sendings.retain(|s| (s.asked.requestor, s.asked.property) != (asked.requestor, asked.property));
        let pipe = Arc::new(Pipe::default());
        self.sendings.push(Sending { asked, pipe: pipe.clone(), pieces: false, waits: false });
        self.giving.give(place, Box::new(Mouth { pipe, bell: self.bell.clone() }));
        Ok(())
    }

    fn answered(&self, asked: &SelectionRequestEvent, given: bool) -> Result<()> {
        let property = if given { asked.property } else { x11rb::NONE };
        let told = SelectionNotifyEvent { response_type: SELECTION_NOTIFY_EVENT, sequence: 0, time: asked.time, requestor: asked.requestor, selection: asked.selection, target: asked.target, property };
        self.connection.send_event(false, asked.requestor, EventMask::NO_EVENT, told)?;
        Ok(())
    }

    /// Hands on what has come for those who are ready for more.
    fn send(&mut self) -> Result<()> {
        let mut sendings = std::mem::take(&mut self.sendings);
        let mut failed = Ok(());
        sendings.retain_mut(|s| match self.sends(s) {
            Ok(more) => more,
            Err(error) => {
                failed = Err(error);
                false
            }
        });
        self.sendings = sendings;
        failed
    }

    /// Whether there is more to come.
    fn sends(&self, sending: &mut Sending) -> Result<bool> {
        if sending.waits {
            return Ok(true);
        }
        let asked = &sending.asked;
        let mut held = sending.pipe.held();
        if !sending.pieces {
            if held.whole && held.bytes.len() < PIECE {
                // Some targets take nothing at all for the answer, and ask for no other kind.
                let some = !held.bytes.is_empty();
                if some {
                    self.connection.change_property8(PropMode::REPLACE, asked.requestor, asked.property, asked.target, &held.bytes)?;
                }
                self.answered(asked, some)?;
                return Ok(false);
            }
            if held.bytes.len() >= PIECE {
                self.connection.change_property32(PropMode::REPLACE, asked.requestor, asked.property, self.names.INCR, &[held.bytes.len() as u32])?;
                self.answered(asked, true)?;
                (sending.pieces, sending.waits) = (true, true);
            }
            return Ok(true);
        }
        if held.bytes.is_empty() && !held.whole {
            return Ok(true);
        }
        let part = std::mem::take(&mut held.bytes);
        drop(held);
        sending.pipe.read.notify_all();
        // An empty one says that this was all.
        self.connection.change_property8(PropMode::REPLACE, asked.requestor, asked.property, asked.target, &part)?;
        sending.waits = true;
        Ok(!part.is_empty())
    }

    /// Changes the picture if another is wanted.
    fn shows(&mut self) -> Result<()> {
        let number = self.shown.load(Ordering::Relaxed);
        if self.talk.released || self.icon_of.replace(number) == Some(number) {
            return Ok(());
        }
        if let Some(icon) = self.icon.take() {
            self.connection.destroy_window(icon.0)?;
        }
        if let Some(picture) = self.giving.picture(number) {
            self.icon = self.draw(&picture)?;
        }
        Ok(())
    }

    fn moves_icon(&self) -> Result<()> {
        if let Some(icon) = &self.icon {
            let place = |at: i16| i32::from(at) + ASIDE;
            self.connection.configure_window(icon.0, &ConfigureWindowAux::new().x(place(self.place.0)).y(place(self.place.1)).stack_mode(StackMode::ABOVE))?;
        }
        Ok(())
    }

    /// Puts a picture on the screen. Without a program that mixes windows it has no shades of
    /// transparency, and is cut out instead.
    fn draw(&self, picture: &Pixels) -> Result<Option<Icon>> {
        let (connection, setup, screen) = (&self.connection, self.connection.setup(), self.screen());
        let mixes = connection.intern_atom(false, format!("_NET_WM_CM_S{}", self.screen).as_bytes())?.reply()?.atom;
        let mixed = connection.get_selection_owner(mixes)?.reply()?.owner != x11rb::NONE;
        let clear = screen.allowed_depths.iter().filter(|d| d.depth == 32 && mixed).flat_map(|d| &d.visuals).find(|v| v.class == VisualClass::TRUE_COLOR && v.red_mask == 0xff_0000 && v.blue_mask == 0xff);
        let (depth, visual) = clear.map_or((screen.root_depth, screen.root_visual), |v| (32, v.visual_id));
        // Other screens are of another time.
        if !setup.pixmap_formats.iter().any(|f| f.depth == depth && f.bits_per_pixel == 32) {
            return Ok(None);
        }
        let (width, height) = (picture.width as u16, picture.height as u16);
        let least = setup.image_byte_order == ImageOrder::LSB_FIRST;
        let bytes: Vec<u8> = picture
            .data
            .chunks_exact(4)
            .flat_map(|p| {
                let part = |c: u8| if clear.is_some() { (u32::from(c) * u32::from(p[3]) / 255) as u8 } else { c };
                let pixel = u32::from_be_bytes([p[3], part(p[0]), part(p[1]), part(p[2])]);
                if least { pixel.to_le_bytes() } else { pixel.to_be_bytes() }
            })
            .collect();
        let (window, colours, pixmap, pen) = (connection.generate_id()?, connection.generate_id()?, connection.generate_id()?, connection.generate_id()?);
        connection.create_pixmap(depth, pixmap, screen.root, width, height)?;
        connection.create_gc(pen, pixmap, &Default::default())?;
        let row = usize::from(width) * 4;
        // As many rows as one request takes.
        let rows = (connection.maximum_request_bytes().saturating_sub(64).min(256 << 10) / row).max(1);
        for (n, part) in bytes.chunks(rows * row).enumerate() {
            connection.put_image(ImageFormat::Z_PIXMAP, pixmap, pen, width, (part.len() / row) as u16, 0, (n * rows) as i16, 0, depth, part)?;
        }
        connection.create_colormap(x11rb::protocol::xproto::ColormapAlloc::NONE, colours, screen.root, visual)?;
        let look = CreateWindowAux::new().background_pixmap(pixmap).border_pixel(0).colormap(colours).override_redirect(1).save_under(1);
        let place = |at: i16| (i32::from(at) + ASIDE) as i16;
        connection.create_window(depth, window, screen.root, place(self.place.0), place(self.place.1), width, height, 0, WindowClass::INPUT_OUTPUT, visual, &look)?;
        connection.free_pixmap(pixmap)?;
        connection.free_gc(pen)?;
        // It has no colours of its own, and keeps what it needs.
        connection.free_colormap(colours)?;
        connection.change_property32(PropMode::REPLACE, window, self.names._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[self.names._NET_WM_WINDOW_TYPE_DND])?;
        shape::rectangles(&**connection, SO::SET, SK::INPUT, ClipOrdering::UNSORTED, window, 0, 0, &[])?;
        if clear.is_none() {
            self.cut_out(window, picture)?;
        }
        connection.map_window(window)?;
        Ok(Some(Icon(window)))
    }

    fn cut_out(&self, window: u32, picture: &Pixels) -> Result<()> {
        let connection = &self.connection;
        let (width, setup) = (picture.width as usize, connection.setup());
        let row = width.next_multiple_of(usize::from(setup.bitmap_format_scanline_pad).max(8)) / 8;
        let mut bits = vec![0_u8; row * picture.height as usize];
        for (n, _) in picture.data.chunks_exact(4).enumerate().filter(|(_, p)| p[3] >= 128) {
            let (x, y) = (n % width, n / width);
            let bit = if setup.bitmap_format_bit_order == ImageOrder::LSB_FIRST { x % 8 } else { 7 - x % 8 };
            bits[y * row + x / 8] |= 1 << bit;
        }
        let (mask, pen) = (connection.generate_id()?, connection.generate_id()?);
        connection.create_pixmap(1, mask, window, picture.width as u16, picture.height as u16)?;
        connection.create_gc(pen, mask, &Default::default())?;
        connection.put_image(ImageFormat::Z_PIXMAP, mask, pen, picture.width as u16, picture.height as u16, 0, 0, 0, 1, &bits)?;
        shape::mask(&**connection, SO::SET, SK::BOUNDING, window, 0, 0, mask)?;
        connection.free_pixmap(mask)?;
        connection.free_gc(pen)?;
        Ok(())
    }
}
