//! What the programs of a pane say that they are doing: a flag on its tab, so that one who
//! waits for the person is seen from any other tab.

use crate::app::App;
use crate::console::{Console, Consoles};
use crate::flags;
use ori_mux::ContentId;
use ori_vt::Terminal;
use ori_vt::terminal::{State, Status};
use serde_json::{Value, json};

/// The flag. Those of plugins have a dot in their names.
const NAME: &str = "doing";

/// A word and its colour, for all but one that has nothing to do.
fn word(status: &Status) -> Option<(String, &'static str)> {
    let so_far = |word: &str| status.progress.map_or_else(|| word.into(), |p| format!("{word} {p}%"));
    Some(match status.state {
        State::Idle => return None,
        State::Working => (so_far("running"), "muted"),
        State::Blocked => (so_far("waiting"), "accent"),
        State::Done => ("done".into(), "text"),
        State::Error => ("failed".into(), "danger"),
    })
}

fn told(t: &Terminal, status: &Status) -> Value {
    json!({ "id": status.id, "state": status.state.name(), "kind": status.kind, "progress": status.progress, "app": t.app_of(status), "title": status.title, "message": status.message })
}

/// All of them, the latest last.
pub fn state(t: &Terminal) -> Value {
    t.statuses().iter().map(|s| told(t, s)).collect()
}

/// The one that matters most, as an event has it. Without one, it is that of nobody.
pub fn news(t: &Terminal) -> Value {
    t.doing().map_or_else(|| json!({ "id": "", "state": null, "kind": null, "progress": null, "app": null, "title": null, "message": null }), |s| told(t, s))
}

impl Console {
    /// Has the flag say what is so now, if the person wants it. Says whether it is another.
    pub fn show_doing(&mut self, wanted: bool) -> bool {
        let word = self.pane.with(|t| t.doing().filter(|_| wanted).and_then(word));
        flags::put(&mut self.flags, NAME, word.as_ref().map(|(text, color)| (text.as_str(), *color)))
    }

    /// The person is there and has seen how things ended.
    pub fn acknowledge(&mut self) -> bool {
        // Every key comes by here, and hardly ever is there anything to take away.
        if !self.flags.contains_key(NAME) {
            return false;
        }
        let mut gone = false;
        self.pane.lend()(&mut |t| gone = t.acknowledge());
        gone && self.show_doing(true)
    }
}

/// Tells the programs that want to know whether they can be seen.
pub fn tell_visible(consoles: &mut Consoles, content: ContentId, visible: bool) {
    let Some(console) = consoles.get_mut(&content).filter(|c| c.visible != visible) else { return };
    console.visible = visible;
    let mut answer = Vec::new();
    console.pane.lend()(&mut |t| {
        t.set_visible(visible);
        answer = t.take_replies();
    });
    if !answer.is_empty() {
        console.pane.writer().answer(answer);
    }
}

impl App {
    /// Whether some of a pane may be on a screen.
    pub fn may_be_seen(&self, tab: ori_mux::TabId, window: ori_mux::WindowId) -> bool {
        let shown = self.session.window(window).is_some_and(|w| w.active().id() == tab);
        self.windows.iter().any(|w| (w.id == window && shown && !w.covered) || w.pictured == Some(tab))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::grid::Size;

    fn after(text: &str) -> Terminal {
        let mut t = Terminal::new(Size { columns: 20, rows: 3 }, 0);
        t.advance(text.as_bytes());
        t
    }

    fn says(text: &str) -> Option<(String, &'static str)> {
        after(text).doing().and_then(word)
    }

    #[test]
    fn a_tab_says_who_waits_before_who_works() {
        assert_eq!(says(""), None);
        assert_eq!(says("\x1b]7501;state=idle\x07"), None);
        assert_eq!(says("\x1b]7501;state=working:progress=40\x07"), Some(("running 40%".into(), "muted")));
        assert_eq!(says("\x1b]7501;state=blocked:id=a\x07\x1b]7501;state=working:id=b\x07"), Some(("waiting".into(), "accent")));
        assert_eq!(says("\x1b]7501;state=done:id=a\x07\x1b]7501;state=error:id=b\x07"), Some(("failed".into(), "danger")));
    }

    #[test]
    fn an_event_has_the_same_fields_with_and_without_a_status() {
        let (with, without) = (news(&after("\x1b]7501;state=working:app=make\x07\x1b]7501;state=blocked:kind=auth:id=x\x07")), news(&after("")));
        assert_eq!(with["app"], "make", "the one above says whose it is");
        assert_eq!((&with["state"], &with["kind"], &without["state"]), (&json!("blocked"), &json!("auth"), &Value::Null));
        assert!(with.as_object().unwrap().keys().eq(without.as_object().unwrap().keys()));
    }
}
