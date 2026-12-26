//! A key taken from every program under X11.

use super::keys::{Tell, symbol};
use super::xforward;
use crate::keys::Chord;
use anyhow::{Context, Result, bail};
use ori_vt::input::Mods;
use std::sync::Arc;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, GrabMode, ModMask, WindowClass};
use x11rb::rust_connection::RustConnection;

/// Caps lock and Num lock are modifiers too, and change nothing here.
const LOCKS: [ModMask; 2] = [ModMask::LOCK, ModMask::M2];

/// Lets go of the key when it goes.
pub struct Grab {
    connection: Arc<RustConnection>,
    /// Never shown. A message to it ends the thread.
    window: u32,
    root: u32,
    code: u8,
    mods: u16,
}

impl Grab {
    pub fn new(chord: Chord, tell: Tell) -> Result<Self> {
        let (_, wanted) = chord.key().and_then(symbol).context("this key cannot be requested from the desktop")?;
        let (connection, screen) = x11rb::connect(None)?;
        let (first, last) = (connection.setup().min_keycode, connection.setup().max_keycode);
        let screen = &connection.setup().roots[screen];
        let map = connection.get_keyboard_mapping(first, last - first + 1)?.reply()?;
        let each = usize::from(map.keysyms_per_keycode).max(1);
        // Without shift, which has to be named.
        let place = map.keysyms.chunks(each).position(|of| of.first() == Some(&wanted)).context("not in the current keyboard layout")?;
        let code = first + place as u8;
        let names = [(Mods::CTRL, ModMask::CONTROL), (Mods::ALT, ModMask::M1), (Mods::SHIFT, ModMask::SHIFT), (Mods::SUPER, ModMask::M4)];
        let mods = names.iter().filter(|(m, _)| chord.mods().has(*m)).fold(0, |all, (_, mask)| all | u16::from(*mask));
        let (window, root) = (connection.generate_id()?, screen.root);
        connection.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())?;
        take(&connection, root, code, mods)?;
        let connection = Arc::new(connection);
        let heard = connection.clone();
        std::thread::Builder::new().name("key".into()).stack_size(1 << 17).spawn(move || {
            loop {
                match heard.wait_for_event() {
                    Ok(Event::KeyPress(key)) => tell(Ok(Some(xforward::token(key.time)))),
                    Ok(Event::ClientMessage(_)) | Err(_) => return,
                    Ok(_) => {}
                }
            }
        })?;
        Ok(Self { connection, window, root, code, mods })
    }

    /// Lets the key go to the window that has the keyboard like any other, or takes it back.
    /// While it is taken, a press of it looks to that window as if it had lost the keyboard.
    pub fn lend(&self, lent: bool) -> Result<()> {
        if !lent {
            return take(&self.connection, self.root, self.code, self.mods);
        }
        for with in with_locks(self.mods) {
            self.connection.ungrab_key(self.code, self.root, with.into())?.check()?;
        }
        Ok(())
    }
}

fn with_locks(mods: u16) -> impl Iterator<Item = u16> {
    (0..4_usize).map(move |locks| LOCKS.iter().enumerate().filter(|(n, _)| locks & (1 << n) != 0).fold(mods, |all, (_, mask)| all | u16::from(*mask)))
}

/// It is ours, or another program's, once this returns.
fn take(connection: &RustConnection, root: u32, code: u8, mods: u16) -> Result<()> {
    for with in with_locks(mods) {
        if connection.grab_key(false, root, with.into(), code, GrabMode::ASYNC, GrabMode::ASYNC)?.check().is_err() {
            bail!("already used system-wide by another program");
        }
    }
    Ok(())
}

impl Drop for Grab {
    fn drop(&mut self) {
        // The connection goes with the thread, and the key with the connection.
        let end = ClientMessageEvent::new(32, self.window, 1_u32, [0_u32; 5]);
        let _ = self.connection.send_event(false, self.window, EventMask::NO_EVENT, end);
        let _ = self.connection.flush();
    }
}
