//! A key that counts whatever program has the keyboard. On Wayland the desktop has a service
//! for that, which may ask the person first and lets them choose another; on X11 it is taken.

use super::bus::{self, Body, Heard};
use super::grab;
use crate::keys::Chord;
use anyhow::{Result, bail, ensure};
use ori_vt::input::{Key, Mods, Named};
use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;

/// Told of each press, with what lets a window come forward, or why there will be none.
pub type Tell = Box<dyn Fn(Result<Option<String>, String>) + Send>;

/// The key as X11 names and numbers it.
pub fn symbol(key: Key) -> Option<(String, u32)> {
    let named = |name: &str, number| Some((name.to_string(), number));
    match key {
        Key::Char(c) | Key::Keypad(c) if c.is_ascii_alphanumeric() => Some((c.to_string(), c.into())),
        Key::Char(c) | Key::Keypad(c) => {
            let name = match c {
                ' ' => "space",
                '`' => "grave",
                '-' => "minus",
                '=' => "equal",
                '[' => "bracketleft",
                ']' => "bracketright",
                '\\' => "backslash",
                ';' => "semicolon",
                '\'' => "apostrophe",
                ',' => "comma",
                '.' => "period",
                '/' => "slash",
                '^' => "asciicircum",
                '§' => "section",
                _ => return None,
            };
            named(name, c.into())
        }
        Key::Named(key) => match key {
            Named::Enter => named("Return", 0xff0d),
            Named::Tab => named("Tab", 0xff09),
            Named::Escape => named("Escape", 0xff1b),
            Named::Insert => named("Insert", 0xff63),
            Named::Delete => named("Delete", 0xffff),
            Named::Home => named("Home", 0xff50),
            Named::End => named("End", 0xff57),
            Named::PageUp => named("Page_Up", 0xff55),
            Named::PageDown => named("Page_Down", 0xff56),
            key => {
                let number: u32 = key.name().strip_prefix('f')?.parse().ok()?;
                Some((format!("F{number}"), 0xffbd + number))
            }
        },
    }
}

/// The key as the service has it.
fn trigger(chord: Chord) -> Option<String> {
    let names = [(Mods::CTRL, "CTRL+"), (Mods::ALT, "ALT+"), (Mods::SHIFT, "SHIFT+"), (Mods::SUPER, "LOGO+")];
    let mods: String = names.iter().filter(|(m, _)| chord.mods().has(*m)).map(|n| n.1).collect();
    Some(mods + &symbol(chord.key()?)?.0)
}

/// Held for as long as the key counts.
pub enum Claim {
    Service(UnixStream),
    Grab(grab::Grab),
}

impl Claim {
    pub fn new(chord: Chord, tell: Tell) -> Result<Self> {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return Ok(Self::Grab(grab::Grab::new(chord, tell)?));
        }
        let Some(trigger) = trigger(chord) else { bail!("this key cannot be requested from the desktop") };
        let stream = bus::connect()?;
        let held = stream.try_clone()?;
        std::thread::Builder::new().name("key".into()).stack_size(1 << 17).spawn(move || {
            if let Err(why) = serve(stream, &trigger, &tell) {
                tell(Err(format!("{why:#}")));
            }
        })?;
        Ok(Self::Service(held))
    }

    /// Lets the key go to our window like any other, or takes it back. The service tells of
    /// it without a word to the window, and might ask the person each time, so it keeps it.
    pub fn lend(&self, lent: bool) -> Result<()> {
        match self {
            Self::Service(_) => Ok(()),
            Self::Grab(grab) => grab.lend(lent),
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        // The service lets go of the key once nobody is there.
        if let Self::Service(stream) = self {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
/// The numbers of our calls.
const NAMED: u32 = 2;
const SESSION: u32 = 3;
const BIND: u32 = 4;
/// What the shortcut is called between us and the service, which keeps the person's choice by it.
const ID: &str = "dropdown";

fn serve(stream: UnixStream, trigger: &str, tell: &Tell) -> Result<()> {
    let mut out = stream.try_clone()?;
    let mut stream = BufReader::with_capacity(1024, stream);
    bus::greet(&mut stream, &mut out)?;
    let mut name = Body::default();
    name.text("ori-term").list(8, |_| {});
    let mut session = Body::default();
    session.list(8, |list| {
        list.entry("handle_token").kind("s").text("ori_session");
        list.entry("session_handle_token").kind("s").text("ori");
    });
    // Older services know no names, and a program that is not installed has none: they say no
    // to the first, and go on without.
    let named = bus::call(NAMED, true, [SERVICE, PATH, "org.freedesktop.host.portal.Registry", "Register"], "sa{sv}", &name);
    let begun = bus::call(SESSION, true, [SERVICE, PATH, SHORTCUTS, "CreateSession"], "a{sv}", &session);
    out.write_all(&[bus::message("Hello", &[]), named, begun].concat())?;
    let mut bound = false;
    loop {
        match bus::read(&mut stream) {
            Ok(Heard::Refusal { to: SESSION | BIND }) => bail!("desktop does not allow global shortcuts; add one for `ori-term --dropdown` in its settings"),
            Ok(Heard::Signal { member, body }) if member == "Response" => {
                ensure!(bus::number(&body) == Some(0), "the desktop denied the request");
                if let Some(handle) = bus::entry(&body, "session_handle").filter(|_| !bound) {
                    bound = true;
                    let mut bind = Body::default();
                    bind.text(&handle).list(8, |list| {
                        list.entry(ID).list(8, |list| {
                            list.entry("description").kind("s").text("Show or hide quick terminal");
                            list.entry("preferred_trigger").kind("s").text(trigger);
                        });
                    });
                    bind.text("").list(8, |list| {
                        list.entry("handle_token").kind("s").text("ori_bind");
                    });
                    out.write_all(&bus::call(BIND, true, [SERVICE, PATH, SHORTCUTS, "BindShortcuts"], "oa(sa{sv})sa{sv}", &bind))?;
                }
            }
            Ok(Heard::Signal { member, body }) if member == "Activated" => tell(Ok(bus::entry(&body, "activation_token"))),
            Ok(_) => {}
            // Ours to end, or the desktop's.
            Err(_) => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_names_that_desktops_know() {
        let named = |keys| trigger(Chord::parse(keys).unwrap());
        assert_eq!(named("f12").unwrap(), "F12");
        assert_eq!(named("ctrl+`").unwrap(), "CTRL+grave");
        assert_eq!(named("super+shift+T").unwrap(), "SHIFT+LOGO+t");
        assert_eq!(named("alt+page_up").unwrap(), "ALT+Page_Up");
        assert_eq!(named("ctrl+é"), None);
        assert_eq!(symbol(Key::Named(Named::F1)).unwrap().1, 0xffbe);
    }
}
