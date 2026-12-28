//! The desktop's service for notifications, on its message bus. One thread listens to it. It
//! begins with the first notification and sleeps between, and if there is no service, the
//! window never waits for one.

use super::bus::{self, Body, Heard};
use crate::system::Notified as News;
use anyhow::{Context, Result, bail};
use ori_vt::picture;
use ori_vt::terminal::{Notice, Urgency};
use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const CHANGES: &str = "type='signal',sender='org.freedesktop.Notifications',path='/org/freedesktop/Notifications'";
/// The bus takes a message at once, or something is wrong with it.
const PATIENCE: Duration = Duration::from_millis(200);
/// The number of the first call to the service.
const ABILITIES: u32 = 3;
/// The longest side of an icon that a program sent.
const MOST_ICON: u32 = 512;

#[derive(Default)]
struct Entry {
    /// As the service calls it, once it has answered.
    id: Option<u32>,
    /// What came meanwhile.
    next: Option<Notice>,
    closed: bool,
    token: Option<String>,
}

#[derive(Default)]
struct Shared {
    /// None until the service has said what it can do.
    out: Option<UnixStream>,
    markup: bool,
    /// The service or the bus went away, and nobody reads any more.
    gone: bool,
    serial: u32,
    asked: HashMap<u32, u64>,
    entries: HashMap<u64, Entry>,
}

impl Shared {
    fn send(&mut self, member: &str, signature: &str, body: &Body) -> u32 {
        self.serial += 1;
        let call = bus::call(self.serial, true, [SERVICE, PATH, SERVICE, member], signature, body);
        // One that fails is noticed by the thread, whose reading ends then.
        let _ = self.out.as_mut().map(|out| out.write_all(&call));
        self.serial
    }

    fn show(&mut self, key: u64, notice: Notice) {
        let entry = self.entries.entry(key).or_default();
        entry.closed = false;
        let asked = self.asked.values().any(|k| *k == key);
        if self.out.is_none() || asked {
            entry.next = Some(notice);
            return;
        }
        let body = told(&notice, entry.id.unwrap_or(0), self.markup);
        let serial = self.send("Notify", "susssasa{sv}i", &body);
        self.asked.insert(serial, key);
    }

    /// Says whether it is over at once, as the service never heard of it.
    fn close(&mut self, key: u64) -> bool {
        let asked = self.asked.values().any(|k| *k == key);
        let Some(entry) = self.entries.get_mut(&key) else { return true };
        entry.closed = true;
        entry.next = None;
        match entry.id {
            Some(id) => {
                self.send("CloseNotification", "u", Body::default().number(id));
            }
            None if !asked => {
                self.entries.remove(&key);
                return true;
            }
            None => {}
        }
        false
    }

    /// The service took one and calls it by a number.
    fn taken(&mut self, serial: u32, id: Option<u32>) -> Option<News> {
        let key = self.asked.remove(&serial)?;
        let entry = self.entries.get_mut(&key)?;
        if id.is_none() {
            self.entries.remove(&key);
            return Some(News::Ended { key });
        }
        entry.id = id;
        if entry.closed {
            self.close(key);
        } else if let Some(next) = entry.next.take() {
            self.show(key, next);
        }
        None
    }

    fn signal(&mut self, member: &str, body: &[u8]) -> Option<News> {
        let id = bus::number(body)?;
        // Those of other apps are heard of too.
        let key = *self.entries.iter().find(|(_, e)| e.id == Some(id))?.0;
        match member {
            "ActivationToken" => {
                self.entries.get_mut(&key)?.token = bus::text(body.get(4..)?);
                None
            }
            "ActionInvoked" => {
                let action = bus::text(body.get(4..)?)?;
                let token = self.entries.get_mut(&key)?.token.take();
                Some(News::Clicked { key, button: action.parse().ok(), token })
            }
            "NotificationClosed" => {
                self.entries.remove(&key);
                Some(News::Ended { key })
            }
            _ => None,
        }
    }
}

/// The names that every terminal knows, as the desktop calls them. Any other must be a name:
/// a path would have the desktop open a file for a program that may be on another machine.
fn icon(name: &str) -> Option<&str> {
    Some(match name {
        "error" => "dialog-error",
        "warn" | "warning" => "dialog-warning",
        "info" => "dialog-information",
        "question" => "dialog-question",
        "help" => "help-browser",
        "file-manager" => "system-file-manager",
        "system-monitor" => "utilities-system-monitor",
        "text-editor" => "accessories-text-editor",
        name => return (!name.is_empty() && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))).then_some(name),
    })
}

/// The names that every terminal knows, as themes of sounds call them.
fn sound(name: &str) -> Option<&'static str> {
    Some(match name {
        "error" => "dialog-error",
        "warn" | "warning" => "dialog-warning",
        "info" => "dialog-information",
        "question" => "dialog-question",
        _ => return None,
    })
}

fn told(notice: &Notice, replaces: u32, markup: bool) -> Body {
    // It is plain text, and the service may read tags in it: links, and pictures from anywhere.
    let body = if markup { notice.body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") } else { notice.body.clone() };
    let mut out = Body::default();
    let shown = notice.icons.iter().map(String::as_str).chain([notice.app.as_str()]).find_map(icon);
    let badge = notice.badges.iter().map(String::as_str).find_map(icon);
    out.text(env!("ORI_NAME")).number(replaces).text(badge.or(shown).unwrap_or("ori-term")).text(&notice.title).text(&body);
    out.list(4, |out| {
        // The name of the first is not shown: it is a click on the whole.
        out.text("default").text("Show pane");
        for (n, button) in notice.buttons.iter().enumerate() {
            out.text(&(n + 1).to_string()).text(button);
        }
    });
    out.list(8, |out| {
        let urgency = match notice.urgency {
            Urgency::Low => 0,
            Urgency::Normal => 1,
            Urgency::Critical => 2,
        };
        out.entry("urgency").kind("y").byte(urgency);
        out.entry("desktop-entry").kind("s").text("ori-term");
        if notice.sound == "silent" {
            out.entry("suppress-sound").kind("b").number(1);
        } else if let Some(name) = sound(&notice.sound) {
            out.entry("sound-name").kind("s").text(name);
        }
        if let Some(p) = notice.picture.as_ref().and_then(|p| picture::small(p, MOST_ICON).ok()) {
            // Its size, the bytes of a row, that it can be clear, bits and channels.
            out.entry("image-data").kind("(iiibiiay)").picture([p.width, p.height, 4 * p.width, 1, 8, 4], &p.data);
        } else if let Some(name) = shown.filter(|_| badge.is_some()) {
            out.entry("image-path").kind("s").text(name);
        }
    });
    out.number(notice.stays.map_or(u32::MAX, |ms| ms.min(i32::MAX as u32)));
    out
}

pub struct Service {
    tell: Arc<dyn Fn(News) + Send + Sync>,
    shared: Option<Arc<Mutex<Shared>>>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Service {
    pub fn new(tell: impl Fn(News) + Send + Sync + 'static) -> Self {
        Self { tell: Arc::new(tell), shared: None }
    }

    /// Shows one, in place of what has the same key.
    pub fn show(&mut self, key: u64, notice: Notice) {
        let running = self.shared.as_ref().filter(|s| !lock(s).gone).cloned();
        let shared = running.unwrap_or_else(|| self.begin(bus::connect));
        lock(&shared).show(key, notice);
    }

    pub fn close(&mut self, key: u64) {
        let over = self.shared.as_ref().is_none_or(|shared| lock(shared).close(key));
        if over {
            (self.tell)(News::Ended { key });
        }
    }

    fn begin(&mut self, connect: impl FnOnce() -> Result<UnixStream> + Send + 'static) -> Arc<Mutex<Shared>> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        self.shared = Some(shared.clone());
        let (theirs, tell) = (shared.clone(), self.tell.clone());
        let run = move || {
            // No service is no fault: nothing is shown then.
            let _ = connect().and_then(|stream| serve(stream, &theirs, &*tell));
            let left: Vec<u64> = {
                let mut shared = lock(&theirs);
                (shared.out, shared.gone) = (None, true);
                shared.entries.drain().map(|(key, _)| key).collect()
            };
            left.into_iter().for_each(|key| tell(News::Ended { key }));
        };
        let _ = std::thread::Builder::new().name("notices".into()).stack_size(1 << 17).spawn(run);
        shared
    }
}

fn serve(stream: UnixStream, shared: &Mutex<Shared>, tell: &dyn Fn(News)) -> Result<()> {
    let mut out = stream.try_clone()?;
    out.set_write_timeout(Some(PATIENCE))?;
    let mut stream = BufReader::with_capacity(1024, stream);
    bus::greet(&mut stream, &mut out)?;
    let hello = bus::message("Hello", &[]);
    let hear = bus::message("AddMatch", &[CHANGES]);
    let ask = bus::call(ABILITIES, true, [SERVICE, PATH, SERVICE, "GetCapabilities"], "", &Body::default());
    out.write_all(&[hello, hear, ask].concat())?;
    loop {
        let news = match bus::read(&mut stream)? {
            Heard::Answer { to: ABILITIES, body } => {
                let mut shared = lock(shared);
                shared.markup = body.windows(11).any(|w| w == b"body-markup");
                shared.serial = ABILITIES;
                shared.out = Some(out.try_clone().context("connection to the desktop session bus was lost")?);
                let waiting: Vec<(u64, Notice)> = shared.entries.iter_mut().filter_map(|(key, e)| Some((*key, e.next.take()?))).collect();
                waiting.into_iter().for_each(|(key, notice)| shared.show(key, notice));
                None
            }
            Heard::Refusal { to: ABILITIES } => bail!("Notifications cannot be shown because the desktop has no notification service. Install or start one to see them."),
            Heard::Answer { to, body } => lock(shared).taken(to, bus::number(&body)),
            Heard::Refusal { to } => lock(shared).taken(to, None),
            Heard::Signal { member, body } => lock(shared).signal(&member, &body),
            Heard::Other => None,
        };
        news.into_iter().for_each(tell);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, Read};
    use std::sync::mpsc::channel;

    /// A message as the service would send it.
    fn said(kind: u8, to: u32, member: &str, body: &Body) -> Vec<u8> {
        let mut out = bus::call(9, true, ["a.b", "/a", "a.b", member], "u", body);
        out[1] = kind;
        if kind == 2 {
            // An answer names the call instead of itself.
            let mut head = Body::default();
            head.byte(b'l').byte(2).byte(0).byte(1);
            let mut fields = Body::default();
            fields.byte(5).kind("u").number(to);
            head.number(body.bytes().len() as u32).number(9).number(fields.bytes().len() as u32);
            out = [head.bytes(), fields.bytes(), body.bytes()].concat();
        }
        out
    }

    /// The name, the number and the arguments of the next call.
    fn call(from: &mut impl Read) -> (u32, Vec<u8>) {
        let mut head = [0; 16];
        from.read_exact(&mut head).unwrap();
        let long = |at: usize| bus::number(&head[at..]).unwrap() as usize;
        let mut rest = vec![0; long(12).next_multiple_of(8) + long(4)];
        from.read_exact(&mut rest).unwrap();
        (long(8) as u32, rest.split_off(long(12).next_multiple_of(8)))
    }

    #[test]
    fn the_service_hears_of_each_and_we_of_every_end() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (tell, news) = channel();
        let mut service = Service::new(move |n| drop(tell.send(n)));
        let shared = service.begin(|| Ok(ours));
        // Before the service has answered, one is shown and another taken back.
        service.show(1, Notice::new("<b>", "a <img> & b"));
        service.show(2, Notice::new("gone", ""));
        service.close(2);
        assert_eq!(news.recv().unwrap(), News::Ended { key: 2 });

        let (mut out, mut stream) = (theirs.try_clone().unwrap(), BufReader::new(theirs));
        let mut line = String::new();
        stream.read_line(&mut line).unwrap();
        out.write_all(b"OK 1\r\n").unwrap();
        stream.read_line(&mut line).unwrap();
        assert!(line.ends_with("BEGIN\r\n"));
        let (_, _, (ask, _)) = (call(&mut stream), call(&mut stream), call(&mut stream));
        out.write_all(&said(2, ask, "", Body::default().list(4, |out| {
            out.text("body-markup");
        }))).unwrap();

        let (to, first) = call(&mut stream);
        let has = |body: &[u8], text: &str| body.windows(text.len()).any(|w| w == text.as_bytes());
        assert!(has(&first, "<b>\0") && has(&first, "a &lt;img&gt; &amp; b\0"));
        // Of what comes before the answer, only the last goes out, in the place of the first.
        (0..100).for_each(|n| service.show(1, Notice::new(&format!("n{n}"), "")));
        out.write_all(&said(2, to, "", Body::default().number(77))).unwrap();
        let (to, next) = call(&mut stream);
        // Behind the name of the app, which has its length before it and a zero at its end.
        let replaces = (4 + env!("ORI_NAME").len() + 1).next_multiple_of(4);
        assert!(has(&next, "n99\0") && next[replaces..].starts_with(&77u32.to_le_bytes()));
        out.write_all(&said(2, to, "", Body::default().number(77))).unwrap();

        // Somebody else's is not ours.
        out.write_all(&said(4, 0, "ActionInvoked", Body::default().number(5).text("default"))).unwrap();
        out.write_all(&said(4, 0, "ActivationToken", Body::default().number(77).text("let me"))).unwrap();
        out.write_all(&said(4, 0, "ActionInvoked", Body::default().number(77).text("2"))).unwrap();
        assert_eq!(news.recv().unwrap(), News::Clicked { key: 1, button: Some(2), token: Some("let me".into()) });
        // The service goes away with one on show.
        drop((out, stream));
        assert_eq!(news.recv().unwrap(), News::Ended { key: 1 });
        assert!(lock(&shared).gone);
    }

    #[test]
    fn an_icon_and_a_sound_go_to_the_service() {
        // One white pixel.
        const PNG: &[u8] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x01\x00\x00\x00\x01\x08\x00\x00\x00\x00\x3a\x7e\x9b\x55\x00\x00\x00\x0a\x49\x44\x41\x54\x78\x9c\x63\xf8\x0f\x00\x01\x01\x01\x00\xb1\x38\xf6\x14\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";
        let has = |notice: &Notice, what: &[u8]| told(notice, 0, false).bytes().windows(what.len()).any(|w| w == what);
        let mut notice = Notice { picture: Some(PNG.into()), sound: "warn".into(), icons: vec!["info".into()], ..Notice::new("x", "") };
        assert!(has(&notice, b"dialog-warning\0") && has(&notice, b"dialog-information\0"));
        assert!(has(&notice, b"(iiibiiay)\0") && has(&notice, &[4, 0, 0, 0, 255, 255, 255, 255]));
        // The program's own icon stands beside that of the news.
        (notice.picture, notice.badges) = (Some(b"none".as_slice().into()), vec!["foo".into()]);
        assert!(!has(&notice, b"image-data") && has(&notice, b"image-path") && has(&notice, b"foo\0"));
    }

    #[test]
    fn a_program_names_no_file() {
        assert_eq!(icon("error"), Some("dialog-error"));
        assert_eq!(icon("org.kde.dolphin"), Some("org.kde.dolphin"));
        for bad in ["/etc/passwd", "file:///x", "../x", ".hidden", ""] {
            assert_eq!(icon(bad), None);
        }
    }
}
