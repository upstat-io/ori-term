//! What plugins and callers that wait are told. Nothing here runs without one.

use crate::app::App;
use crate::console::Consoles;
use crate::control::{Waiting, Wanted};
use crate::plugins::owner;
use ori_core::{Event, Kind, Schema};
use ori_mux::ContentId;
use ori_vt::Event as Terminal;
use serde_json::{Value, json};
use std::time::Instant;

pub const COMMAND_FINISHED: &str = "pane.command_finished";
pub const DOING: &str = "pane.doing";

fn id(schema: Schema, name: &str, help: &str) -> Schema {
    schema.required(name, Kind::Integer { min: 0, max: i64::MAX }, help)
}

fn window() -> Schema {
    id(Schema::default(), "window", "Unique ID of the window.")
}

fn tab() -> Schema {
    id(window(), "tab", "Unique ID of the tab.")
}

/// Where something happened in a pane, with which the payload of each such event begins.
pub fn pane() -> Schema {
    id(tab(), "pane", "Unique ID of the pane.")
}

/// Every event with its payload, which begins with where it happened.
pub fn declared() -> Vec<Event> {
    let text = |s: Schema, name: &str, help: &str| s.required(name, Kind::Text, help);
    let event = Event::new;
    vec![
        crate::settings::event(),
        event("window.opened", "Sent when a window opens.", window()),
        event("window.closed", "Sent when a window closes.", window()),
        event("tab.opened", "Sent when a tab opens or arrives from another window.", tab()),
        event("tab.closed", "Sent when a tab closes or moves to another window.", tab()),
        event(
            "tab.renamed",
            "Sent when a tab's name is set or removed.",
            tab()
                .required("name", Kind::Text.optional(), "Custom tab name. No value if the tab uses the title of its program again.")
                .required("auto", Kind::Bool, "Whether it was found automatically instead of typed by the user."),
        ),
        event("pane.opened", "Sent when a pane opens or arrives from another tab.", pane()),
        event("pane.closed", "Sent when a pane closes or moves to another tab.", pane()),
        event("pane.focused", "Sent when keyboard input moves to a different pane.", pane()),
        event("pane.selected", "Sent when a window's current tab or pane changes, even if the window is not active.", pane()),
        event("pane.titled", "Sent when a program sets the title of its pane.", text(pane(), "title", "Title set by the program.")),
        event("pane.moved", "Sent when the shell changes its folder.", text(pane(), "directory", "New folder, as a plain location or an address starting with `file://`, depending on the shell.")),
        event(
            crate::watching::EVENT,
            "Sent when a pane's foreground program changes. Checked shortly after output.",
            pane().required("program", Kind::Text.optional(), "Program running in the pane. No value if the shell is waiting at its prompt."),
        ),
        event(
            crate::watching::ASKED,
            "Sent when a program prints text without a line break and pauses, usually waiting for input. Sent once per question. Not sent at the prompt.",
            pane()
                .required("text", Kind::Text.optional(), "What the program asks. No value if the plugin does not have the `screens` permission.")
                .required("hidden", Kind::Bool.optional(), "True if typed text is not shown, as with passwords. No value if the app cannot tell, such as on Windows or over ssh."),
        )
        .on_screens(&["text"]),
        event(
            "pane.variable_changed",
            "Sent when a named value stored with a pane is set or removed.",
            text(pane(), "name", "Name of the value.").required("value", Kind::Text.optional(), "Current value of the variable. No value if it was removed. Any program can set it, so do not trust it."),
        ),
        event("pane.rang", "Sent when a program uses the bell.", pane()),
        event("pane.notified", "Sent when a program requests a notification.", text(text(pane(), "title", "Headline given by the program."), "body", "Body text given by the program.")),
        event(
            crate::printed::EVENT,
            "Sent when a program prints full lines. Needs the `screens` permission. The next batch waits until this one is handled. Skips full-screen programs like editors.",
            pane()
                .required("lines", Kind::Text.list(), "Output text, one entry per line, even if a line wrapped on screen.")
                .required("skipped", Kind::Integer { min: 0, max: i64::MAX }, "Number of rows dropped because output arrived faster than the plugin could handle it."),
        )
        .on_screens(&[]),
        event("pane.sequence", "Sent when a program sends an unknown escape sequence. Programs can use these to talk to a plugin.", text(text(pane(), "kind", "Type of escape sequence: `apc`, `osc`, or `dcs`."), "data", "Content of the escape sequence.")),
        event("pane.command_started", "Sent when a command starts at the prompt. Needs shell integration.", pane()),
        event(
            DOING,
            "Sent when a program reports a new status, such as busy or waiting for input. Includes the most urgent if several apply; the pane's state lists all.",
            text(pane(), "id", "Part of the program reporting, such as `tests/unit`. Empty for the whole program.")
                .required("state", Kind::Text.optional(), "One of `working`, `blocked`, `done`, `error`, or `idle`. No value if the program has cleared its state.")
                .required("kind", Kind::Text.optional(), "What the program needs when `blocked`: `question`, `permission`, or `auth` for a login.")
                .required("progress", Kind::Integer { min: 0, max: 100 }.optional(), "Progress, from 0 to 100.")
                .required("app", Kind::Text.optional(), "Name the program gives itself. It is not checked, so do not rely on it.")
                .required("title", Kind::Text.optional(), "Short text from the program describing the topic.")
                .required("message", Kind::Text.optional(), "Longer text from the program for the user."),
        ),
        event("pane.contexts", "Sent when a program reports entering or leaving an environment, such as a Docker container. Details are in the pane's state.", pane()),
        event(
            COMMAND_FINISHED,
            "Sent when a command finishes. Needs shell integration.",
            pane()
                .required("exit", Kind::Integer { min: i64::MIN, max: i64::MAX }.optional(), "Exit code of the command, if known.")
                .required("seconds", Kind::Number { min: 0.0, max: f64::MAX }.optional(), "Seconds the command took. No value if only Enter was pressed on an empty line.")
                .required("command", Kind::Text.optional(), "Command text read from the screen, which may be incomplete."),
        )
        .on_screens(&["command"]),
    ]
}

/// Where everything is, to see what changed.
#[derive(Debug, Clone, PartialEq, Default)]
struct Places {
    /// Window, tab and pane.
    panes: Vec<[u64; 3]>,
    focused: Option<[u64; 3]>,
    /// Of each window, the one that keys go to.
    selected: Vec<[u64; 3]>,
}

const PARTS: [&str; 3] = ["window", "tab", "pane"];

fn payload(place: &[u64]) -> Value {
    PARTS.iter().zip(place).map(|(name, id)| (name.to_string(), json!(id))).collect::<serde_json::Map<_, _>>().into()
}

/// The events that lead from one state to another: what went, from the inside
/// out, then what came, from the outside in.
fn between(old: &Places, new: &Places) -> Vec<(String, Value)> {
    let missing = |of: &Places, from: &Places, depth: usize| {
        let mut out: Vec<Vec<u64>> = Vec::new();
        for place in of.panes.iter().map(|p| &p[..=depth]) {
            if !from.panes.iter().any(|p| p[..=depth] == *place) && !out.iter().any(|o| o == place) {
                out.push(place.to_vec());
            }
        }
        out
    };
    let named = |depth: usize, what: &str, places: Vec<Vec<u64>>| places.into_iter().map(|p| (format!("{}.{what}", PARTS[depth]), payload(&p))).collect::<Vec<_>>();
    let mut events: Vec<_> = (0..3).rev().flat_map(|d| named(d, "closed", missing(old, new, d))).collect();
    events.extend((0..3).flat_map(|d| named(d, "opened", missing(new, old, d))));
    events.extend(new.selected.iter().filter(|s| !old.selected.contains(s)).map(|s| ("pane.selected".to_string(), payload(s))));
    if let Some(place) = new.focused.filter(|_| new.focused != old.focused) {
        events.push(("pane.focused".into(), payload(&place)));
    }
    events
}

/// Who is told what happens, besides plugins.
#[derive(Default)]
pub struct Told {
    /// Callers that wait for something.
    waiting: Vec<Waiting>,
    /// What there was when it was last told.
    places: Option<Places>,
}

impl Told {
    pub fn wait(&mut self, waiting: Waiting) {
        self.waiting.push(waiting);
    }

    pub fn due(&self) -> Option<Instant> {
        self.waiting.iter().map(|w| w.until).min()
    }

    /// Whether somebody waits for what a pane shows.
    pub fn hears(&self, pane: ContentId) -> bool {
        self.waiting.iter().any(|w| w.hears(pane))
    }

    /// Answers those whose text is there, or whose time is over.
    pub fn look(&mut self, consoles: &Consoles, asleep: impl Fn(ContentId) -> bool) {
        // Output that comes after the check has to bring another.
        self.waiting.iter().filter_map(|w| if let Wanted::Text { pane, .. } = &w.what { consoles.get(pane) } else { None }).for_each(|c| c.pane.listen());
        let now = Instant::now();
        self.waiting.retain_mut(|w| w.check(consoles, &asleep, now));
    }
}

impl App {
    /// Of each pane what it runs and where it is.
    fn placed(&self) -> impl Iterator<Item = (ContentId, [u64; 3])> {
        self.session.panes().map(|(pane, spot)| (pane.content, [spot.window.0, spot.tab.0, pane.id.0]))
    }

    fn selected(&self) -> impl Iterator<Item = [u64; 3]> {
        self.session.windows().iter().map(|w| [w.id().0, w.active().id().0, w.active().focused().0])
    }

    fn focused(&self) -> Option<[u64; 3]> {
        self.keyboard.and_then(|k| self.placed().find(|p| p.0 == k)).map(|p| p.1)
    }

    fn places(&self) -> Places {
        Places { panes: self.placed().map(|p| p.1).collect(), focused: self.focused(), selected: self.selected().collect() }
    }

    /// Whether all is where it was. This is asked at every turn, so nothing is built for it.
    fn stays(&self, was: &Places) -> bool {
        self.placed().map(|p| p.1).eq(was.panes.iter().copied()) && self.selected().eq(was.selected.iter().copied()) && self.focused() == was.focused
    }

    pub fn is_heard(&self) -> bool {
        self.plugins.follows_places() || self.told.waiting.iter().any(|w| matches!(w.what, Wanted::Event { .. }))
    }

    /// Whether anybody wants to know of that event.
    pub fn is_told(&self, id: &str) -> bool {
        self.plugins.hear(id) || self.told.waiting.iter().any(|w| matches!(&w.what, Wanted::Event { id: wanted, .. } if wanted == id))
    }

    pub fn emit(&mut self, id: &str, payload: &Value) {
        self.wake_for(id, payload);
        self.plugins.emit(&self.registry, id, || payload.clone());
        self.told.waiting.retain_mut(|w| w.told(id, payload));
    }

    /// Tells the plugin that something with this id belongs to, and callers that wait. It
    /// may be what the person typed, which is nobody else's business.
    pub fn tell_owner(&mut self, of: &str, id: &str, payload: &Value) {
        if let Some(name) = owner(of) {
            self.plugins.emit_to(&self.registry, name, id, payload);
        }
        self.told.waiting.retain_mut(|w| w.told(id, payload));
    }

    /// Tells what opened, closed and got the keyboard since the last
    /// time. One look for every way there is to change things.
    pub fn tell_changes(&mut self) {
        if !self.is_heard() {
            self.told.places = None;
            return;
        }
        if self.told.places.as_ref().is_some_and(|was| self.stays(was)) {
            return;
        }
        let now = self.places();
        if let Some(was) = self.told.places.replace(now.clone()) {
            for (id, payload) in between(&was, &now) {
                self.emit(&id, &payload);
            }
        }
    }

    /// Tells what a program did.
    pub fn tell(&mut self, content: ContentId, event: &Terminal) {
        let id = match event {
            Terminal::Bell(_) => "pane.rang",
            Terminal::Title(_) => "pane.titled",
            Terminal::Directory(_) => "pane.moved",
            Terminal::Notify(_) => "pane.notified",
            Terminal::CommandStarted => "pane.command_started",
            Terminal::Contexts => "pane.contexts",
            Terminal::Unhandled { .. } => "pane.sequence",
            _ => return,
        };
        if !self.is_told(id) {
            return;
        }
        let more = match event {
            Terminal::Title(title) => json!({ "title": title }),
            Terminal::Directory(directory) => json!({ "directory": directory }),
            Terminal::Notify(notice) => json!({ "title": notice.title, "body": notice.body }),
            Terminal::Unhandled { kind, data } => json!({ "kind": format!("{kind:?}").to_lowercase(), "data": String::from_utf8_lossy(data) }),
            _ => json!({}),
        };
        self.tell_of(content, id, more);
    }

    /// Tells of something on a pane.
    pub fn tell_of(&mut self, content: ContentId, id: &str, more: Value) {
        let Some((pane, spot)) = self.session.showing(content) else { return };
        let mut all = payload(&[spot.window.0, spot.tab.0, pane.id.0]);
        if let (Value::Object(all), Value::Object(more)) = (&mut all, more) {
            all.extend(more);
        }
        self.emit(id, &all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_told_from_the_inside_out_and_back_in() {
        let old = Places { panes: vec![[1, 2, 3], [1, 2, 4]], focused: Some([1, 2, 3]), selected: vec![[1, 2, 3]] };
        // Pane 4 went into a new tab, and a second window opened.
        let new = Places { panes: vec![[1, 2, 3], [1, 5, 4], [6, 7, 8]], focused: Some([6, 7, 8]), selected: vec![[1, 5, 4], [6, 7, 8]] };
        let ids: Vec<String> = between(&old, &new).into_iter().map(|(id, p)| format!("{id} {p}")).collect();
        assert_eq!(ids[0], r#"pane.closed {"pane":4,"tab":2,"window":1}"#);
        assert_eq!(ids[1], r#"window.opened {"window":6}"#);
        assert_eq!(ids[2..4], [r#"tab.opened {"tab":5,"window":1}"#, r#"tab.opened {"tab":7,"window":6}"#]);
        assert_eq!(ids.last().unwrap(), r#"pane.focused {"pane":8,"tab":7,"window":6}"#);
        assert_eq!(ids[5..7], [r#"pane.opened {"pane":8,"tab":7,"window":6}"#, r#"pane.selected {"pane":4,"tab":5,"window":1}"#]);
        assert_eq!(ids.len(), 9);
        assert!(between(&new, &new).is_empty());
        // Each is declared, with this payload.
        let registry = crate::commands::registry();
        for (id, payload) in between(&old, &new) {
            let Value::Object(mut payload) = payload else { panic!("not a table") };
            registry.check_event(&id, &mut payload).unwrap();
        }
    }
}
