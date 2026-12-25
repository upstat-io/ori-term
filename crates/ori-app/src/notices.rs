//! What programs announce, shown by the desktop. A click leads to the pane that called.

use crate::choice::words;
use crate::app::{App, Signal};
use crate::commands::{act, Declared, Outcome};
use crate::console::Console;
use crate::marks;
use crate::system::{self, Service};
use ori_core::{Effect, Kind, Schema};
use ori_mux::ContentId;
use ori_vt::terminal::{Notice, Occasion};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};

/// What a pane announces without a name within this time takes the place of the last.
const TOGETHER: Duration = Duration::from_secs(1);
/// So many of one pane are on show at a time.
const MOST: usize = 8;
/// So many of all panes together.
const MOST_IN_ALL: usize = 64;
/// The name of our own. No program can give one with a space.
const COMMAND: &str = "command ended";

words! {
    /// When programs may notify.
    pub enum When {
        /// While their pane is not being looked at.
        Unseen = "unseen",
        Always = "always",
        Never = "never",
    }
}

impl When {
    fn allows(self, occasion: Occasion, seen: bool, focused: bool) -> bool {
        let wanted = match occasion {
            Occasion::Always => true,
            Occasion::Unfocused => !focused,
            Occasion::Invisible => !seen,
        };
        match self {
            Self::Unseen => wanted && !seen,
            Self::Always => wanted,
            Self::Never => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// On a button, if one is named. The token lets a window come forward.
    Clicked { key: u64, button: Option<usize>, token: Option<String> },
    Ended { key: u64 },
}

struct Shown {
    content: ContentId,
    notice: Notice,
    at: Instant,
}

/// Those on show, by a number that is never used again.
#[derive(Default)]
struct Board {
    shown: BTreeMap<u64, Shown>,
    next: u64,
}

impl Board {
    /// Where one belongs: in place of an older one of its pane, or by itself. None if there is
    /// no room for one more.
    fn put(&mut self, content: ContentId, notice: Notice, now: Instant) -> Option<u64> {
        let mut own = self.shown.iter().filter(|(_, s)| s.content == content);
        let same = match &notice.id {
            Some(_) => own.clone().find(|(_, s)| s.notice.id == notice.id),
            None => own.clone().next_back().filter(|(_, s)| s.notice.id.is_none() && now.duration_since(s.at) < TOGETHER),
        };
        let key = same.or_else(|| if own.clone().count() < MOST { None } else { own.next() }).map(|(key, _)| *key);
        let key = match key {
            Some(key) => key,
            None if self.shown.len() >= MOST_IN_ALL => return None,
            None => {
                self.next += 1;
                self.next
            }
        };
        self.shown.insert(key, Shown { content, notice, at: now });
        Some(key)
    }

    /// Gives one its place. If there is none for it, its program hears that it has ended.
    fn admit(&mut self, console: Option<&Console>, content: ContentId, notice: &Notice, now: Instant) -> Option<u64> {
        let key = self.put(content, notice.clone(), now);
        if key.is_none() {
            tell_ended(console, notice);
        }
        key
    }

    fn named(&self, content: ContentId, id: &str) -> Option<u64> {
        self.shown.iter().find(|(_, s)| s.content == content && s.notice.id.as_deref() == Some(id)).map(|(key, _)| *key)
    }

    fn alive(&self, content: ContentId) -> String {
        let ids: Vec<&str> = self.shown.values().filter(|s| s.content == content).filter_map(|s| s.notice.id.as_deref()).filter(|id| !id.contains(' ')).collect();
        ids.join(",")
    }
}

fn tell_ended(console: Option<&Console>, notice: &Notice) {
    if let Some(console) = console.filter(|_| notice.reports_end) {
        // Who does not read goes without the news of a notification.
        let _ = console.pane.offer(notice.ended());
    }
}

pub struct Notices {
    board: Board,
    service: Service,
}

impl Notices {
    pub fn new(proxy: &EventLoopProxy<Signal>) -> Self {
        let proxy = proxy.clone();
        Self {
            board: Board::default(),
            service: Service::new(move |news| {
                // The loop is gone only when the app is ending.
                let _ = proxy.send_event(Signal::Notice(news));
            }),
        }
    }
}

impl App {
    /// Shows what a pane announces, if the person wants it now.
    pub fn announce(&mut self, content: ContentId, mut notice: Notice) {
        let Some((pane, spot)) = self.session.showing(content) else { return };
        let (id, tab) = (pane.id, spot.tab);
        // None while the window that drops down is hidden.
        let at = self.windows.iter().position(|w| w.id == spot.window);
        let active = self.session.window(spot.window).map(|w| w.active());
        let seen = at.is_some_and(|at| self.windows[at].focused) && active.is_some_and(|t| t.id() == tab);
        let focused = seen && active.is_some_and(|t| t.focused() == id);
        if !self.settings.now.notices.allows(notice.occasion, seen, focused) {
            return;
        }
        if notice.title.is_empty() {
            // Which of them called is what people ask first.
            notice.title = self.consoles.get(&content).map_or_else(String::new, |c| c.title().to_string());
        }
        let console = self.consoles.get(&content);
        if let Some(key) = self.notices.board.admit(console, content, &notice, Instant::now()) {
            self.notices.service.show(key, notice);
        }
    }

    /// A long command has ended while nobody looked.
    pub fn announce_end(&mut self, content: ContentId, exit: i32) {
        let command = self.consoles.get(&content).and_then(|c| c.pane.with(marks::last));
        let title = if exit == 0 { "Command finished".to_string() } else { format!("Command failed with exit code {exit}") };
        // Only one of them for each pane.
        let notice = Notice { id: Some(COMMAND.into()), ..Notice::new(&title, &command.unwrap_or_default()) };
        self.announce(content, notice);
    }

    pub fn take_back(&mut self, content: ContentId, id: &str) {
        if let Some(key) = self.notices.board.named(content, id) {
            self.notices.service.close(key);
        }
    }

    pub fn tell_alive(&self, content: ContentId, id: &str) {
        if let Some(console) = self.consoles.get(&content) {
            let _ = console.pane.offer(format!("\x1b]99;i={id}:p=alive;{}\x1b\\", self.notices.board.alive(content)));
        }
    }

    pub fn noticed(&mut self, event_loop: &ActiveEventLoop, news: News) {
        match news {
            News::Ended { key } => {
                let Some(shown) = self.notices.board.shown.remove(&key) else { return };
                tell_ended(self.consoles.get(&shown.content), &shown.notice);
            }
            News::Clicked { key, button, token } => {
                let Some(shown) = self.notices.board.shown.get(&key) else { return };
                let (content, leads) = (shown.content, shown.notice.leads);
                if let Some(console) = self.consoles.get(&content).filter(|_| shown.notice.reports) {
                    let _ = console.pane.offer(shown.notice.clicked(button));
                }
                if leads {
                    self.go_to(event_loop, content, token);
                }
            }
        }
    }

    /// Brings a pane before the person, with its tab and its window.
    fn go_to(&mut self, event_loop: &ActiveEventLoop, content: ContentId, token: Option<String>) {
        let Some((pane, spot)) = self.session.showing(content) else { return };
        let (pane, id) = (pane.id, spot.window);
        if self.session.focus_pane(pane).is_err() {
            return;
        }
        let Some(at) = self.windows.iter().position(|w| w.id == id) else {
            let result = if self.dropdown.is(id) { self.toggle_dropdown(event_loop, token).map(drop) } else { Ok(()) };
            return self.fail_if(result);
        };
        let window = &self.windows[at].handle;
        window.set_minimized(false);
        system::raise(window, token);
        let result = self.arrange(at);
        self.note(result);
        self.give_keyboard();
    }
}

pub fn commands() -> [Declared; 1] {
    let given = Schema::default().required("title", Kind::Text, "Short title of the notification.").with_default("body", Kind::Text, "", "Message text shown below the notification title.");
    let given = given.with_default("name", Kind::Text.optional(), Value::Null, "Name for the notification. If the same pane sends another with this name, it replaces the earlier one.");
    let given = given.with_default("pane", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the pane to bring up when the notification is clicked. Uses the current pane when omitted.");
    [act("app.notify", "Shows a desktop notification", "Scripting", Effect::Arranges, given, |app, _, at, given| {
        let content = app.pane_meant(at, given)?.content;
        let words = |name: &str| given.get(name).and_then(Value::as_str);
        let id = words("name").map(|name| format!("called {name}"));
        app.announce(content, Notice { id, ..Notice::new(words("title").unwrap_or_default(), words("body").unwrap_or_default()) });
        Ok(Outcome::DONE)
    })]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::mouse::{console, sent};

    #[test]
    fn nobody_is_told_of_what_they_look_at() {
        let all = |when: When, occasion| [(true, true), (true, false), (false, false)].map(|(seen, focused)| when.allows(occasion, seen, focused));
        assert_eq!(all(When::Unseen, Occasion::Always), [false, false, true]);
        assert_eq!(all(When::Always, Occasion::Always), [true, true, true]);
        assert_eq!(all(When::Always, Occasion::Unfocused), [false, true, true]);
        assert_eq!(all(When::Always, Occasion::Invisible), [false, false, true]);
        assert_eq!(all(When::Never, Occasion::Always), [false; 3]);
    }

    #[test]
    fn a_flood_takes_its_own_place_and_no_other() {
        let (mut board, now) = (Board::default(), Instant::now());
        let (one, two) = (ContentId(1), ContentId(2));
        let named = |id: String| Notice { id: Some(id), ..Notice::new("t", "") };
        let other = board.put(two, Notice::new("other", ""), now).unwrap();
        let keys: std::collections::BTreeSet<u64> = (0..1000).filter_map(|_| board.put(one, Notice::new("t", ""), now)).collect();
        assert_eq!(keys.len(), 1);
        // Later news is news of its own.
        assert!(!keys.contains(&board.put(one, Notice::new("t", ""), now + TOGETHER).unwrap()));
        (0..1000).for_each(|n| {
            board.put(one, named(format!("n{n}")), now);
        });
        assert_eq!(board.shown.len(), MOST + 1);
        assert_eq!(board.shown[&other].notice.title, "other");
        // The same name is the same place, but only in the same pane.
        let key = board.named(one, "n999").unwrap();
        assert_eq!(board.put(one, named("n999".into()), now), Some(key));
        assert_ne!(board.put(two, named("n999".into()), now), Some(key));
        assert_eq!(board.alive(two), "n999");
    }

    #[test]
    fn many_panes_together_have_no_more_than_so_many() {
        let (mut board, now) = (Board::default(), Instant::now());
        let one = |pane: u64| (ContentId(pane), Notice::new("t", ""));
        let mut put = |pane: u64| {
            let (content, notice) = one(pane);
            board.put(content, notice, now)
        };
        let keys: Vec<_> = (0..MOST_IN_ALL as u64).map(&mut put).collect();
        assert!(keys.iter().all(Option::is_some));
        assert_eq!(put(1000), None);
        assert_eq!(put(0), keys[0], "one that is on show may change");
        board.shown.remove(&keys[0].unwrap());
        assert!(board.put(ContentId(1000), Notice::new("t", ""), now).is_some(), "there is room again");
    }

    #[test]
    fn a_program_hears_that_one_too_many_has_ended() {
        let (console, read) = console("");
        let (mut board, now, own) = (Board::default(), Instant::now(), ContentId(1000));
        let notice = |reports_end| Notice { id: Some("x".into()), reports_end, ..Notice::new("t", "") };
        for pane in 0..MOST_IN_ALL as u64 {
            assert!(board.admit(Some(&console), ContentId(pane), &notice(true), now).is_some());
        }
        assert_eq!(sent(&console, &read), "", "those with room are on show");
        assert_eq!(board.admit(Some(&console), own, &notice(true), now), None);
        assert_eq!(sent(&console, &read), notice(true).ended().replace('\x1b', "^"));
        assert_eq!(board.admit(Some(&console), own, &notice(false), now), None);
        assert_eq!(sent(&console, &read), "", "it did not ask to hear of it");
    }
}
