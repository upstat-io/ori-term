//! The clipboard and the primary selection under X11. Nothing holds what was copied there but
//! the program that copied it, so as long as it is ours a thread waits for those who ask.
//! Data that is too long for one answer goes over in pieces, in both directions.

use super::kinds;
use crate::clipboard::MOST;
use ori_vt::terminal::clip::{Part, Trouble};
use std::os::fd::{AsRawFd, RawFd};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, PropMode, Property, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, SelectionRequestEvent, WindowClass};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    Names: NamesCookie {
        CLIPBOARD,
        CLIPBOARD_MANAGER,
        SAVE_TARGETS,
        TARGETS,
        INCR,
        ORI_TERM_CLIPBOARD,
    }
}

/// How long the program that has the clipboard may be silent. One that hangs never answers.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long the desktop has to take what was copied last before the app ends.
const FAREWELL: Duration = Duration::from_millis(500);
/// Of data in one piece. Servers take more, but do nothing else meanwhile.
const PIECE: usize = 256 << 10;
/// Programs that are being sent something in pieces at once. One that went away without a
/// word stays among them until others push it out.
const MOST_SENDINGS: usize = 16;

/// What the server or the connection to it could not do.
fn failed<E>(_: E) -> Trouble {
    Trouble::Failed
}

struct Desk {
    connection: RustConnection,
    /// Never shown. It asks, and it has what was copied.
    window: u32,
    names: Names,
}

impl Desk {
    fn new() -> Result<Self, Trouble> {
        let (connection, screen) = x11rb::connect(None).map_err(failed)?;
        let names = Names::new(&connection).map_err(failed)?.reply().map_err(failed)?;
        let window = connection.generate_id().map_err(failed)?;
        let root = connection.setup().roots[screen].root;
        let look = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        connection.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &look).map_err(failed)?;
        connection.flush().map_err(failed)?;
        Ok(Self { connection, window, names })
    }

    fn place(&self, primary: bool) -> Atom {
        if primary { AtomEnum::PRIMARY.into() } else { self.names.CLIPBOARD }
    }

    /// The next thing that happens, or nothing until then.
    fn next(&self, until: Option<Instant>) -> Result<Option<Event>, Trouble> {
        let Some(until) = until else { return self.connection.wait_for_event().map(Some).map_err(failed) };
        loop {
            if let Some(event) = self.connection.poll_for_event().map_err(failed)? {
                return Ok(Some(event));
            }
            if !readable(self.connection.stream().as_raw_fd(), until) {
                return Ok(None);
            }
        }
    }

    /// Asks whoever has it for one form of it. None if there is no such form.
    fn convert(&self, place: Atom, form: Atom) -> Result<Option<Vec<u8>>, Trouble> {
        let (connection, ours) = (&self.connection, self.names.ORI_TERM_CLIPBOARD);
        connection.delete_property(self.window, ours).map_err(failed)?;
        connection.convert_selection(self.window, place, form, ours, x11rb::CURRENT_TIME).map_err(failed)?;
        connection.flush().map_err(failed)?;
        let taken = || connection.get_property(true, self.window, ours, AtomEnum::ANY, 0, u32::MAX / 4).map_err(failed)?.reply().map_err(failed);
        let (mut data, mut in_pieces) = (Vec::new(), false);
        loop {
            // Each piece gives it as long again.
            match self.next(Some(Instant::now() + PATIENCE))?.ok_or(Trouble::Busy)? {
                Event::SelectionNotify(told) if told.requestor == self.window && told.selection == place && told.target == form => {
                    if told.property == x11rb::NONE {
                        return Ok(None);
                    }
                    let first = taken()?;
                    connection.flush().map_err(failed)?;
                    if first.type_ != self.names.INCR {
                        return if first.value.len() > MOST { Err(Trouble::TooLarge) } else { Ok(Some(first.value)) };
                    }
                    in_pieces = true;
                }
                Event::PropertyNotify(told) if in_pieces && told.atom == ours && told.state == Property::NEW_VALUE => {
                    let piece = taken()?;
                    connection.flush().map_err(failed)?;
                    if piece.value.is_empty() {
                        return Ok(Some(data));
                    }
                    if data.len() + piece.value.len() > MOST {
                        return Err(Trouble::TooLarge);
                    }
                    data.extend_from_slice(&piece.value);
                }
                _ => {}
            }
        }
    }

    /// The names under which it can be had. None if nobody has it.
    fn forms(&self, place: Atom) -> Result<Vec<String>, Trouble> {
        let Some(list) = self.convert(place, self.names.TARGETS)? else { return Ok(Vec::new()) };
        let atoms = list.chunks_exact(4).map(|a| u32::from_ne_bytes([a[0], a[1], a[2], a[3]]));
        // All are asked for before the first answer is waited for.
        let asked: Vec<_> = atoms.take(256).filter_map(|a| self.connection.get_atom_name(a).ok()).collect();
        Ok(asked.into_iter().filter_map(|a| String::from_utf8(a.reply().ok()?.name).ok()).collect())
    }
}

/// Whether there is something to read before then.
pub fn readable(from: RawFd, until: Instant) -> bool {
    let mut wait = libc::pollfd { fd: from, events: libc::POLLIN, revents: 0 };
    loop {
        let left = until.saturating_duration_since(Instant::now()).as_millis().min(60_000) as i32;
        // SAFETY: it is given one entry, which lives until it returns.
        match unsafe { libc::poll(&mut wait, 1, left) } {
            0 => return false,
            n if n > 0 => return true,
            _ if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
            _ => return false,
        }
    }
}

/// Data and the names that it can be had by.
type Offer = Vec<(Vec<Atom>, Arc<[u8]>)>;

/// What we have of the clipboard and the primary selection, in this order.
type Offers = Arc<Mutex<[Offer; 2]>>;

/// A program that gets something in pieces.
struct Sending {
    to: u32,
    property: Atom,
    form: Atom,
    data: Arc<[u8]>,
    at: usize,
}

struct Server {
    desk: Arc<Desk>,
    offers: Offers,
    sendings: Vec<Sending>,
}

impl Server {
    fn run(mut self) {
        let mut until = None;
        while let Ok(Some(event)) = self.desk.next(until) {
            let done = match event {
                Event::SelectionRequest(asked) => self.answer(&asked),
                Event::SelectionClear(lost) => {
                    let place = usize::from(lost.selection != self.desk.names.CLIPBOARD);
                    self.offers.lock().unwrap_or_else(PoisonError::into_inner)[place] = Offer::new();
                    Ok(())
                }
                Event::PropertyNotify(told) if told.state == Property::DELETE => self.go_on(told.window, told.atom),
                // The app ends.
                Event::ClientMessage(_) if until.is_none() => match self.hand_over() {
                    Ok(true) => {
                        until = Some(Instant::now() + FAREWELL);
                        Ok(())
                    }
                    _ => return,
                },
                Event::SelectionNotify(told) if told.selection == self.desk.names.CLIPBOARD_MANAGER => return,
                // One of the programs that it was sent to may be gone.
                _ => Ok(()),
            };
            if done.is_err() || self.desk.connection.flush().is_err() {
                return;
            }
        }
    }

    /// Asks the desktop to keep what was copied, if it has a program for that.
    fn hand_over(&self) -> Result<bool, Trouble> {
        let (connection, names) = (&self.desk.connection, &self.desk.names);
        let keeps = connection.get_selection_owner(names.CLIPBOARD_MANAGER).map_err(failed)?.reply().map_err(failed)?.owner;
        if keeps == x11rb::NONE || self.offers.lock().unwrap_or_else(PoisonError::into_inner)[0].is_empty() {
            return Ok(false);
        }
        connection.convert_selection(self.desk.window, names.CLIPBOARD_MANAGER, names.SAVE_TARGETS, names.ORI_TERM_CLIPBOARD, x11rb::CURRENT_TIME).map_err(failed)?;
        connection.flush().map_err(failed)?;
        Ok(true)
    }

    fn answer(&mut self, asked: &SelectionRequestEvent) -> Result<(), Trouble> {
        let desk = self.desk.clone();
        let (connection, names) = (&desk.connection, &desk.names);
        // Programs from long ago name no property and look under the form.
        let property = if asked.property == x11rb::NONE { asked.target } else { asked.property };
        let offer = self.offers.lock().unwrap_or_else(PoisonError::into_inner)[usize::from(asked.selection != names.CLIPBOARD)].clone();
        let data = offer.iter().find(|(forms, _)| forms.contains(&asked.target)).map(|(_, data)| data.clone());
        let given = if asked.target == names.TARGETS && !offer.is_empty() {
            let forms: Vec<Atom> = [names.TARGETS, names.SAVE_TARGETS].into_iter().chain(offer.iter().flat_map(|(forms, _)| forms.iter().copied())).collect();
            connection.change_property32(PropMode::REPLACE, asked.requestor, property, AtomEnum::ATOM, &forms).map_err(failed)?;
            true
        } else if let Some(data) = data {
            if data.len() <= PIECE {
                connection.change_property8(PropMode::REPLACE, asked.requestor, property, asked.target, &data).map_err(failed)?;
            } else {
                // It says when it has taken a piece, by taking it away.
                connection.change_window_attributes(asked.requestor, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE)).map_err(failed)?;
                connection.change_property32(PropMode::REPLACE, asked.requestor, property, names.INCR, &[data.len() as u32]).map_err(failed)?;
                self.sendings.retain(|s| (s.to, s.property) != (asked.requestor, property));
                if self.sendings.len() == MOST_SENDINGS {
                    self.sendings.remove(0);
                }
                self.sendings.push(Sending { to: asked.requestor, property, form: asked.target, data, at: 0 });
            }
            true
        } else {
            false
        };
        let told = SelectionNotifyEvent { response_type: SELECTION_NOTIFY_EVENT, sequence: 0, time: asked.time, requestor: asked.requestor, selection: asked.selection, target: asked.target, property: if given { property } else { x11rb::NONE } };
        connection.send_event(false, asked.requestor, EventMask::NO_EVENT, told).map_err(failed)?;
        Ok(())
    }

    fn go_on(&mut self, to: u32, property: Atom) -> Result<(), Trouble> {
        let Some(at) = self.sendings.iter().position(|s| (s.to, s.property) == (to, property)) else { return Ok(()) };
        let sending = &mut self.sendings[at];
        let end = (sending.at + PIECE).min(sending.data.len());
        let piece = &sending.data[sending.at..end];
        self.desk.connection.change_property8(PropMode::REPLACE, to, property, sending.form, piece).map_err(failed)?;
        // An empty piece says that this was all.
        if piece.is_empty() {
            self.sendings.remove(at);
        } else {
            sending.at = end;
        }
        Ok(())
    }
}

/// Keeps what was copied for those who ask.
struct Owner {
    desk: Arc<Desk>,
    offers: Offers,
    thread: Option<JoinHandle<()>>,
}

impl Owner {
    fn new() -> Result<Self, Trouble> {
        let (desk, offers) = (Arc::new(Desk::new()?), Offers::default());
        let server = Server { desk: desk.clone(), offers: offers.clone(), sendings: Vec::new() };
        let thread = std::thread::Builder::new().name("selection".into()).stack_size(1 << 17).spawn(|| server.run()).map_err(failed)?;
        Ok(Self { desk, offers, thread: Some(thread) })
    }

    fn put(&self, primary: bool, parts: Vec<Part>) -> Result<(), Trouble> {
        let connection = &self.desk.connection;
        let mut offer = Offer::new();
        for Part { kinds, data } in parts {
            let names = kinds::offered(&kinds);
            let asked: Vec<_> = names.iter().filter_map(|n| connection.intern_atom(false, n.as_bytes()).ok()).collect();
            offer.push((asked.into_iter().filter_map(|a| Some(a.reply().ok()?.atom)).collect(), data.into()));
        }
        // It is there before anyone can ask for it.
        self.offers.lock().unwrap_or_else(PoisonError::into_inner)[usize::from(primary)] = offer;
        let place = self.desk.place(primary);
        connection.set_selection_owner(self.desk.window, place, x11rb::CURRENT_TIME).map_err(failed)?;
        let owner = connection.get_selection_owner(place).map_err(failed)?.reply().map_err(failed)?.owner;
        if owner == self.desk.window { Ok(()) } else { Err(Trouble::Busy) }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        let end = ClientMessageEvent::new(32, self.desk.window, self.desk.names.ORI_TERM_CLIPBOARD, [0_u32; 5]);
        let sent = self.desk.connection.send_event(false, self.desk.window, EventMask::NO_EVENT, end).is_ok() && self.desk.connection.flush().is_ok();
        if let Some(thread) = self.thread.take().filter(|_| sent) {
            let _ = thread.join();
        }
    }
}

pub struct Selections {
    /// Asks. Its answers do not mix with the questions of others.
    desk: Desk,
    /// There from the first time that something is copied.
    owner: Option<Owner>,
}

impl Selections {
    pub fn new() -> Result<Self, Trouble> {
        Ok(Self { desk: Desk::new()?, owner: None })
    }

    pub fn names(&self, primary: bool) -> Result<Vec<String>, Trouble> {
        self.desk.forms(self.desk.place(primary))
    }

    pub fn get(&self, primary: bool, name: &str) -> Result<Vec<u8>, Trouble> {
        let form = self.desk.connection.intern_atom(false, name.as_bytes()).map_err(failed)?.reply().map_err(failed)?.atom;
        self.desk.convert(self.desk.place(primary), form)?.ok_or(Trouble::Failed)
    }

    pub fn put(&mut self, primary: bool, parts: Vec<Part>) -> Result<(), Trouble> {
        if self.owner.as_ref().is_none_or(|o| o.thread.as_ref().is_none_or(JoinHandle::is_finished)) {
            self.owner = Some(Owner::new()?);
        }
        self.owner.as_ref().ok_or(Trouble::Failed)?.put(primary, parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a server of its own, since it takes the clipboard: `DISPLAY` has to name one
    /// that nobody works on.
    #[test]
    #[ignore = "takes the clipboard of the display it runs on"]
    fn what_is_put_is_found_whatever_its_length() {
        let part = |kinds: &[&str], data: Vec<u8>| Part { kinds: kinds.iter().map(|k| k.to_string()).collect(), data };
        let (mut ours, other) = (Selections::new().unwrap(), Selections::new().unwrap());
        assert_eq!(other.names(false).unwrap(), Vec::<String>::new());
        let long: Vec<u8> = (0..5 << 20).map(|n: u32| (n % 251) as u8).collect();
        ours.put(false, vec![part(&["text/plain"], "aä".into()), part(&["image/png", "a/b"], long.clone())]).unwrap();
        ours.put(true, vec![part(&["text/plain"], b"other".to_vec())]).unwrap();
        assert_eq!(kinds::told(&other.names(false).unwrap()), ["text/plain", "image/png", "a/b"]);
        assert_eq!(other.get(false, "UTF8_STRING").unwrap(), "aä".as_bytes());
        assert_eq!(other.get(false, "a/b").unwrap(), long);
        assert_eq!(other.get(true, "text/plain").unwrap(), b"other");
        assert_eq!(other.get(false, "text/html"), Err(Trouble::Failed));
        // Another program copies something.
        let mut third = Selections::new().unwrap();
        third.put(false, vec![part(&["text/plain"], b"new".to_vec())]).unwrap();
        assert_eq!(ours.get(false, "text/plain").unwrap(), b"new");
        assert_eq!(ours.get(true, "text/plain").unwrap(), b"other");
        drop(third);
        assert_eq!(ours.names(false).unwrap(), Vec::<String>::new());
    }
}
