//! Whether a screen reader or the like is on, whether the desktop is light, where it
//! has the buttons of windows and which fonts it is set to, as it says on its message bus. The library that talks to readers would ask too, but at the price of
//! three threads, two wake-ups a second and 3 MB; this is one thread that sleeps.

use crate::buttons::Order;
use anyhow::{Context, Result, ensure};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixStream};

const CHANGES: [&str; 5] = [
    "type='signal',sender='org.a11y.Bus',path='/org/a11y/bus',interface='org.freedesktop.DBus.Properties'",
    // It may be started later than we are.
    "type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.a11y.Bus'",
    "type='signal',sender='org.freedesktop.portal.Desktop',member='SettingChanged',arg0='org.freedesktop.appearance'",
    "type='signal',sender='org.freedesktop.portal.Desktop',member='SettingChanged',arg0='org.gnome.desktop.wm.preferences'",
    "type='signal',sender='org.freedesktop.portal.Desktop',member='SettingChanged',arg0='org.gnome.desktop.interface'",
];
/// How many questions are asked at once.
const QUESTIONS: u32 = 5;
/// The number of the first one.
const FIRST: u32 = 2;
/// Nothing we asked for comes near this.
const LONGEST: usize = 1 << 16;

#[derive(Debug, Clone, PartialEq)]
pub enum Desktop {
    /// A reader is there, or none.
    Reader(bool),
    /// The desktop is light, or dark.
    Light(bool),
    /// Nobody there knows whether it is light.
    Unknown,
    /// Where the buttons are.
    Buttons(Order),
    /// Its font for interfaces, as GTK writes one.
    Interface(String),
    /// The one whose letters are all as wide.
    Fixed(String),
}

/// Tells how the desktop is at first, then whenever a reader comes or goes, the desktop
/// turns light or dark, the buttons move or a font is chosen, until told that nobody listens. No reader is told of
/// before there is one, and without a bus there is nothing to tell.
pub fn watch(mut tell: impl FnMut(Desktop) -> bool + Send + 'static) {
    let run = move || {
        let mut last = [Some(Desktop::Reader(false)), None, None, None, None];
        // No bus is no fault: there are no readers without one.
        let _ = connect().and_then(|stream| {
            listen(stream, |now| {
                let kind = match now {
                    Desktop::Reader(_) => 0,
                    Desktop::Light(_) | Desktop::Unknown => 1,
                    Desktop::Buttons(_) => 2,
                    Desktop::Interface(_) => 3,
                    Desktop::Fixed(_) => 4,
                };
                last[kind].replace(now.clone()).as_ref() == Some(&now) || tell(now)
            })
        });
    };
    let _ = std::thread::Builder::new().name("desktop".into()).stack_size(1 << 16).spawn(run);
}

pub fn connect() -> Result<UnixStream> {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    for one in address.split(';').filter_map(|a| a.strip_prefix("unix:")) {
        for (key, value) in one.split(',').filter_map(|p| p.split_once('=')) {
            let stream = match key {
                "path" => UnixStream::connect(value),
                "abstract" => SocketAddr::from_abstract_name(value).and_then(|a| UnixStream::connect_addr(&a)),
                _ => continue,
            };
            if let Ok(stream) = stream {
                return Ok(stream);
            }
        }
    }
    let folder = std::env::var_os("XDG_RUNTIME_DIR").context("desktop session bus is not available")?;
    Ok(UnixStream::connect(std::path::Path::new(&folder).join("bus"))?)
}

/// Says who we are, as the bus wants it before anything else.
pub fn greet(stream: &mut impl BufRead, out: &mut impl Write) -> Result<()> {
    let user: String = std::fs::metadata("/proc/self")?.uid().to_string().bytes().map(|b| format!("{b:02x}")).collect();
    out.write_all(format!("\0AUTH EXTERNAL {user}\r\n").as_bytes())?;
    let mut answer = String::new();
    stream.take(512).read_line(&mut answer)?;
    ensure!(answer.starts_with("OK "), "desktop session bus rejected the app with {answer}");
    Ok(out.write_all(b"BEGIN\r\n")?)
}

fn listen(stream: UnixStream, mut heard: impl FnMut(Desktop) -> bool) -> Result<()> {
    let mut out = stream.try_clone()?;
    let mut stream = BufReader::with_capacity(1024, stream);
    greet(&mut stream, &mut out)?;
    // Most answers are told apart by what is in them, but a bus refuses a second question to the same
    // program while one of that number waits. No service is started for this: who is not there
    // needs no answer.
    let ask = |number, to, path, interface, member, words: &[&str]| call(number, false, [to, path, interface, member], "ss", &strings(words));
    let questions = |first: u32| {
        let reader = ask(first, "org.a11y.Bus", "/org/a11y/bus", "org.freedesktop.DBus.Properties", "Get", &["org.a11y.Status", "IsEnabled"]);
        // Newer portals have another name for it, and all know this one.
        let set = |number, of, name| ask(number, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings", "Read", &[of, name]);
        // The first window waits for the third, so that it has the ones before as well. It
        // begins with the fonts that it knows. Plasma answers by these names too.
        [
            reader,
            set(first + 1, "org.gnome.desktop.wm.preferences", "button-layout"),
            set(first + 2, "org.freedesktop.appearance", "color-scheme"),
            set(first + 3, "org.gnome.desktop.interface", "font-name"),
            set(first + 4, "org.gnome.desktop.interface", "monospace-font-name"),
        ]
        .concat()
    };
    let mut next = FIRST;
    let mut first = message("Hello", &[]);
    CHANGES.iter().for_each(|rule| first.extend(message("AddMatch", &[rule])));
    first.extend(questions(next));
    out.write_all(&first)?;
    loop {
        match read(&mut stream)? {
            // What changed is not in every signal, so it is asked for again.
            Heard::Signal { .. } => {
                next += QUESTIONS;
                out.write_all(&questions(next))?;
            }
            Heard::Refusal { to } if to == next + 2 && !heard(Desktop::Unknown) => return Ok(()),
            Heard::Answer { to, body } if value(to, &body).is_some_and(|news| !heard(news)) => return Ok(()),
            _ => {}
        }
    }
}

/// What an answer to one of the questions says. Those to other calls hold no such value.
fn value(to: u32, body: &[u8]) -> Option<Desktop> {
    let which = to.checked_sub(FIRST).map(|n| n % QUESTIONS);
    match body.len() {
        8 if body.starts_with(b"\x01b\0") => Some(Desktop::Reader(number(&body[4..])? != 0)),
        // A value in a value: 1 is dark, 2 is light, and else there is no preference.
        12 if body.starts_with(b"\x01v\0\x01u\0") => Some(Desktop::Light(number(&body[8..])? == 2)),
        _ if body.starts_with(b"\x01v\0\x01s\0") => {
            let text = text(body.get(8..)?)?;
            Some(match which {
                Some(3) => Desktop::Interface(text),
                Some(4) => Desktop::Fixed(text),
                _ => Desktop::Buttons(Order::parse(&text)),
            })
        }
        _ => None,
    }
}

#[derive(Debug, PartialEq)]
pub enum Heard {
    /// To the call of this number.
    Answer { to: u32, body: Vec<u8> },
    Refusal { to: u32 },
    Signal { member: String, body: Vec<u8> },
    Other,
}

/// The number that some bytes begin with.
pub fn number(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
}

/// The text that some bytes begin with.
pub fn text(bytes: &[u8]) -> Option<String> {
    let text = bytes.get(4..)?.get(..number(bytes)? as usize)?;
    Some(String::from_utf8_lossy(text).into_owned())
}

/// The text by a name in a list of named values. A body begins where eight divides.
pub fn entry(body: &[u8], name: &str) -> Option<String> {
    let name = [name.as_bytes(), b"\0\x01s\0"].concat();
    let after = body.windows(name.len()).position(|w| w == name)? + name.len();
    text(body.get(after.next_multiple_of(4)..)?)
}

/// Reads one message. A bus passes on the order of bytes of who sent it, and all that are
/// asked here run on this machine.
pub fn read(stream: &mut impl Read) -> Result<Heard> {
    let mut head = [0; 16];
    stream.read_exact(&mut head)?;
    ensure!(head[0] == b'l' || cfg!(target_endian = "big"), "the bus speaks another way");
    let long = |at: usize| number(&head[at..]).unwrap_or(0) as usize;
    let (length, fields) = (long(4), long(12));
    ensure!(length <= LONGEST && fields <= LONGEST, "the bus sent too much");
    let mut rest = vec![0; fields.next_multiple_of(8) + length];
    stream.read_exact(&mut rest)?;
    let body = rest.split_off(fields.next_multiple_of(8));
    let (mut to, mut member, mut at) = (0, String::new(), 0);
    // Each field begins at a multiple of eight: its number, and its value after the type.
    while let Some(&[code, 1, kind, 0]) = rest.get(at..at + 4) {
        let value = &rest[at + 4..];
        at += 4 + match kind {
            b'u' => 4,
            b'g' => value.first().map_or(1, |n| *n as usize + 2),
            _ => number(value).map_or(4, |n| n as usize + 5),
        };
        match code {
            3 => member = text(value).unwrap_or_default(),
            5 => to = number(value).unwrap_or(0),
            _ => {}
        }
        at = at.next_multiple_of(8);
    }
    Ok(match head[1] {
        2 => Heard::Answer { to, body },
        3 => Heard::Refusal { to },
        4 => Heard::Signal { member, body },
        _ => Heard::Other,
    })
}

/// The arguments of a call, each put where the bus looks for it.
#[derive(Default)]
pub struct Body(Vec<u8>);

impl Body {
    #[cfg(test)]
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    fn align(&mut self, to: usize) {
        self.0.resize(self.0.len().next_multiple_of(to), 0);
    }

    pub fn byte(&mut self, byte: u8) -> &mut Self {
        self.0.push(byte);
        self
    }

    pub fn number(&mut self, number: u32) -> &mut Self {
        self.align(4);
        self.0.extend(number.to_le_bytes());
        self
    }

    pub fn text(&mut self, text: &str) -> &mut Self {
        self.number(text.len() as u32);
        self.0.extend(text.as_bytes());
        self.byte(0)
    }

    /// The type of the value that follows.
    pub fn kind(&mut self, kind: &str) -> &mut Self {
        self.0.push(kind.len() as u8);
        self.0.extend(kind.as_bytes());
        self.byte(0)
    }

    /// The name of a value in a list of such.
    pub fn entry(&mut self, name: &str) -> &mut Self {
        self.align(8);
        self.text(name)
    }

    /// Whole bytes, and numbers before them, as one value.
    pub fn picture(&mut self, numbers: [u32; 6], bytes: &[u8]) -> &mut Self {
        self.align(8);
        for number in numbers {
            self.number(number);
        }
        self.number(bytes.len() as u32);
        self.0.extend(bytes);
        self
    }

    /// A list whose items begin at multiples of `align`.
    pub fn list(&mut self, align: usize, fill: impl FnOnce(&mut Self)) -> &mut Self {
        self.number(0);
        let length = self.0.len();
        self.align(align);
        let begin = self.0.len();
        fill(self);
        let filled = (self.0.len() - begin) as u32;
        self.0[length - 4..length].copy_from_slice(&filled.to_le_bytes());
        self
    }
}

fn strings(words: &[&str]) -> Body {
    let mut body = Body::default();
    words.iter().for_each(|w| {
        body.text(w);
    });
    body
}

/// A call to the bus itself, with nothing but strings.
pub fn message(member: &str, words: &[&str]) -> Vec<u8> {
    call(1, false, ["org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", member], &"s".repeat(words.len()), &strings(words))
}

/// A call: its number, whether a service may be started for it, to whom, on which path,
/// interface and name, the types of its arguments, and these.
pub fn call(number: u32, starts: bool, [to, path, interface, member]: [&str; 4], types: &str, body: &Body) -> Vec<u8> {
    let mut fields = Body::default();
    for (code, kind, text) in [(1, "o", path), (2, "s", interface), (3, "s", member), (6, "s", to)] {
        fields.align(8);
        fields.byte(code).kind(kind).text(text);
    }
    if !types.is_empty() {
        fields.align(8);
        fields.byte(8).kind("g").kind(types);
    }
    let mut out = Body(vec![b'l', 1, if starts { 0 } else { 2 }, 1]);
    out.number(body.0.len() as u32).number(number).number(fields.0.len() as u32);
    out.0.extend(&fields.0);
    out.align(8);
    out.0.extend(&body.0);
    out.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads one call and gives its bytes.
    fn call(stream: &mut impl Read) -> Vec<u8> {
        let mut head = [0; 16];
        stream.read_exact(&mut head).unwrap();
        let number = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap()) as usize;
        let mut rest = vec![0; number(12).next_multiple_of(8) + number(4)];
        stream.read_exact(&mut rest).unwrap();
        [&head[..], &rest].concat()
    }

    /// An answer to the call of a number.
    fn answer_to(number: u8, body: &[u8]) -> Vec<u8> {
        let mut answer = answer(2, b"");
        answer[4..8].copy_from_slice(&(body.len() as u32).to_le_bytes());
        answer[12] = 8;
        answer.extend([5, 1, b'u', 0, number, 0, 0, 0]);
        [&answer, body].concat()
    }

    fn answer(kind: u8, body: &[u8]) -> Vec<u8> {
        [&[b'l', kind, 0, 1], &(body.len() as u32).to_le_bytes()[..], &[1, 0, 0, 0, 0, 0, 0, 0], body].concat()
    }

    #[test]
    fn a_reader_that_comes_and_a_desktop_that_turns_light_are_heard_of() {
        let (ours, mut bus) = UnixStream::pair().unwrap();
        let mut told = Vec::new();
        let server = std::thread::spawn(move || {
            let mut stream = BufReader::new(bus.try_clone().unwrap());
            let mut line = String::new();
            stream.read_line(&mut line).unwrap();
            assert!(line.starts_with("\0AUTH EXTERNAL "));
            bus.write_all(b"OK 1234\r\n").unwrap();
            line.clear();
            stream.read_line(&mut line).unwrap();
            assert_eq!(line, "BEGIN\r\n");
            let calls: Vec<_> = (0..11).map(|_| call(&mut stream)).collect();
            let number = |c: &[u8]| u32::from_le_bytes(c[8..12].try_into().unwrap());
            assert_eq!(calls[6..].iter().map(|c| number(c)).collect::<Vec<_>>(), [2, 3, 4, 5, 6], "a bus refuses one that has the number of another");
            let has = |c: &[u8], text: &str| c.windows(text.len()).any(|w| w == text.as_bytes());
            assert!(has(&calls[0], "Hello") && has(&calls[1], "Properties") && has(&calls[2], "NameOwnerChanged") && has(&calls[3], "SettingChanged") && has(&calls[4], "wm.preferences") && has(&calls[5], "desktop.interface"));
            assert!(has(&calls[6], "IsEnabled") && has(&calls[7], "button-layout") && has(&calls[8], "color-scheme") && has(&calls[9], "font-name") && has(&calls[10], "monospace-font-name"));
            for value in [0, 1, 0] {
                bus.write_all(&answer(4, b"")).unwrap();
                assert!(has(&call(&mut stream), "IsEnabled") && has(&call(&mut stream), "button-layout") && has(&call(&mut stream), "color-scheme"));
                assert!(has(&call(&mut stream), "font-name") && has(&call(&mut stream), "monospace-font-name"));
                bus.write_all(&answer(2, &[1, b'b', 0, 0, value, 0, 0, 0])).unwrap();
                bus.write_all(&answer(2, b"\x01v\0\x01s\0\0\0\x0c\0\0\0close:spacer\0")).unwrap();
                bus.write_all(&answer(2, &[1, b'v', 0, 1, b'u', 0, 0, 0, value * 2, 0, 0, 0])).unwrap();
            }
        });
        let result = listen(ours, |on| {
            told.push(on);
            true
        });
        server.join().unwrap();
        assert!(result.is_err(), "the bus has gone");
        assert_eq!(told, [false, true, false].map(|on| [Desktop::Reader(on), Desktop::Buttons(Order::parse("close:")), Desktop::Light(on)]).concat());
    }

    #[test]
    fn a_desktop_that_cannot_say_whether_it_is_light_is_not_waited_for() {
        let (ours, mut bus) = UnixStream::pair().unwrap();
        bus.write_all(b"OK 1234\r\n").unwrap();
        let mut refusal = answer(3, b"");
        // To the third question, in the one field that names a call.
        refusal[12] = 8;
        refusal.extend([5, 1, b'u', 0, 4, 0, 0, 0]);
        bus.write_all(&refusal).unwrap();
        let mut told = Vec::new();
        listen(ours, |on| {
            told.push(on);
            false
        })
        .unwrap();
        assert_eq!(told, [Desktop::Unknown]);
    }

    #[test]
    fn a_font_is_told_from_the_buttons_by_the_question() {
        let (ours, mut bus) = UnixStream::pair().unwrap();
        bus.write_all(b"OK 1234\r\n").unwrap();
        let font = b"\x01v\0\x01s\0\0\0\x08\0\0\0Inter 11\0";
        // The last two are of a later round.
        for number in [5, 6, 10, 11] {
            bus.write_all(&answer_to(number, font)).unwrap();
        }
        bus.write_all(&answer_to(3, b"\x01v\0\x01s\0\0\0\x06\0\0\0close:\0")).unwrap();
        let mut told = Vec::new();
        listen(ours, |now| {
            told.push(now);
            told.len() < 5
        })
        .unwrap();
        let fonts = [Desktop::Interface("Inter 11".into()), Desktop::Fixed("Inter 11".into())];
        assert_eq!(told, [&fonts[..], &fonts, &[Desktop::Buttons(Order::parse("close:"))]].concat());
    }

    #[test]
    fn a_bus_that_sends_too_much_is_left() {
        let mut huge = answer(2, b"");
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read(&mut &huge[..]).is_err());
        assert_eq!(read(&mut &answer(3, b"no such name")[..]).unwrap(), Heard::Refusal { to: 0 });
        assert_eq!(read(&mut &answer(1, b"")[..]).unwrap(), Heard::Other);
    }
}
