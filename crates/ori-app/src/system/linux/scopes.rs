//! Has systemd put programs into groups of their own. When memory runs out, what is ended with
//! the one that took it all is only what is in the same group: without this, that may be every
//! tab and the app. Konsole and VTE do the same.

use super::bus::{self, Body, Heard};
use anyhow::{Result, bail};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::io::{BufReader, Write};
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const SERVICE: &str = "org.freedesktop.systemd1";
const PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
/// One that takes longer to answer is stuck, and nobody waits for it but a thread.
const PATIENCE: Duration = Duration::from_secs(10);
/// One that has printed nothing in that time is moved all the same.
const LONG: Duration = Duration::from_secs(2);

static WANTED: AtomicBool = AtomicBool::new(false);
/// Whether any program waits for its group.
static WAITS: AtomicBool = AtomicBool::new(false);
static WAITING: Mutex<Waiting> = Mutex::new(Waiting(Vec::new()));

/// Programs that have just started. While the kernel moves one, no process and no thread
/// begins anywhere in the system, for some 10 ms. At the start of the app or of a tab all wait
/// just then for what begins, so each has its turn only once a picture shows what it printed,
/// or with any picture after `LONG` for one that is silent.
#[derive(Debug, Default)]
struct Waiting(Vec<Program>);

#[derive(Debug)]
struct Program {
    pid: u32,
    /// The program itself: once it has ended, another may get its number.
    life: Option<OwnedFd>,
    what: String,
    /// Whether it has a pane of its own.
    prints: bool,
    printed: bool,
    began: Instant,
}

impl Program {
    fn has_ended(&self) -> bool {
        let now = Timespec { tv_sec: 0, tv_nsec: 0 };
        self.life.as_ref().is_some_and(|life| poll(&mut [PollFd::new(life, PollFlags::IN)], Some(&now)) == Ok(1))
    }
}

impl Waiting {
    fn printed(&mut self, pid: u32) {
        self.0.iter_mut().filter(|p| p.pid == pid).for_each(|p| p.printed = true);
    }

    /// Those whose turn it is with one more picture. What runs the programs prints nothing
    /// itself and goes with the first of them.
    fn due(&mut self, now: Instant) -> Vec<Program> {
        let some = self.0.iter().any(|p| p.printed);
        let is_due = |p: &Program| p.printed || (some && !p.prints) || now.saturating_duration_since(p.began) > LONG;
        let (due, waits) = std::mem::take(&mut self.0).into_iter().partition(is_due);
        self.0 = waits;
        due
    }
}

/// Whether programs that start from now on get a group of their own.
pub fn keep_apart(on: bool) {
    WANTED.store(on, Ordering::Relaxed);
}

/// Gives a program that has just started a group of its own once what it prints is in sight, or
/// with another if it `prints` nothing. What the program started before that stays behind.
pub fn set_apart(pid: u32, what: &str, prints: bool) {
    if WANTED.load(Ordering::Relaxed) {
        let life = i32::try_from(pid).ok().and_then(Pid::from_raw).and_then(|pid| pidfd_open(pid, PidfdFlags::empty()).ok());
        WAITING.lock().unwrap_or_else(PoisonError::into_inner).0.push(Program { pid, life, what: format!("{what} in {}", env!("ORI_NAME")), prints, printed: false, began: Instant::now() });
        WAITS.store(true, Ordering::Release);
    }
}

/// A pane has output, that of the program with this number.
pub fn has_printed(pid: impl FnOnce() -> Option<u32>) {
    if WAITS.load(Ordering::Acquire)
        && let Some(pid) = pid()
    {
        WAITING.lock().unwrap_or_else(PoisonError::into_inner).printed(pid);
    }
}

/// A picture was drawn. Whose turn it is with that is moved on a thread that ends with the
/// answer. Without systemd nothing happens.
pub fn was_drawn() {
    if !WAITS.load(Ordering::Acquire) {
        return;
    }
    let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
    let due = waiting.due(Instant::now());
    WAITS.store(!waiting.0.is_empty(), Ordering::Release);
    drop(waiting);
    if !due.is_empty() {
        let _ = std::thread::Builder::new().name("scope".into()).stack_size(1 << 16).spawn(move || due.iter().for_each(move_apart));
    }
}

fn move_apart(program: &Program) {
    let Program { pid, what, .. } = program;
    // Elsewhere, as in a login over ssh, programs may live on after the last logout. Those that
    // the person's systemd runs do not, so there it would end what goes on today.
    if !program.has_ended()
        && std::fs::read_to_string("/proc/self/cgroup").is_ok_and(|groups| is_of_systemd(&groups))
        && let Err(why) = ask(*pid, what)
        // One that has ended by now needs none.
        && !program.has_ended()
    {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            eprintln!("ori-term: Could not isolate programs in each tab, so all tabs may close at once if memory runs out: {why:#}");
        }
    }
}

/// Whether a process with these groups was started by the person's own systemd.
fn is_of_systemd(groups: &str) -> bool {
    groups.lines().any(|l| l.split('/').any(|part| part.starts_with("user@") && part.ends_with(".service")))
}

fn ask(pid: u32, what: &str) -> Result<()> {
    // No bus is no fault.
    let Ok(stream) = bus::connect() else { return Ok(()) };
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let mut out = stream.try_clone()?;
    let mut stream = BufReader::with_capacity(1024, stream);
    bus::greet(&mut stream, &mut out)?;
    out.write_all(&bus::message("Hello", &[]))?;
    // Before version 253 it knew no such rule for a group like this, and refused all of it.
    for (number, goes_on) in [(2, true), (3, false)] {
        out.write_all(&bus::call(number, false, [SERVICE, PATH, MANAGER, "StartTransientUnit"], "ssa(sv)a(sa(sv))", &unit(pid, what, goes_on)))?;
        loop {
            match bus::read(&mut stream)? {
                Heard::Answer { to, .. } if to == number => return Ok(()),
                Heard::Refusal { to } if to == number => break,
                _ => {}
            }
        }
    }
    bail!("it refused another")
}

/// What is asked for. If the group `goes_on`, one program in it that is ended for its memory
/// does not take the shell along.
fn unit(pid: u32, what: &str, goes_on: bool) -> Body {
    let mut body = Body::default();
    // Named as desktops look for the programs of an app. It is an error if there is one.
    body.text(&format!(r"app-ori\x2dterm-{pid}.scope")).text("fail");
    body.list(8, |all| {
        let mut texts = vec![("Description", what), ("Slice", "app.slice"), ("CollectMode", "inactive-or-failed")];
        if goes_on {
            texts.push(("OOMPolicy", "continue"));
        }
        for (name, text) in texts {
            all.entry(name).kind("s").text(text);
        }
        all.entry("PIDs").kind("au").list(4, |pids| {
            pids.number(pid);
        });
    });
    // Nothing goes with it.
    body.list(8, |_| {});
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_ends_at_logout_anyway_is_moved() {
        assert!(is_of_systemd("0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-ori\\x2dterm-7.scope\n"));
        assert!(is_of_systemd("12:pids:/\n1:name=systemd:/user.slice/user-1000.slice/user@1000.service/app.slice\n0::/\n"));
        assert!(!is_of_systemd("0::/user.slice/user-1000.slice/session-3.scope\n"));
        assert!(!is_of_systemd("0::/\n") && !is_of_systemd(""));
    }

    #[test]
    fn a_program_is_moved_once_a_picture_shows_what_it_printed() {
        let began = Instant::now();
        let program = |pid, prints| Program { pid, life: None, what: "a shell".into(), prints, printed: false, began };
        let mut waiting = Waiting(vec![program(1, false), program(2, true), program(3, true), program(4, true)]);
        let mut due = |printed: Option<u32>, after| {
            printed.into_iter().for_each(|pid| waiting.printed(pid));
            waiting.due(began + after).iter().map(|p| p.pid).collect::<Vec<u32>>()
        };
        let none = Vec::<u32>::new();
        assert_eq!(due(None, Duration::ZERO), none, "the panes show nothing yet");
        assert_eq!(due(Some(3), Duration::ZERO), [1, 3]);
        assert_eq!(due(None, LONG), none);
        assert_eq!(due(Some(2), LONG), [2]);
        assert_eq!(due(None, LONG * 2), [4], "one that is silent");
        assert_eq!(due(None, LONG * 2), none);
    }

    #[test]
    fn one_that_has_ended_is_known_though_its_number_may_be_in_use() {
        let mut child = std::process::Command::new("cat").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let life = pidfd_open(Pid::from_child(&child), PidfdFlags::empty()).unwrap();
        let program = Program { pid: std::process::id(), life: Some(life), what: "cat".into(), prints: true, printed: false, began: Instant::now() };
        assert!(!program.has_ended());
        child.wait().unwrap();
        assert!(program.has_ended());
    }

    #[test]
    fn a_unit_is_written_as_the_bus_reads_it() {
        let body = unit(7, "bash in Oriterm", true);
        let body = body.bytes();
        let end = |text: &str| body.windows(text.len()).position(|w| w == text.as_bytes()).unwrap() + text.len();
        assert_eq!(bus::text(body).as_deref(), Some(r"app-ori\x2dterm-7.scope"));
        // The list of what it is begins where eight divides, and says how long it is.
        let list = end("fail\0").next_multiple_of(4);
        let first = (list + 4).next_multiple_of(8);
        assert_eq!(bus::text(&body[first..]).as_deref(), Some("Description"));
        let length = bus::number(&body[list..]).unwrap() as usize;
        assert_eq!(&body[first + length - 8..first + length], [4, 0, 0, 0, 7, 0, 0, 0], "one number, of four bytes");
        // The second list is empty.
        assert_eq!(&body[(first + length).next_multiple_of(4)..][..4], [0; 4]);
        assert_eq!(body.len() % 8, 0);
        assert!(bus::entry(body, "OOMPolicy").as_deref() == Some("continue") && bus::entry(unit(7, "", false).bytes(), "OOMPolicy").is_none());
    }
}
