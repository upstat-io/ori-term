//! What runs inside of what, as systemd's tools tell it (OSC 3008): a shell in a container in
//! a machine, a command with other rights.

use super::super::{Event, Machine, Redraws, Terminal};
use super::super::words::{Pairs, address, unescaped};

/// Whoever opens more without an end is not heard until one of these ends. The outermost stay,
/// so that nothing can push out of sight what it runs in.
const MOST: usize = 64;
const MAX_ID: usize = 64;
/// A longer value is taken for none. Cut, it could name another user or place.
const MAX_VALUE: usize = 1 << 10;

const KINDS: [&str; 12] = ["service", "session", "shell", "command", "vm", "container", "elevate", "chpriv", "subcontext", "remote", "boot", "app"];
/// Those in which a path or a process may be another than here.
const ELSEWHERE: [&str; 3] = ["vm", "container", "remote"];
const FIELDS: [&str; 14] = ["user", "hostname", "machineid", "bootid", "pid", "pidfdid", "comm", "cwd", "cmdline", "vm", "container", "targetuser", "targethost", "sessionid"];
const NUMBERS: [&str; 2] = ["pid", "pidfdid"];
const ENDS: [&str; 4] = ["success", "failure", "crash", "interrupt"];

/// Only what a program says of itself. It is shown, and nothing is allowed because of it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Context {
    pub id: String,
    /// Such as `container`, if it is one that is known.
    pub kind: Option<&'static str>,
    /// What else is known of it, by the names that the protocol has.
    pub fields: Vec<(&'static str, String)>,
}

impl Context {
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|(own, _)| *own == name).map(|(_, value)| value.as_str())
    }

    fn new(id: &str, rest: &str) -> Self {
        let mut context = Self { id: id.into(), ..Self::default() };
        for (key, value) in pairs(rest) {
            if key == "type" {
                context.kind = KINDS.into_iter().find(|kind| *kind == value).or(context.kind);
            } else if let Some(name) = FIELDS.into_iter().find(|name| *name == key)
                && (!NUMBERS.contains(&name) || value.bytes().all(|b| b.is_ascii_digit()))
            {
                context.fields.retain(|(own, _)| *own != name);
                context.fields.push((name, value));
            }
        }
        context
    }
}

fn pairs(rest: &str) -> impl Iterator<Item = (&str, String)> {
    Pairs::new(rest, ';').iter().map(|(key, value)| (key, unescaped(value))).filter(|(_, value)| (1..=MAX_VALUE).contains(&value.len()))
}

fn is_id(id: &str) -> bool {
    (1..=MAX_ID).contains(&id.len()) && id.bytes().all(|b| (0x20..0x7f).contains(&b))
}

/// How it went, as the exit status of a command. None says nothing, as for one that was
/// broken off.
fn exit(rest: &str) -> Option<i32> {
    let (mut how, mut status) = (None, None);
    for (key, value) in pairs(rest) {
        match key {
            "exit" => how = ENDS.into_iter().find(|end| *end == value).or(how),
            "status" => status = value.parse().ok().filter(|s| (0..=255).contains(s)).or(status),
            _ => {}
        }
    }
    status.or(match how? {
        "success" => Some(0),
        "interrupt" => None,
        _ => Some(1),
    })
}

impl Terminal {
    /// What the program that is seen runs in, the outermost first.
    pub fn contexts(&self) -> &[Context] {
        &self.state.shell.contexts
    }

    /// The program at the other end is gone, and with it all that it ran in.
    pub fn hang_up(&mut self) {
        self.state.shell.contexts = Vec::new();
    }
}

impl Machine {
    pub(super) fn context(&mut self, rest: &str) {
        let (first, rest) = rest.split_once(';').unwrap_or((rest, ""));
        match first.split_once('=') {
            Some(("start", id)) if is_id(id) => self.begin_context(id, rest),
            Some(("end", id)) if is_id(id) => self.end_context(id, rest),
            _ => {}
        }
    }

    fn begin_context(&mut self, id: &str, rest: &str) {
        let open = &mut self.shell.contexts;
        // One that is open already is come back to, and what ran in it is over.
        if let Some(at) = open.iter().position(|c| c.id == id) {
            open.truncate(at);
        }
        if open.len() == MOST {
            return;
        }
        let context = Context::new(id, rest);
        let (kind, line) = (context.kind, context.field("cmdline").map(String::from));
        let place = context.field("cwd").map(|cwd| address(context.field("hostname"), cwd));
        open.push(context);
        let here = !open.iter().any(|c| c.kind.is_some_and(|k| ELSEWHERE.contains(&k)));
        if let Some(place) = place.filter(|_| here) {
            self.events.push(Event::Directory(place));
        }
        match kind {
            Some("shell") if !self.shell.marks_itself => self.begin_prompt(Redraws::Nothing),
            Some("command") => {
                if let Some(line) = line {
                    self.shell.runs(&line, self.before.is_some());
                }
                if !self.shell.marks_itself {
                    self.begin_output();
                }
            }
            _ => {}
        }
        self.events.push(Event::Contexts);
    }

    fn end_context(&mut self, id: &str, rest: &str) {
        let Some(at) = self.shell.contexts.iter().position(|c| c.id == id) else { return };
        let kind = self.shell.contexts[at].kind;
        self.shell.contexts.truncate(at);
        if kind == Some("command") && !self.shell.marks_itself {
            self.end_command(exit(rest), 0);
            // Shells tell of the end just before they ask for the next.
            self.begin_prompt(Redraws::Nothing);
        }
        self.events.push(Event::Contexts);
    }
}
