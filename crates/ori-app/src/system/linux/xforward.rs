//! Under X11 a window comes forward when the window manager is asked, and with the time of the key
//! or click that it is for, which tells it from one that pushes itself in front of somebody who
//! types. The window library asks without a time, and not at all while the window is still being
//! shown, which is when the quick terminal needs the keyboard.

use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, Window as Id, WindowClass};

/// What stands before the time in a name by the rules for startup notification.
const TIME: &str = "_TIME";

/// A name for what was started by a key that was pressed then.
pub fn token(time: u32) -> String {
    format!("ori-term{TIME}{time}")
}

fn time(token: &str) -> Option<u32> {
    token.rsplit_once(TIME)?.1.parse().ok()
}

pub fn id(window: &Window) -> Option<Id> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => Some(handle.window as Id),
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    }
}

/// Asks for the keyboard, if this is X11 and the time of a key press is known. Without one it may
/// be a script that wants the window forward, and the person types elsewhere.
pub fn bring(window: &Window, token: Option<&str>) -> bool {
    id(window).is_some_and(|window| ask(window, token).is_some())
}

fn ask(window: Id, token: Option<&str>) -> Option<()> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let atom = |name: &str| Some(connection.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom);
    // One that was made for a key press bears its name.
    let named = || {
        let name = connection.get_property(false, window, atom("_NET_STARTUP_ID")?, AtomEnum::ANY, 0, 256).ok()?.reply().ok()?;
        time(std::str::from_utf8(&name.value).ok()?)
    };
    let when = token.and_then(time).or_else(named)?;
    // The first number says that a program asks and not a list of windows.
    let message = ClientMessageEvent::new(32, window, atom("_NET_ACTIVE_WINDOW")?, [1, when, 0, 0, 0]);
    let root = connection.setup().roots[screen].root;
    connection.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, message).ok()?.check().ok()
}

/// Tells the desktop that a start is over, by the name it gave it. The window library does that
/// for a start that gets a window. For any other it would look as if it still went on.
pub fn end_startup(name: &str) -> Option<()> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots[screen].root;
    let atom = |name: &str| Some(connection.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom);
    let (first, further) = (atom("_NET_STARTUP_INFO_BEGIN")?, atom("_NET_STARTUP_INFO")?);
    // Nobody sees it. By it the pieces of a message are known to belong together.
    let sender = connection.generate_id().ok()?;
    connection.create_window(0, sender, root, -1, -1, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new().override_redirect(1)).ok()?;
    for (at, piece) in over(name).chunks(20).enumerate() {
        let mut data = [0; 20];
        data[..piece.len()].copy_from_slice(piece);
        let message = ClientMessageEvent::new(8, sender, if at == 0 { first } else { further }, data);
        connection.send_event(false, root, EventMask::PROPERTY_CHANGE, message).ok()?;
    }
    // An answer means that all before it has arrived.
    connection.get_input_focus().ok()?.reply().ok().map(drop)
}

/// The message by the rules for startup notification, with the zero that ends it.
fn over(name: &str) -> Vec<u8> {
    format!("remove: ID=\"{}\"\0", name.replace('\\', r"\\").replace('"', "\\\"")).into_bytes()
}

/// Whether keys go to the window under X11. While a key that is taken from every program is held,
/// the window is told that it lost the keyboard, which is not so.
pub fn has_keyboard(window: &Window) -> bool {
    let holder = || x11rb::connect(None).ok()?.0.get_input_focus().ok()?.reply().ok().map(|r| r.focus);
    id(window).is_some_and(|window| holder() == Some(window))
}

/// What the bars of the desktop leave free of all screens together: left, top, width and height.
/// None if the window manager does not tell.
pub fn free() -> Option<[u32; 4]> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots[screen].root;
    let numbers = |name: &str| -> Option<Vec<u32>> {
        let atom = connection.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom;
        Some(connection.get_property(false, root, atom, AtomEnum::CARDINAL, 0, 1024).ok()?.reply().ok()?.value32()?.collect())
    };
    let desktop = numbers("_NET_CURRENT_DESKTOP").and_then(|n| n.first().copied()).unwrap_or(0) as usize;
    let all = numbers("_NET_WORKAREA")?;
    all.chunks_exact(4).nth(desktop).or_else(|| all.chunks_exact(4).next())?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_end_the_message_that_it_is_in() {
        assert_eq!(over("marco-1_TIME5"), b"remove: ID=\"marco-1_TIME5\"\0");
        assert_eq!(over(r#"a "b\"#), b"remove: ID=\"a \\\"b\\\\\"\0");
    }

    #[test]
    fn the_time_of_a_key_goes_along_in_the_name() {
        assert_eq!(time(&token(4_294_967_295)), Some(u32::MAX));
        // As KDE and GNOME write them.
        assert_eq!(time("plasmashell;1766700000;12;34_TIME5678"), Some(5678));
        assert!(["", "none", "_TIME", "a_TIMEx", "0e3b-c3"].iter().all(|t| time(t).is_none()));
    }
}
