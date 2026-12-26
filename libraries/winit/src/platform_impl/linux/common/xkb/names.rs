//! The keymap by its names, for systems without libxkbcommon-x11.
//!
//! That library copies the map which the X server has. Without it the app asks which rules, model,
//! layouts, variants and options the map was made of, and libxkbcommon makes the same of them.
//! What has no name does not count then: single keys changed by xmodmap, and a map loaded from a
//! file by xkbcomp.
//!
//! The names are read from the root window and not from the map itself, as the X server cuts those
//! in the map off at about a hundred characters.

use std::ffi::CString;
use std::io::Write;

use x11_dl::xlib_xcb::xcb_connection_t;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xkb::{self, ConnectionExt as _, GetStateReply};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, Window,
};
use x11rb::xcb_ffi::XCBConnection;

use super::{XkbContext, XkbKeymap};

/// Rules, model, layouts, variants and options, as bytes, since nobody promises that they are text.
pub type Fields = [CString; 5];

#[derive(Debug)]
pub struct Names {
    /// Where the names are.
    pub root: Window,
    pub atom: Atom,
    last: Option<Fields>,
}

impl Names {
    /// Turns the extension on, and has the X server tell when the names change: setxkbmap writes
    /// them only after the event of the new map was sent. Also gives the id of the core keyboard.
    pub fn watch(xcb: *mut xcb_connection_t) -> Option<(Self, i32)> {
        let x = connection(xcb)?;
        x.extension_information(xkb::X11_EXTENSION_NAME).ok()??;
        if !x.xkb_use_extension(1, 0).ok()?.reply().ok()?.supported {
            return None;
        }
        // The X server and setxkbmap write them to the first screen, whichever the app is on.
        let root = x.setup().roots.first()?.root;
        let atom = x.intern_atom(false, b"_XKB_RULES_NAMES").ok()?.reply().ok()?.atom;
        let events = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        x.change_window_attributes(root, &events).ok()?.check().ok()?;
        let id = i32::from(state(xcb)?.device_id);
        Some((Self { root, atom, last: None }, id))
    }

    /// The map of the names that hold now. `old` stays if they are the same or no map can be made.
    pub fn keymap(
        &mut self,
        context: &XkbContext,
        xcb: *mut xcb_connection_t,
        old: Option<XkbKeymap>,
        id: i32,
    ) -> Option<XkbKeymap> {
        let names = self.read(xcb);
        self.follow(context, names, old, id)
    }

    fn read(&self, xcb: *mut xcb_connection_t) -> Option<Fields> {
        let x = connection(xcb)?;
        // As much as setxkbmap reads.
        let asked = x.get_property(false, self.root, self.atom, AtomEnum::STRING, 0, 1024).ok()?;
        let property = asked.reply().ok()?;
        parse(&property.value)
    }

    fn follow(
        &mut self,
        context: &XkbContext,
        names: Option<Fields>,
        old: Option<XkbKeymap>,
        id: i32,
    ) -> Option<XkbKeymap> {
        // xmodmap has an event sent for each key it changes, and none of them changes the names.
        if old.is_some() && names == self.last {
            return old;
        }
        let new = XkbKeymap::from_names(context, names.as_ref(), id);
        if new.is_none() {
            let layout = names.as_ref().map_or("default".into(), |names| names[2].to_string_lossy());
            say(&format!("Desktop keyboard layout `{layout}` has no usable definition on this computer. The app keeps the previous one, or the default at startup. Keys may produce characters that do not match their labels."));
        }
        self.last = names;
        new.or(old).or_else(|| XkbKeymap::from_names(context, None, id))
    }
}

/// Nothing in the app collects what goes through `tracing`, and `eprintln` would end it if nobody
/// reads its messages any more.
pub fn say(what: &str) {
    let _ = writeln!(std::io::stderr(), "ori-term: {what}");
}

/// None if no layout is named.
fn parse(property: &[u8]) -> Option<Fields> {
    let mut parts = property.split(|&byte| byte == 0);
    let fields = [(); 5].map(|_| CString::new(parts.next().unwrap_or_default()).unwrap_or_default());
    (!fields[2].as_bytes().is_empty()).then_some(fields)
}

/// The modifiers and the layout that hold now.
pub fn state(xcb: *mut xcb_connection_t) -> Option<GetStateReply> {
    connection(xcb)?.xkb_get_state(xkb::ID::USE_CORE_KBD.into()).ok()?.reply().ok()
}

fn connection(xcb: *mut xcb_connection_t) -> Option<XCBConnection> {
    // SAFETY: the event loop has the connection open for longer than any call here takes, and what
    // is made of it does not close it.
    unsafe { XCBConnection::from_raw_xcb_connection(xcb.cast(), false) }.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(names: [&[u8]; 5]) -> Option<Fields> {
        Some(names.map(|name| CString::new(name).unwrap()))
    }

    #[test]
    fn the_names_are_read_as_they_are_written() {
        let one = parse(b"evdev\0pc105\0us\0\0\0");
        assert_eq!(one, fields([b"evdev", b"pc105", b"us", b"", b""]));
        let several = parse(b"evdev\0pc105\0us,de,fr\0,neo,\0grp:alt_shift_toggle,ctrl:nocaps\0");
        let options = b"grp:alt_shift_toggle,ctrl:nocaps";
        assert_eq!(several, fields([b"evdev", b"pc105", b"us,de,fr", b",neo,", options]));
    }

    #[test]
    fn names_that_are_missing_are_no_layout_or_empty() {
        for none in [&b""[..], b"\0", b"evdev", b"evdev\0pc105", b"evdev\0pc105\0\0intl\0\0"] {
            assert_eq!(parse(none), None, "{none:?}");
        }
        assert_eq!(parse(b"evdev\0pc105\0de"), fields([b"evdev", b"pc105", b"de", b"", b""]));
    }

    #[test]
    fn names_need_not_be_text() {
        let odd = parse(b"evdev\0pc105\0d\xe9\xff\0\0\0more\0");
        assert_eq!(odd, fields([b"evdev", b"pc105", b"d\xe9\xff", b"", b""]));
    }

    #[test]
    fn a_layout_that_does_not_exist_leaves_the_map_as_it_is() {
        // Without libxkbcommon there is no keyboard at all.
        let Ok(context) = XkbContext::new() else { return };
        let mut names = Names { root: 0, atom: 0, last: None };
        let unknown = || fields([b"evdev", b"pc105", b"d\xe9\xff", b"", b""]);
        // At the start the default takes its place.
        assert!(names.follow(&context, unknown(), None, 3).is_some());

        let german = names.follow(&context, fields([b"evdev", b"pc105", b"de", b"", b""]), None, 3);
        // The key right of P, whose keycode is 34.
        let sign = |map: &mut Option<XkbKeymap>| map.as_mut().unwrap().first_keysym_by_level(0, 34);
        let mut kept = names.follow(&context, unknown(), german, 3);
        assert_eq!(sign(&mut kept), 0xfc);
        let mut again = names.follow(&context, unknown(), kept, 3);
        assert_eq!(sign(&mut again), 0xfc);
        let us = fields([b"evdev", b"pc105", b"us", b"", b""]);
        assert_eq!(sign(&mut names.follow(&context, us, again, 3)), 0x5b);
    }
}
