//! Keeps the app from waiting for an input method without an end. This file is not winit's: see
//! the README next to `Cargo.toml`.
//!
//! libX11 talks to an input method by asking and then waiting for the answer, in `XIfEvent` and
//! without a limit. One that ends or stands still before it has answered keeps the thread for
//! ever. So a thread with a connection of its own, on which nothing of Xlib is used, first asks
//! an input method that was announced whether it answers, and only then is it opened. As it may
//! still go after that, calls to it have a limit: when that is over, the same thread sends the
//! event libX11 waits for, with nothing in it, and libX11 takes that as a refusal.

use std::cell::Cell;
use std::error::Error;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use calloop::ping::Ping;
use rustix::event::{poll, PollFd, PollFlags};
use rustix::time::{
    timerfd_create, timerfd_settime, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags,
    Timespec,
};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _,
    CreateWindowAux, EventMask, SelectionNotifyEvent, Window, WindowClass, SELECTION_NOTIFY_EVENT,
};
use x11rb::protocol::Event;

/// How long a call to an input method may take.
const LIMIT: Duration = Duration::from_secs(1);
/// The same for one that is known to be gone and is only let go of.
const LEAVING: Duration = Duration::from_millis(10);
/// One call may wait several times.
const AGAIN: Duration = Duration::from_millis(50);
/// How often one is opened that then stops answering, as each time may take a whole limit.
/// They all come back when one is announced, or if one had worked for as long as `PROVEN`.
const TRIES: u32 = 3;
const PROVEN: Duration = Duration::from_secs(60);

struct Shared {
    /// Runs while a call is under way.
    timer: OwnedFd,
    /// The limit was over, and what libX11 waited for was sent.
    refused: AtomicBool,
    /// None is open, so the next that is announced is asked.
    wanted: AtomicBool,
    /// One has answered.
    answers: AtomicBool,
    /// How often one was opened since the last was announced.
    tries: AtomicU32,
}

pub(crate) struct Watch {
    shared: Arc<Shared>,
    /// Has the thread look anew. It ends when this is closed.
    look: UnixStream,
    depth: Rc<Cell<u32>>,
    leaving: Cell<bool>,
    /// When the one that is open now was opened.
    since: Cell<Option<Instant>>,
}

/// As long as it is there, waiting has a limit.
pub(crate) struct Limit {
    shared: Arc<Shared>,
    depth: Rc<Cell<u32>>,
}

impl Drop for Limit {
    fn drop(&mut self) {
        self.depth.set(self.depth.get() - 1);
        if self.depth.get() == 0 {
            set(&self.shared.timer, Duration::ZERO);
        }
    }
}

fn set(timer: &OwnedFd, first: Duration) {
    let spec = |d: Duration| Timespec {
        tv_sec: d.as_secs() as _,
        tv_nsec: d.subsec_nanos() as _,
    };
    let again = if first.is_zero() { Duration::ZERO } else { AGAIN };
    let spec = Itimerspec { it_interval: spec(again), it_value: spec(first) };
    let _ = timerfd_settime(timer, TimerfdTimerFlags::empty(), &spec);
}

/// The input method that `XMODIFIERS` names, with an empty name for any there is. None if only
/// what is built into libX11 is wanted.
pub(crate) fn named(modifiers: Option<&str>) -> Option<String> {
    let name = modifiers?.split('@').find_map(|part| part.strip_prefix("im=")).unwrap_or("");
    (!matches!(name, "local" | "none")).then(|| name.into())
}

impl Watch {
    /// `base` and `mask` tell which windows are of the connection whose calls are watched.
    pub fn new(name: String, base: u32, mask: u32, wake: Ping) -> Result<Self, Box<dyn Error>> {
        let shared = Arc::new(Shared {
            timer: timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
            )?,
            refused: AtomicBool::new(false),
            wanted: AtomicBool::new(true),
            answers: AtomicBool::new(false),
            tries: AtomicU32::new(0),
        });
        let (look, told) = UnixStream::pair()?;
        let its = Arc::clone(&shared);
        std::thread::Builder::new().name("input method".into()).stack_size(256 << 10).spawn(
            move || {
                // Without it there is no input method, and dead keys go on working.
                if let Err(error) = watch(&its, told, &name, base, mask, wake) {
                    tracing::warn!("input methods are not watched any more: {error}");
                }
            },
        )?;
        Ok(Self {
            shared,
            look,
            depth: Rc::default(),
            leaving: Cell::new(false),
            since: Cell::new(None),
        })
    }

    pub fn limit(&self) -> Limit {
        if self.depth.get() == 0 {
            set(&self.shared.timer, if self.leaving.get() { LEAVING } else { LIMIT });
        }
        self.depth.set(self.depth.get() + 1);
        Limit { shared: Arc::clone(&self.shared), depth: Rc::clone(&self.depth) }
    }

    /// Whether a call since the last time was ended by the limit.
    pub fn refused(&self) -> bool {
        self.shared.refused.swap(false, Ordering::SeqCst)
    }

    /// Whether one is there to be opened. Says so once.
    pub fn answers(&self) -> bool {
        self.shared.answers.swap(false, Ordering::SeqCst)
    }

    /// The same, and it may be asked again.
    pub fn has_answer(&self) -> bool {
        self.shared.answers.load(Ordering::SeqCst)
    }

    /// Whether what is open now is gone, so that letting go of it takes no time.
    pub fn leaves(&self, leaving: bool) {
        self.leaving.set(leaving);
    }

    /// One is about to be opened. False if that has been done too often.
    pub fn tries(&self) -> bool {
        self.shared.tries.fetch_add(1, Ordering::SeqCst) < TRIES
    }

    pub fn has_one(&self) {
        self.shared.wanted.store(false, Ordering::SeqCst);
        self.since.set(Some(Instant::now()));
    }

    /// None is open, or not any more. If the last only stands still, it answers once it goes on.
    pub fn look(&self) {
        self.shared.wanted.store(true, Ordering::SeqCst);
        if self.since.take().is_some_and(|since| since.elapsed() >= PROVEN) {
            self.shared.tries.store(0, Ordering::SeqCst);
        }
        if self.shared.tries.load(Ordering::SeqCst) < TRIES {
            let _ = (&self.look).write(&[0]);
        }
    }
}

fn watch(
    shared: &Shared,
    mut told: UnixStream,
    name: &str,
    base: u32,
    mask: u32,
    wake: Ping,
) -> Result<(), Box<dyn Error>> {
    let (x, _) = x11rb::connect(None)?;
    // libX11 looks at the first screen too.
    let root = x.setup().roots[0].root;
    let own = x.generate_id()?;
    let (visual, only) = (x11rb::COPY_FROM_PARENT, WindowClass::INPUT_ONLY);
    let depth = x11rb::COPY_DEPTH_FROM_PARENT;
    x.create_window(depth, own, root, 0, 0, 1, 1, 0, only, visual, &CreateWindowAux::new())?;
    let atom = |name: &str| -> Result<Atom, Box<dyn Error>> {
        Ok(x.intern_atom(false, name.as_bytes())?.reply()?.atom)
    };
    let (servers, transport) = (atom("XIM_SERVERS")?, atom("TRANSPORT")?);
    let ends = [atom("_XIM_XCONNECT")?, atom("_XIM_PROTOCOL")?];
    // It is on no window, and libX11 looks for it on one.
    let nothing = atom("_ORI_TERM_NOTHING")?;
    let change = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
    x.change_window_attributes(root, &change)?;

    // Asks all that are announced, without waiting for an answer.
    let ask = || -> Result<(), Box<dyn Error>> {
        if !shared.wanted.load(Ordering::SeqCst) {
            return Ok(());
        }
        let known = x.get_property(false, root, servers, AtomEnum::ATOM, 0, 1024)?.reply()?;
        for server in known.value32().into_iter().flatten() {
            let Ok(called) = x.get_atom_name(server)?.reply() else { continue };
            let fits = match called.name.strip_prefix(b"@server=") {
                Some(called) => name.is_empty() || called == name.as_bytes(),
                None => false,
            };
            if fits && x.get_selection_owner(server)?.reply()?.owner != x11rb::NONE {
                x.convert_selection(own, server, transport, transport, x11rb::CURRENT_TIME)?;
            }
        }
        Ok(())
    };
    let refuse = || -> Result<(), Box<dyn Error>> {
        let send = |to: Window, event: [u8; 32]| x.send_event(false, to, EventMask::NO_EVENT, event);
        for window in x.query_tree(root)?.reply()?.children {
            if window & !mask != base {
                continue;
            }
            let Ok(size) = x.get_geometry(window)?.reply() else { continue };
            // Those of libX11 are of this size, and the app's have no use for it.
            if (size.width, size.height) == (1, 1) {
                // Without a mask it goes to whoever made the window.
                send(window, SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: x11rb::CURRENT_TIME,
                    requestor: window,
                    selection: nothing,
                    target: nothing,
                    property: x11rb::NONE,
                }.into())?;
                for end in ends {
                    let nothing = [0, nothing, 0, 0, 0];
                    send(window, ClientMessageEvent::new(32, window, end, nothing).into())?;
                }
            }
        }
        Ok(())
    };

    ask()?;
    loop {
        while let Some(event) = x.poll_for_event()? {
            match event {
                Event::PropertyNotify(event) if event.atom == servers => {
                    shared.tries.store(0, Ordering::SeqCst);
                    ask()?;
                },
                Event::SelectionNotify(event) if event.property != x11rb::NONE => {
                    let offers = x.get_property(true, own, event.property, AtomEnum::ANY, 0, 64)?;
                    let by_x = goes_by_x(&offers.reply()?.value);
                    if by_x && shared.wanted.load(Ordering::SeqCst) {
                        shared.answers.store(true, Ordering::SeqCst);
                        wake.ping();
                    }
                },
                _ => (),
            }
        }
        x.flush()?;
        let mut all = [
            PollFd::from_borrowed_fd(x.stream().as_fd(), PollFlags::IN),
            PollFd::from_borrowed_fd(told.as_fd(), PollFlags::IN),
            PollFd::from_borrowed_fd(shared.timer.as_fd(), PollFlags::IN),
        ];
        match poll(&mut all, -1) {
            Err(rustix::io::Errno::INTR) => continue,
            result => result?,
        };
        let [_, looks, over] = all.map(|one| !one.revents().is_empty());
        if looks {
            if told.read(&mut [0; 64])? == 0 {
                return Ok(());
            }
            ask()?;
        }
        // If the call has ended in between, the timer has too, and there is nothing to read.
        if over && rustix::io::read(&shared.timer, &mut [0; 8]).is_ok() {
            shared.refused.store(true, Ordering::SeqCst);
            refuse()?;
            x.flush()?;
        }
    }
}

/// Whether an input method can be talked to through X. libX11 then does so, whatever else is
/// offered and in whatever order, as X is the first way in its own table. Any other way is a
/// socket, on which it waits without an end and hears no event.
fn goes_by_x(offers: &[u8]) -> bool {
    let ways = offers.strip_prefix(b"@transport=").unwrap_or_default();
    ways.split(|&letter| letter == b',').any(|way| way.starts_with(b"X/"))
}

#[cfg(test)]
mod tests {
    use super::{goes_by_x, named};

    #[test]
    fn one_that_offers_only_sockets_is_not_opened() {
        assert!(goes_by_x(b"@transport=X/") && goes_by_x(b"@transport=X/\0"));
        assert!(goes_by_x(b"@transport=tcp/here:1,local/here:/tmp/x,X/"));
        assert!(!goes_by_x(b"@transport=tcp/here:1,local/here:/tmp/X/x"));
        assert!(!goes_by_x(b"@transport=") && !goes_by_x(b"X/") && !goes_by_x(b""));
    }

    #[test]
    fn an_input_method_is_only_looked_for_if_one_is_named() {
        assert_eq!(named(Some("@im=ibus")).as_deref(), Some("ibus"));
        assert_eq!(named(Some("@lang=ja@im=fcitx")).as_deref(), Some("fcitx"));
        assert_eq!(named(Some("")).as_deref(), Some(""));
        assert_eq!([None, Some("@im=none"), Some("@im=local")].map(named), [None, None, None]);
    }
}
