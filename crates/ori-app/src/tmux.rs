//! tmux in control mode: its windows are tabs here and its panes are panes, while the pane
//! that it was started in stands by.
//!
//! The thread that reads that pane has the talk with tmux. What changes an arrangement goes to
//! the main thread as news; what the panes print goes straight to their terminals.

mod asked;
mod follow;

pub use asked::{commands, is_plain, way};
pub use follow::events;

use ori_mux::{ContentId, TabId};
use ori_pty::Writer;
use ori_tmux::{Link, News, Shape, Talk};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Gives a terminal its columns and rows. False once it is gone.
type Resize = Box<dyn Fn(u16, u16) -> bool + Send>;

/// What the thread that reads a pane and the main one both have of the talk over its line.
#[derive(Default)]
pub struct Line {
    /// tmux is at the other end, which would take what is typed for commands.
    talks: AtomicBool,
    state: Mutex<State>,
    /// Told when the line is its terminal's again.
    ended: Condvar,
}

#[derive(Default)]
struct State {
    link: Option<Link>,
    /// What the main thread has not heard yet.
    news: Vec<News>,
    /// Nobody shows it any more, so all but its end is of no interest.
    let_go: bool,
    terminals: HashMap<u64, Resize>,
    /// By what a talk is to be taken up that is not here yet: another machine hands it over later.
    joins: Option<u32>,
}

/// More than there can be of use before the main thread looks.
const MOST_NEWS: usize = 1000;

impl State {
    /// Puts down what is new, less what it makes old. Says whether there was nothing before.
    fn hear(&mut self, news: News) -> bool {
        let is_over = matches!(news, News::Over(_));
        if self.let_go && !is_over {
            return false;
        }
        let first = self.news.is_empty();
        self.news.retain(|old| match (&news, old) {
            (News::Over(_), old) => matches!(old, News::Said(_)),
            (News::Windows(_), News::Windows(_) | News::Shape(..) | News::Closed(_)) => false,
            (News::Shape(new, _), News::Shape(old, _)) => new != old,
            (News::Runs(new, _), News::Runs(old, _)) => new != old,
            (News::ActiveWindow(_), News::ActiveWindow(_)) | (News::Session(_), News::Session(_)) | (News::Answered, News::Answered) => false,
            _ => true,
        });
        if is_over || self.news.len() < MOST_NEWS {
            self.news.push(news);
        }
        first
    }

    /// Before any output that was meant for the new size.
    fn resize(&mut self, shape: &Shape) {
        for (pane, columns, rows) in shape.sizes() {
            if self.terminals.get(&pane).is_some_and(|resize| !resize(columns, rows)) {
                self.terminals.remove(&pane);
            }
        }
    }
}

impl Line {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn talks(&self) -> bool {
        self.talks.load(Ordering::Acquire)
    }

    /// tmux has begun to speak. `wake` is called when there is news again.
    pub fn begin(self: &Arc<Self>, talk: Talk, to: Writer, wake: impl Fn() + Send + 'static) -> Link {
        self.talks.store(true, Ordering::Release);
        let line = Arc::downgrade(self);
        let link = Link::new(talk, to, move |news| {
            let Some(line) = line.upgrade() else { return };
            let mut state = line.state();
            match &news {
                News::Windows(all) => all.iter().for_each(|w| state.resize(&w.shape)),
                News::Shape(_, shape) => state.resize(shape),
                News::Over(_) => line.talks.store(false, Ordering::Release),
                _ => {}
            }
            let first = state.hear(news);
            drop(state);
            if first {
                wake();
            }
        });
        let mut state = self.state();
        // What the last talk ended with is still to be heard.
        (state.let_go, state.terminals) = (false, HashMap::new());
        let old = state.link.replace(link.clone());
        let joins = state.joins.take();
        drop(state);
        drop(old);
        if let Some(number) = joins {
            link.ask(move |talk| talk.join(number));
        }
        link
    }

    /// A talk that somebody else had begun is to come. What is typed until then would reach tmux.
    pub fn expect(&self) {
        self.talks.store(true, Ordering::Release);
    }

    /// Takes up such a talk, now or once it is here.
    pub fn join(&self, number: u32) {
        let mut state = self.state();
        match state.link.clone() {
            Some(link) => {
                drop(state);
                link.ask(move |talk| talk.join(number));
            }
            None => state.joins = Some(number),
        }
    }

    /// What comes over the line is for its terminal again.
    pub fn end(&self) {
        self.talks.store(false, Ordering::Release);
        let old = self.state().link.take();
        self.ended.notify_all();
        drop(old);
    }

    /// Lets go of tmux and waits until it has gone, for no longer than `limit`: the line to it
    /// may be dead. Says whether the line is its terminal's again.
    pub fn finish(&self, limit: Duration) -> bool {
        let state = self.state();
        if state.link.is_none() {
            return true;
        }
        let asked = state.let_go;
        drop(state);
        if !asked {
            self.let_go();
        }
        let waited = self.ended.wait_timeout_while(self.state(), limit, |s| s.link.is_some());
        waited.unwrap_or_else(PoisonError::into_inner).0.link.is_none()
    }

    pub fn link(&self) -> Option<Link> {
        self.state().link.clone()
    }

    pub fn take_news(&self) -> Vec<News> {
        std::mem::take(&mut self.state().news)
    }

    /// Has a terminal follow the size that tmux gives its pane.
    pub fn lead(&self, pane: u64, resize: impl Fn(u16, u16) -> bool + Send + 'static) {
        self.state().terminals.insert(pane, Box::new(resize));
    }

    /// Asks tmux to let go. Asked again, it gives the line back without its word.
    pub fn let_go(&self) {
        let link = {
            let mut state = self.state();
            state.let_go = true;
            state.news.retain(|n| matches!(n, News::Over(_)));
            state.link.clone()
        };
        if let Some(link) = link {
            link.detach();
        }
    }
}

/// What a pane has to do with tmux.
#[derive(Debug, Clone, PartialEq)]
pub enum Tie {
    /// tmux was started in it, and its windows are shown.
    Gateway { session: String },
    /// It shows a pane of tmux.
    Pane { gateway: ContentId, window: u64, pane: u64, runs: Option<String> },
}

/// A tmux whose windows are shown.
struct Gateway {
    link: Link,
    session: String,
    windows: Vec<(u64, TabId)>,
    panes: HashMap<u64, ContentId>,
    /// The window and the panes that tmux has for the active ones, as far as it was told or said so.
    window: Option<u64>,
    active: HashMap<u64, u64>,
    /// What it chose by itself and what is not there yet.
    wanted: Wanted,
    /// The size that was asked for each window.
    sizes: HashMap<u64, (u16, u16)>,
    /// The colours that its programs hear of.
    colours: Option<[[u8; 3]; 2]>,
    /// How often it was looked for in vain.
    looks: u32,
}

#[derive(Default)]
struct Wanted {
    window: Option<u64>,
    pane: Option<u64>,
}

/// Every tmux that is shown, by the pane that it was started in.
#[derive(Default)]
pub struct Tmux {
    gateways: BTreeMap<ContentId, Gateway>,
}

impl Tmux {
    pub fn is_empty(&self) -> bool {
        self.gateways.is_empty()
    }

    /// Which tmux and which of its windows a tab shows.
    fn of_tab(&self, tab: TabId) -> Option<(ContentId, u64)> {
        self.gateways.iter().find_map(|(id, g)| g.windows.iter().find(|w| w.1 == tab).map(|w| (*id, w.0)))
    }

    /// Which tmux and which of its panes a pane shows.
    fn of_pane(&self, content: ContentId) -> Option<(ContentId, u64)> {
        self.gateways.iter().find_map(|(id, g)| g.panes.iter().find(|p| *p.1 == content).map(|p| (*id, *p.0)))
    }

    fn tabs(&self) -> impl Iterator<Item = TabId> {
        self.gateways.values().flat_map(|g| g.windows.iter().map(|w| w.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_tmux::{Cell, Window};

    fn shape(pane: u64, columns: u16) -> Shape {
        Shape { root: Cell::Pane { pane, columns, rows: 5 }, floats: Vec::new(), zoomed: None, bar: 0 }
    }

    fn window(window: u64) -> Window {
        Window { window, active: false, pane: window, name: None, shape: shape(window, 10) }
    }

    #[test]
    fn only_what_is_still_true_waits_to_be_heard() {
        let mut state = State::default();
        assert!(state.hear(News::Shape(1, shape(1, 10))));
        assert!(!state.hear(News::Shape(2, shape(2, 10))));
        state.hear(News::Shape(1, shape(1, 20)));
        assert_eq!(state.news, [News::Shape(2, shape(2, 10)), News::Shape(1, shape(1, 20))]);
        state.hear(News::Said("hello".into()));
        state.hear(News::Windows(vec![window(3)]));
        assert_eq!(state.news, [News::Said("hello".into()), News::Windows(vec![window(3)])]);
        (0..2 * MOST_NEWS as u64).for_each(|n| {
            state.hear(News::Closed(n));
        });
        assert_eq!(state.news.len(), MOST_NEWS);
        state.hear(News::Over(None));
        assert_eq!(state.news, [News::Said("hello".into()), News::Over(None)], "the end is always heard");
    }

    #[test]
    fn a_talk_that_comes_late_is_taken_up_all_the_same() {
        let (line, (sender, sent)) = (Arc::new(Line::default()), std::sync::mpsc::channel());
        line.expect();
        assert!(line.talks(), "what is typed now would reach tmux");
        line.join(7);
        let sender = Mutex::new(sender);
        let to = Writer::through(move |bytes, _| drop(sender.lock().unwrap().send(bytes)));
        line.begin(Talk::resumed((20, 5), 10), to, || ());
        assert!(sent.try_recv().unwrap().starts_with(b"display-message -p 'goes on 7 "));
    }

    #[test]
    fn one_that_was_let_go_is_heard_no_more_but_for_its_end() {
        let line = Line::default();
        line.state().hear(News::Windows(vec![window(3)]));
        line.let_go();
        line.state().hear(News::Shape(1, shape(1, 20)));
        assert_eq!(line.take_news(), []);
        line.state().hear(News::Over(None));
        assert_eq!(line.take_news(), [News::Over(None)]);
    }
}
