//! The talk over a terminal's line, for whoever shows the panes and whoever reads the line.

use crate::talk::{Hear, News, Talk};
use anyhow::Result;
use ori_pty::{Input, Sink, Size, Source, Writer};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Instant;

type Wish = Box<dyn FnOnce(&mut Speaker) + Send>;

/// One line with tmux at its other end. Copies are of the same one.
///
/// Whoever reads the line holds the talk while terminals take their output. Someone who has a
/// terminal locked may ask for something at that moment, so to ask never waits: what is
/// wanted is put down, and done by whoever has the talk.
#[derive(Clone)]
pub struct Link {
    speaker: Arc<Mutex<Speaker>>,
    wishes: Arc<Mutex<Vec<Wish>>>,
    /// To be looked at without waiting for the talk.
    waits: Arc<Mutex<Waits>>,
}

/// What tmux owes us.
#[derive(Default)]
struct Waits {
    /// Since when, if it does.
    since: Option<Instant>,
    /// Somebody counts the time, and wants to know when to stop.
    watched: bool,
}

struct Speaker {
    talk: Talk,
    to: Writer,
    heard: Heard,
    /// What came of a line that was given up in its middle.
    left: Vec<u8>,
    waits: Arc<Mutex<Waits>>,
}

struct Heard {
    panes: HashMap<u64, Box<dyn Sink>>,
    tell: Box<dyn FnMut(News) + Send>,
}

impl Hear for Heard {
    fn output(&mut self, pane: u64, bytes: &[u8]) {
        if let Some(sink) = self.panes.get_mut(&pane) {
            sink.output(bytes);
        }
    }

    fn news(&mut self, news: News) {
        (self.tell)(news);
    }
}

fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Link {
    /// `to` is typed into by nobody else until the talk is over. `tell` hears the news on the
    /// thread that reads, and must not wait there.
    pub fn new(talk: Talk, to: Writer, tell: impl FnMut(News) + Send + 'static) -> Self {
        let heard = Heard { panes: HashMap::new(), tell: Box::new(tell) };
        let waits = Arc::<Mutex<Waits>>::default();
        Self { speaker: Arc::new(Mutex::new(Speaker { talk, to, heard, left: Vec::new(), waits: waits.clone() })), wishes: Arc::default(), waits }
    }

    /// Takes what came over the line. Once the talk is over it gives what belongs to the
    /// terminal that the line had before.
    pub fn feed(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        self.feed_through(bytes, None)
    }

    /// The same. `console` is where the cursor of that terminal stands, by row and column, if
    /// what stands between tmux and us is a console that asks for it.
    pub fn feed_through(&self, bytes: &[u8], console: Option<(usize, usize)>) -> Option<Vec<u8>> {
        let mut speaker = locked(&self.speaker);
        if let Some(cursor) = console {
            speaker.talk.between(cursor);
        }
        let Speaker { talk, heard, left, .. } = &mut *speaker;
        let rest = talk.feed(bytes, heard).map(|rest| [std::mem::take(left), rest].concat());
        speaker.send();
        drop(speaker);
        self.grant();
        rest
    }

    /// Since when tmux owes an answer. That it never comes is how it shows that tmux died in the
    /// middle of one. Whoever asks is told by [`News::Answered`] when nothing is owed any more.
    pub fn waits_since(&self) -> Option<Instant> {
        let mut waits = locked(&self.waits);
        waits.watched = waits.since.is_some();
        waits.since
    }

    /// Counts from now on, as it was looked at.
    pub fn wait_on(&self) {
        let mut waits = locked(&self.waits);
        waits.since = waits.since.map(|_| Instant::now());
    }

    /// Has something done with the talk, now or as soon as it is free, in the order asked.
    pub fn ask(&self, what: impl FnOnce(&mut Talk) + Send + 'static) {
        self.wish(|speaker| what(&mut speaker.talk));
    }

    /// Shows a pane: whoever `hear` makes hears its state as output, and then what it prints.
    /// It is hidden once the source is let go of, and what runs there goes on.
    pub fn show(&self, pane: u64, hear: ori_pty::Hear) -> Box<dyn Source> {
        let link = self.clone();
        // tmux has answered already what a program asks.
        let writer = Writer::through(move |bytes, input| {
            if input == Input::Typed {
                link.ask(move |talk| talk.typed(pane, &bytes));
            }
        });
        let sink = hear(writer.clone());
        self.wish(move |speaker| {
            speaker.heard.panes.insert(pane, sink);
            speaker.talk.show(pane);
        });
        Box::new(Shown { link: self.clone(), pane, writer })
    }

    fn hide(&self, pane: u64) {
        self.wish(move |speaker| {
            speaker.heard.panes.remove(&pane);
            speaker.talk.hide(pane);
        });
    }

    /// Asks tmux to let go of us. If it is not known to be there, or was asked before, the
    /// line is given back without its word.
    pub fn detach(&self) {
        self.wish(|speaker| {
            if speaker.talk.is_over() || speaker.talk.detach() {
                return;
            }
            let (last, left) = speaker.talk.leave();
            speaker.to.write(last);
            speaker.left = left;
            speaker.heard.news(News::Over(None));
        });
    }

    fn wish(&self, wish: impl FnOnce(&mut Speaker) + Send + 'static) {
        locked(&self.wishes).push(Box::new(wish));
        self.grant();
    }

    /// Whoever holds the talk looks for wishes after letting go of it, so none is left over.
    fn grant(&self) {
        loop {
            if locked(&self.wishes).is_empty() {
                return;
            }
            let mut speaker = match self.speaker.try_lock() {
                Ok(speaker) => speaker,
                Err(TryLockError::Poisoned(speaker)) => speaker.into_inner(),
                Err(TryLockError::WouldBlock) => return,
            };
            let wishes = std::mem::take(&mut *locked(&self.wishes));
            wishes.into_iter().for_each(|wish| wish(&mut speaker));
            speaker.send();
        }
    }
}

struct Shown {
    link: Link,
    pane: u64,
    writer: Writer,
}

impl Source for Shown {
    fn writer(&self) -> Writer {
        self.writer.clone()
    }

    /// The size of a pane is up to tmux, which is asked for that of the window.
    fn resize(&self, _: Size) -> Result<()> {
        Ok(())
    }

    fn running(&self) -> Option<String> {
        None
    }

    fn directory(&self) -> Option<PathBuf> {
        None
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.link.hide(self.pane);
    }
}

impl Speaker {
    fn send(&mut self) {
        let answer = self.talk.take_answer();
        if !answer.is_empty() {
            self.to.answer(answer);
        }
        let lines = self.talk.take_lines();
        if !lines.is_empty() {
            self.to.write(lines);
        }
        let mut waits = locked(&self.waits);
        if !self.talk.waits() {
            waits.since = None;
            if std::mem::take(&mut waits.watched) {
                drop(waits);
                self.heard.news(News::Answered);
            }
        } else if waits.since.is_none() {
            waits.since = Some(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, Sender, channel};

    /// Does something on each output, and passes it on.
    struct On(Sender<Vec<u8>>, Box<dyn FnMut() + Send>);

    impl Sink for On {
        fn output(&mut self, bytes: &[u8]) {
            (self.1)();
            let _ = self.0.send(bytes.into());
        }
        fn exited(&mut self, _: u32) {}
    }

    /// A line, what goes out on it, and the news.
    fn line() -> (Link, Receiver<Vec<u8>>, Receiver<News>) {
        let ((sent, out), (told, news)) = (channel(), channel());
        let to = Writer::through(move |bytes, _| drop(sent.send(bytes)));
        (Link::new(Talk::new((80, 24), 10), to, move |n| drop(told.send(n))), out, news)
    }

    fn answers(many: usize) -> Vec<u8> {
        (0..many).flat_map(|n| format!("%begin 1 {n} 1\r\n%end 1 {n} 1\r\n").into_bytes()).collect()
    }

    const FIRST: &[u8] = b"%begin 1 1 0\r\n%end 1 1 0\r\n";

    fn all(out: &Receiver<Vec<u8>>) -> String {
        String::from_utf8(out.try_iter().flatten().collect()).unwrap()
    }

    /// Seven answers to what is asked at the start, and those to what the pane is.
    fn begin(link: &Link) {
        assert_eq!(link.feed(FIRST), None);
        assert_eq!(link.feed(&answers(7 + crate::pane::PARTS)), None);
    }

    #[test]
    fn a_console_that_asks_for_the_cursor_is_told_and_the_talk_goes_on() {
        let (link, out, _news) = line();
        begin(&link);
        all(&out);
        let bytes = b"\x1b[6n\x1b[3;5H%output %7 x\r\n\x1b[6n";
        assert_eq!(link.feed_through(bytes, Some((2, 4))), None);
        assert_eq!(all(&out), "\x1b[3;5R\x1b[3;5R");
        // Whoever has the terminal next gets what is not of the talk.
        assert_eq!(link.feed_through(b"\x1b[3;5H\x1b[?25h$ ", Some((2, 4))).unwrap(), b"\x1b[?25h$ ");
    }

    #[test]
    fn whoever_shows_a_pane_can_ask_while_it_draws() {
        let (link, out, _news) = line();
        let (drawn, seen) = channel();
        let inner = link.clone();
        let source = link.show(7, Box::new(move |writer| {
            let mut first = true;
            Box::new(On(drawn, Box::new(move || {
                // From this thread and from another one, which is waited for right here as if
                // it had a lock that is needed to draw.
                writer.write("a");
                let link = inner.clone();
                std::thread::spawn(move || link.ask(|talk| talk.typed(7, b"b"))).join().unwrap();
                if std::mem::take(&mut first) {
                    writer.answer(b"an answer".to_vec());
                }
            })))
        }));
        begin(&link);
        all(&out);
        link.feed(b"%output %7 hello\\015\r\n");
        assert_eq!(seen.try_iter().last().unwrap(), b"hello\r");
        let sent = all(&out);
        let (a, b) = (sent.find("-H 61").unwrap(), sent.find("-H 62").unwrap());
        assert!(a < b && sent.lines().count() == 2, "{sent}");
        source.writer().answer(b"\x1b[?62c".to_vec());
        assert_eq!(all(&out), "", "tmux has answered already");
        drop(source);
        link.feed(b"%output %7 more\r\n");
        assert_eq!(seen.try_iter().count(), 0);
    }

    #[test]
    fn who_counts_the_time_until_an_answer_hears_that_it_came() {
        let (link, _out, news) = line();
        begin(&link);
        link.feed(&answers(2));
        news.try_iter().for_each(drop);
        assert_eq!(link.waits_since(), None);
        // Nobody counts, so nobody is woken.
        link.ask(|talk| talk.typed(1, b"x"));
        link.feed(&answers(1));
        assert_eq!(news.try_iter().count(), 0);
        link.ask(|talk| talk.typed(1, b"x"));
        assert!(link.waits_since().is_some());
        link.feed(&answers(1));
        assert_eq!((link.waits_since(), news.try_iter().collect::<Vec<_>>()), (None, vec![News::Answered]));
        assert_eq!(news.try_iter().count(), 0);
    }

    #[test]
    fn nothing_follows_the_wish_to_detach() {
        let (link, out, news) = line();
        begin(&link);
        all(&out);
        link.ask(|talk| talk.typed(1, b"x"));
        link.detach();
        link.ask(|talk| talk.typed(1, b"rm"));
        let sent = all(&out);
        assert!(sent.contains("-H 78\n") && sent.ends_with("\n\n") && sent.lines().count() == 2, "{sent:?}");
        assert_eq!(link.feed(b"%exit\r\n\x1b\\$ "), Some(b"$ ".to_vec()));
        assert_eq!(news.try_iter().last(), Some(News::Over(None)));
        assert_eq!(all(&out), "\n", "for which it waits");
        link.detach();
        assert_eq!((all(&out), news.try_iter().count()), (String::new(), 0));
    }

    #[test]
    fn a_line_without_tmux_is_given_back_with_what_came() {
        let (link, out, news) = line();
        begin(&link);
        all(&out);
        link.feed(b"Killed\r\n$ ");
        link.ask(|talk| talk.typed(1, b"rm"));
        assert_eq!(all(&out), "");
        link.detach();
        assert_eq!(all(&out), "\n");
        assert_eq!(news.try_iter().last(), Some(News::Over(None)));
        assert_eq!(link.feed(b"\r\n$ "), Some(b"$ \r\n$ ".to_vec()));
        assert_eq!(link.feed(b"ls"), Some(b"ls".to_vec()));
        // Asked twice, as nothing came of the first.
        let (link, out, news) = line();
        begin(&link);
        link.detach();
        all(&out);
        link.detach();
        assert_eq!((all(&out).as_str(), news.try_iter().last()), ("\n", Some(News::Over(None))));
    }
}
