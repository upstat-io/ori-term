//! Which program runs on a pane and whether it asks something, told to those that listen and
//! shown in the titles that are made of it. No system says when that changes, but a program that
//! starts, ends or asks prints something. So a look follows shortly after output, and there is
//! none while nothing is printed, or nobody listens and no title needs it.

use crate::app::App;
use crate::console::{Console, Consoles};
use crate::titles::{self, Front, ProfileFormats};
use crate::tmux::Tie;
use ori_mux::{ContentId, Session};
use ori_pty::{Question, Running};
use ori_vt::Terminal;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::time::{Duration, Instant};

pub const EVENT: &str = "pane.program_changed";
pub const ASKED: &str = "pane.asked";

/// How long a pane has to be still, since a program starts a moment after its command
/// line is printed.
const STILL: Duration = Duration::from_millis(100);
/// One that never stops is looked at this often.
const PATIENCE: Duration = Duration::from_millis(500);
/// The same where only a title is made of what is found.
const TITLES: Duration = Duration::from_secs(2);

/// So many rows of a question are told, its end if it has more.
const ROWS: u64 = 8;

/// A line that was printed without an end.
#[derive(Debug, Clone, PartialEq)]
struct Open {
    /// Rows are numbered anew by a change of width.
    columns: usize,
    line: u64,
    text: String,
}

impl Open {
    fn of(terminal: &Terminal) -> Option<Self> {
        let (grid, cursor) = (terminal.grid(), terminal.cursor());
        if terminal.is_alternate() {
            return None;
        }
        let last = grid.number(cursor.row);
        let mut line = last;
        while line > 0 && last - line + 1 < ROWS && grid.line(line - 1).is_some_and(|row| row.wrapped) {
            line -= 1;
        }
        let text: String = (line..=last).filter_map(|n| grid.line(n)).map(|row| row.text(0..row.len())).collect();
        let text = text.trim_end().to_string();
        (cursor.column > 0 && !text.is_empty()).then_some(Self { columns: grid.size().columns, line, text })
    }

    /// What is typed into it makes it no other.
    fn is(&self, told: &Self) -> bool {
        if self.columns == told.columns { self.line == told.line } else { self.text.starts_with(&told.text) }
    }
}

/// When to look at a pane.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    due: Instant,
    last: Instant,
    /// It is made once more, as the one before was not enough.
    again: bool,
    /// Something else was to be found.
    begun: bool,
}

impl Look {
    fn after(before: Option<Self>, now: Instant, patience: Duration) -> Self {
        let last = before.map_or(now + patience, |b| b.last.min(now + patience));
        Self { due: (now + STILL).min(last), last, again: false, begun: before.is_some_and(|b| b.begun) }
    }

    /// Once more, as a pane that waits prints nothing that would have it looked at.
    fn again(now: Instant) -> Self {
        let due = now + TITLES;
        Self { due, last: due + STILL, again: true, begun: false }
    }

    /// The same where only a title wants it. A hidden pane is heard once after each look and then
    /// no more until the next, and one with gaps in its output is still again and again. So for
    /// the limit to hold, it counts from the look before.
    fn for_title(before: Option<Self>, looked: Option<Instant>, now: Instant) -> Self {
        let look = Self::after(before, now, TITLES);
        Self { due: looked.map_or(look.due, |at| look.due.max(at + TITLES)), ..look }
    }

    /// Whether it is due since nothing more was printed.
    fn is_still(self) -> bool {
        self.due < self.last
    }
}

/// Whether what goes to a program is Enter or ends with it. A paste can be long, so it is not gone
/// through.
pub fn enters(bytes: &[u8]) -> bool {
    // Some programs want each key as a number, and that of Enter is 13.
    matches!(bytes.last(), Some(b'\r' | b'\n')) || bytes.starts_with(b"\x1b[13")
}

#[derive(Default)]
pub struct Watched {
    looks: BTreeMap<ContentId, Look>,
    /// When each was last looked at.
    looked: BTreeMap<ContentId, Instant>,
    /// Where a command may have started or ended, of which nothing was heard yet.
    begun: BTreeSet<ContentId>,
    /// What ran at the last look.
    known: BTreeMap<ContentId, Option<String>>,
    /// The question that was told last, while it stands.
    asked: BTreeMap<ContentId, Open>,
}

impl Watched {
    pub fn next(&self) -> Option<Instant> {
        self.looks.values().map(|l| l.due).min()
    }

    /// A pane printed something, and somebody listens or a title is made of what runs there.
    fn printed(&mut self, content: ContentId, now: Instant, listened: bool) {
        let begun = self.begun.remove(&content);
        if begun {
            self.looked.remove(&content);
        }
        let before = self.looks.get(&content).copied();
        let look = if listened || begun { Look::after(before, now, PATIENCE) } else { Look::for_title(before, self.looked.get(&content).copied(), now) };
        self.looks.insert(content, Look { begun: begun || look.begun, ..look });
    }

    /// Something else may be in front of a pane now, which is worth a look as soon as it prints,
    /// however long ago the last one was.
    pub fn begins(&mut self, content: ContentId) {
        self.begun.insert(content);
    }

    /// Takes out what is due, all of which is looked at now.
    fn due(&mut self, now: Instant) -> Vec<(ContentId, Look)> {
        let (late, mut due): (Vec<_>, Vec<_>) = self.looks.extract_if(.., |_, l| l.due <= now).partition(|(_, l)| l.again);
        // One that is stuck takes the time of all behind it. The other way round that is none of
        // those that waited for it.
        due.extend(late.into_iter().rev());
        self.looked.extend(due.iter().map(|(content, _)| (*content, now)));
        due
    }

    /// There was no answer in time. One that never comes must not wake the app for ever.
    fn unanswered(&mut self, content: ContentId, look: Look, now: Instant) {
        if !look.again {
            self.looks.insert(content, Look::again(now));
        }
    }

    /// The same is in front as before. A program can take longer to start than its command line is
    /// still, and if it prints nothing then, no output would have it looked for.
    fn unchanged(&mut self, content: ContentId, look: Look, now: Instant) {
        if look.begun {
            self.looks.insert(content, Look::again(now));
        }
    }

    /// Forgets the panes that are gone.
    fn keep(&mut self, consoles: &Consoles) {
        self.looked.retain(|content, _| consoles.contains_key(content));
        self.begun.retain(|content| consoles.contains_key(content));
        self.known.retain(|content, _| consoles.contains_key(content));
        self.asked.retain(|content, _| consoles.contains_key(content));
    }
}

/// Marks the panes whose tabs have titles that looks are needed for, and says which of them were
/// not marked before.
fn newly_titled(session: &Session, consoles: &mut Consoles, all: &ProfileFormats) -> Vec<ContentId> {
    let tabs = session.windows().iter().flat_map(|w| w.tabs());
    let current = tabs.filter_map(|tab| Some((tab, tab.current()?.content)));
    let asked: HashSet<_> = current.filter(|(tab, content)| consoles.get(content).is_some_and(|c| titles::is_asked(tab, all, c.profile.as_deref()))).map(|(_, content)| content).collect();
    let new = consoles.iter_mut().filter_map(|(content, console)| {
        let titled = asked.contains(content);
        let before = std::mem::replace(&mut console.titled, titled);
        (titled && !before).then_some(*content)
    });
    new.collect()
}

/// Has all titles looked for anew if the formats of the settings are others. Says whether they are.
fn reformatted(consoles: &mut Consoles, before: &ProfileFormats, now: &ProfileFormats) -> bool {
    let other = before != now;
    if other {
        consoles.values_mut().for_each(|c| c.titled = false);
    }
    other
}

/// Asks what is in front of a pane, and if it is for a title what that was started with. None if
/// there was no answer in time.
fn asked(console: &Console, for_title: bool, question: &Question) -> Option<Option<Running>> {
    // Another machine and tmux say no more than the name.
    if for_title && !console.is_hosted() && !matches!(console.tmux, Some(Tie::Pane { .. })) {
        return console.pane.command_within(question);
    }
    Some(console.pane.running_within(question)?.map(|name| Running { name, arguments: None }))
}

/// Keeps for the title what a look that began at this time found, and the folder if that is wanted
/// and the shell does not report it.
fn take_in(console: &mut Console, front: Option<&Running>, at: Instant, with_folder: bool) {
    let is_hosted = console.is_hosted();
    console.way.found(front.map(|r| Front::of(r.name.clone(), r.arguments.as_deref())), is_hosted, at);
    if with_folder && !is_hosted && console.directory.is_none() {
        // The folder of another person's program is not told, and mostly it is the same.
        console.found = console.pane.directory().or(console.found.take());
    }
}

/// Looks at once for all that a title can be made of, whether a format needs it yet or not.
fn look_whole(console: &mut Console) {
    let at = Instant::now();
    let found = asked(console, true, &Question::within(crate::typing::PATIENCE)).filter(|_| console.pane.ended.is_none());
    // Of a program that is stuck the folder can take as long.
    if let Some(front) = found {
        take_in(console, front.as_ref(), at, true);
    }
}

impl App {
    /// Has a preview of any format show what the title will be. It is for the one moment when
    /// somebody begins to write one.
    pub fn look_for_preview(&mut self, content: ContentId) {
        self.consoles.get_mut(&content).into_iter().for_each(look_whole);
    }

    /// Has a pane looked at that just printed something. `turned` if its shell says that a command
    /// started or ended.
    pub fn watch(&mut self, content: ContentId, turned: bool) {
        let listened = self.is_told(EVENT) || self.is_told(ASKED);
        if listened || self.consoles.get(&content).is_some_and(|c| c.titled) {
            if turned {
                self.watched.begins(content);
            }
            self.watched.printed(content, Instant::now(), listened);
        }
    }

    /// Has the panes looked at that a title is made of from now on, as they may print nothing.
    pub fn look_for_titles(&mut self) {
        for content in newly_titled(&self.session, &mut self.consoles, &self.settings.now.tab_formats) {
            // The look before may have been for less than this title needs.
            self.watch(content, true);
        }
    }

    /// The settings were read again. With other formats another look can be needed.
    pub fn follow_formats(&mut self, before: &ProfileFormats) {
        // The panes are gone through at the end of this turn.
        self.walked.marked |= reformatted(&mut self.consoles, before, &self.settings.now.tab_formats);
    }

    /// Takes in what a look that began at this time found in front of a pane, and shows it if that
    /// makes another title.
    fn retitle(&mut self, content: ContentId, front: Option<&Running>, at: Instant) {
        let Some((_, spot)) = self.session.showing(content) else { return };
        let Some((window, tab)) = self.session.window(spot.window).zip(self.session.tab(spot.tab)) else { return };
        let before = self.formatted(window, tab, false);
        let Some(console) = self.consoles.get_mut(&content) else { return };
        let with_folder = titles::shows_folder(tab, &self.settings.now.tab_formats, console.profile.as_deref());
        take_in(console, front, at, with_folder);
        let is_active = window.active().id() == spot.tab;
        if self.formatted(window, tab, false) != before {
            self.windows.iter_mut().filter(|w| w.id == spot.window).for_each(|w| w.refresh_bars());
            if is_active {
                self.entitle();
            }
        }
    }

    /// Looks at the panes that are due, and tells what changed.
    pub fn look_at_programs(&mut self) {
        let now = Instant::now();
        let due = self.watched.due(now);
        if due.is_empty() {
            return;
        }
        self.watched.keep(&self.consoles);
        let asks = self.is_told(ASKED);
        let listened = asks || self.is_told(EVENT);
        // Before looking, or what comes meanwhile would be missed. One look is for all of them.
        due.iter().filter_map(|(content, _)| self.consoles.get(content)).for_each(|c| c.pane.listen());
        let question = Question::within(crate::typing::PATIENCE);
        for (content, look) in due {
            let Some(console) = self.consoles.get(&content) else { continue };
            let (titled, at) = (console.titled, Instant::now());
            // What the first look was for may be gone since.
            if look.again && (console.pane.ended.is_some() || !(titled || listened)) {
                continue;
            }
            // One question is for the title and for those that listen. Without an answer all stays as
            // it was told.
            let Some(found) = asked(console, titled, &question) else {
                self.watched.unanswered(content, look, now);
                continue;
            };
            if titled {
                if console.pane.ended.is_none() && console.way.front().map(|f| &f.program) == found.as_ref().map(|r| &r.name) {
                    self.watched.unchanged(content, look, now);
                }
                self.retitle(content, found.as_ref(), at);
            }
            let Some(console) = self.consoles.get(&content).filter(|_| listened) else { continue };
            let runs = found.map(|r| r.name);
            // A shell that waits for a command asks nothing.
            let open = if asks && runs.is_some() { console.pane.with(Open::of) } else { None };
            let hidden = open.as_ref().and_then(|_| console.pane.hides());
            if asks && !look.is_still() {
                self.watched.looks.insert(content, Look::after(None, now, PATIENCE));
            } else if let Some(open) = open {
                let told = self.watched.asked.get(&content).is_some_and(|told| open.is(told));
                if !told {
                    let text = open.text.clone();
                    self.watched.asked.insert(content, open);
                    self.tell_of(content, ASKED, json!({ "text": text, "hidden": hidden }));
                }
            } else {
                self.watched.asked.remove(&content);
            }
            let before = self.watched.known.insert(content, runs.clone());
            if before.unwrap_or_default() != runs {
                self.tell_of(content, EVENT, json!({ "program": runs }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::mouse::{console, console_of};
    use ori_mux::title::{Form, Format, Formats};
    use ori_mux::{Part, Place, Side};
    use ori_vt::grid::Size;

    #[test]
    fn a_look_waits_for_stillness_but_not_for_ever() {
        let start = Instant::now();
        let first = Look::after(None, start, PATIENCE);
        assert_eq!(first.due, start + STILL);
        let mut look = first;
        for n in 1..=20 {
            look = Look::after(Some(look), start + n * STILL / 2, PATIENCE);
        }
        assert_eq!(look.due, start + PATIENCE);
        assert!(first.is_still() && !look.is_still());
        // After that look it begins anew.
        assert_eq!(Look::after(None, start + PATIENCE, PATIENCE).due, start + PATIENCE + STILL);
        // For a title alone it is once in two seconds, however much is printed.
        let busy = (1..=100).fold(Look::after(None, start, TITLES), |look, n| Look::after(Some(look), start + n * STILL / 2, TITLES));
        assert_eq!(busy.due, start + Duration::from_secs(2));
    }

    /// Prints every so often for a minute, each time heard only if no look is waited for, as it is
    /// with a hidden pane. Says when it was looked at.
    fn looks(gap: Duration, listened: bool) -> Vec<Duration> {
        let (start, pane, mut watched, mut looks) = (Instant::now(), ContentId(1), Watched::default(), Vec::new());
        let mut now = start;
        while now < start + Duration::from_secs(60) {
            if watched.next().is_none() {
                watched.printed(pane, now, listened);
            }
            now += gap;
            if let Some(due) = watched.next().filter(|due| *due <= now) {
                assert_eq!(watched.due(due).len(), 1);
                looks.push(due - start);
            }
        }
        looks
    }

    #[test]
    fn a_title_costs_one_look_in_two_seconds_whatever_gaps_the_output_has() {
        for gap in [10, 150, 700, 1900].map(Duration::from_millis) {
            let all = looks(gap, false);
            assert_eq!(all[0], STILL, "a quiet pane is looked at at once");
            assert!(all.windows(2).all(|w| w[1] - w[0] >= TITLES), "{gap:?}: {all:?}");
            assert!(all.len() >= 15, "{gap:?}: {all:?}");
        }
        assert!(looks(Duration::from_millis(150), true).len() > 150, "those that listen are told soon");
    }

    #[test]
    fn the_last_output_has_its_look_and_a_pane_that_rested_has_it_at_once() {
        let (start, pane, mut watched) = (Instant::now(), ContentId(1), Watched::default());
        watched.printed(pane, start, false);
        let first = start + STILL;
        watched.due(first);
        watched.printed(pane, first + STILL, false);
        assert_eq!(watched.next(), Some(first + TITLES));
        watched.due(first + TITLES);
        assert_eq!(watched.next(), None, "nothing was printed since");
        let later = first + 3 * TITLES;
        watched.printed(pane, later, false);
        assert_eq!(watched.next(), Some(later + STILL));
    }

    /// Looks at all that is due until then, and says when.
    fn looked(watched: &mut Watched, until: Instant) -> Vec<Instant> {
        std::iter::from_fn(|| watched.next().filter(|due| *due <= until).inspect(|due| drop(watched.due(*due)))).collect()
    }

    #[test]
    fn a_command_has_its_name_at_once_however_lately_the_keys_were_echoed() {
        let (start, pane, mut watched) = (Instant::now(), ContentId(1), Watched::default());
        watched.printed(pane, start, false);
        assert_eq!(looked(&mut watched, start + STILL), [start + STILL]);
        // A key every 80 ms, none of which is worth a look of its own.
        let keys: Vec<_> = (2..12).map(|n| start + n * Duration::from_millis(80)).collect();
        for key in &keys {
            watched.printed(pane, *key, false);
            assert_eq!(looked(&mut watched, *key), []);
        }
        let enter = keys[9] + Duration::from_millis(80);
        watched.begins(pane);
        watched.printed(pane, enter, false);
        assert_eq!(watched.next(), Some(enter + STILL));
        watched.due(enter + STILL);
        // From there the two seconds count again.
        watched.printed(pane, enter + 2 * STILL, false);
        assert_eq!(watched.next(), Some(enter + STILL + TITLES));
        watched.due(enter + STILL + TITLES);
        // One that prints without a pause from its start is not waited for long.
        let begun = enter + 2 * TITLES;
        watched.begins(pane);
        let flood = (0..100).map(|n| begun + n * STILL / 10);
        flood.for_each(|now| watched.printed(pane, now, false));
        assert_eq!(watched.next(), Some(begun + PATIENCE));
    }

    #[test]
    fn output_that_runs_on_is_looked_at_once_in_two_seconds_after_its_start() {
        let (start, pane, mut watched, mut looks) = (Instant::now(), ContentId(1), Watched::default(), Vec::new());
        watched.begins(pane);
        // All of it is heard, as in a tab in view.
        for n in 0..3000 {
            let now = start + n * Duration::from_millis(10);
            looks.extend(looked(&mut watched, now));
            watched.printed(pane, now, false);
        }
        assert_eq!(looks[0], start + PATIENCE);
        assert!(looks.windows(2).all(|l| l[1] - l[0] >= TITLES), "{:?}", looks.len());
        assert!((14..=16).contains(&looks.len()), "{}", looks.len());
    }

    /// Looks at what a program does that is in front from then on and prints nothing, until nothing
    /// is due any more. Says when it was looked at, and whether it was found.
    fn found(watched: &mut Watched, from: Option<Instant>) -> (Vec<Instant>, bool) {
        let (mut looks, mut known) = (Vec::new(), false);
        while let Some(now) = watched.next() {
            for (pane, look) in watched.due(now) {
                let runs = from.is_some_and(|from| now >= from);
                if runs == known {
                    watched.unchanged(pane, look, now);
                }
                known = runs;
            }
            looks.push(now);
        }
        (looks, known)
    }

    #[test]
    fn a_program_that_starts_slowly_and_prints_nothing_is_looked_for_once_more() {
        let (start, pane, mut watched) = (Instant::now(), ContentId(1), Watched::default());
        let once_more = [start + STILL, start + STILL + TITLES];
        watched.begins(pane);
        watched.printed(pane, start, false);
        assert_eq!(found(&mut watched, Some(start + Duration::from_millis(700))), (once_more.into(), true));
        // One that is there in time needs no second look, and an empty command line no third one.
        let start = start + 5 * TITLES;
        watched.begins(pane);
        watched.printed(pane, start, false);
        assert_eq!(found(&mut watched, Some(start)), (vec![start + STILL], true));
        let start = start + 5 * TITLES;
        watched.begins(pane);
        watched.printed(pane, start, false);
        assert_eq!(found(&mut watched, None), (vec![start + STILL, start + STILL + TITLES], false));
        // Output alone starts nothing.
        let start = start + 5 * TITLES;
        watched.printed(pane, start, false);
        assert_eq!(found(&mut watched, None), (vec![start + STILL], false));
    }

    #[test]
    fn enter_and_the_marks_of_one_command_have_it_looked_for_once_more_together() {
        let (start, pane, mut watched) = (Instant::now(), ContentId(1), Watched::default());
        // The shell marks the start and the end, the end after the first look.
        watched.begins(pane);
        watched.printed(pane, start, false);
        watched.begins(pane);
        watched.printed(pane, start + STILL / 2, false);
        let first = start + STILL / 2 + STILL;
        let (_, look) = watched.due(first)[0];
        watched.unchanged(pane, look, first);
        let end = first + 3 * STILL;
        watched.begins(pane);
        watched.printed(pane, end, false);
        assert_eq!(found(&mut watched, None).0, [end + STILL, end + STILL + TITLES]);
    }

    #[test]
    fn enter_is_known_in_whatever_form_a_program_wants_it() {
        for bytes in ["\r", "make\n", "\x1b[13;28;13;1;0;1_", "\x1b[13u", "\x1b[13;2u"] {
            assert!(enters(bytes.as_bytes()), "{bytes:?}");
        }
        for bytes in ["", "a", "13", "\x1b[A", "\x1b[65;30;97;1;0;1_", "\x1b[1;3C"] {
            assert!(!enters(bytes.as_bytes()), "{bytes:?}");
        }
    }

    #[test]
    fn a_look_without_an_answer_is_made_once_more_and_the_stuck_one_last() {
        let (start, mut watched) = (Instant::now(), Watched::default());
        let panes = [1, 2, 3].map(ContentId);
        panes.iter().for_each(|pane| watched.printed(*pane, start, false));
        let first = watched.due(start + STILL);
        assert_eq!(first.iter().map(|(pane, _)| *pane).collect::<Vec<_>>(), panes);
        first.into_iter().for_each(|(pane, look)| watched.unanswered(pane, look, start + STILL));
        assert_eq!(watched.next(), Some(start + STILL + TITLES));
        let second = watched.due(start + STILL + TITLES);
        assert_eq!(second.iter().map(|(pane, _)| pane.0).collect::<Vec<_>>(), [3, 2, 1]);
        assert!(second.iter().all(|(_, look)| look.is_still()), "it was not the output that put it off");
        second.into_iter().for_each(|(pane, look)| watched.unanswered(pane, look, start + STILL + TITLES));
        assert_eq!(watched.next(), None, "a stuck pane wakes nobody for ever");
        // What it prints later is worth both looks again.
        let later = start + 3 * TITLES;
        watched.printed(panes[0], later, false);
        let (pane, look) = watched.due(later + STILL)[0];
        watched.unanswered(pane, look, later + STILL);
        assert_eq!(watched.next(), Some(later + STILL + TITLES));
    }

    fn all(local: &str) -> ProfileFormats {
        ProfileFormats::from([(None, Formats { local: Format::read(local), ..Formats::default() })])
    }

    /// Two tabs, of which the first has two panes with the keyboard in the second.
    fn some() -> (Session, Consoles) {
        let mut session = Session::default();
        let first = session.open(ContentId(1), Place::NewWindow).unwrap().0;
        session.open(ContentId(2), Place::Beside(first, Side::Right)).unwrap();
        session.open(ContentId(3), Place::Bar(session.windows()[0].id(), 1)).unwrap();
        (session, (1..=3).map(|n| (ContentId(n), console("").0)).collect())
    }

    #[test]
    fn only_the_panes_are_looked_at_that_a_title_is_made_of() {
        let (mut session, mut consoles) = some();
        let mut new = |session: &Session, all: &ProfileFormats| {
            let mut new: Vec<_> = newly_titled(session, &mut consoles, all).into_iter().map(|c| c.0).collect();
            new.sort();
            new
        };
        assert!(new(&session, &ProfileFormats::new()).is_empty(), "without a format nothing is looked for");
        assert!(new(&session, &all("%w %p %#")).is_empty(), "the app knows that by itself");
        assert_eq!(new(&session, &all("%n")), [2, 3]);
        assert!(new(&session, &all("%n")).is_empty(), "from then on they are looked at when they print");
        let first = session.windows()[0].tabs()[0].id();
        let one = session.tab(first).unwrap().panes()[0].id;
        session.focus_pane(one).unwrap();
        assert_eq!(new(&session, &all("%n")), [1], "the tab goes by another pane");
        session.name_tab(first, Some("mine".into())).unwrap();
        assert!(new(&session, &all("%n")).is_empty());
        session.name_tab(first, None).unwrap();
        assert_eq!(new(&session, &all("%n")), [1], "a name that is gone");
        session.close(Part::Tab(first)).unwrap();
        assert!(new(&session, &ProfileFormats::new()).is_empty());
        session.format_tab(session.windows()[0].tabs()[0].id(), Formats { local: Format::read("%d"), ..Formats::default() }).unwrap();
        assert_eq!(new(&session, &ProfileFormats::new()), [3], "a format of the tab alone");
    }

    #[test]
    fn other_settings_have_nothing_looked_at_and_other_formats_only_what_they_need() {
        let (session, mut consoles) = some();
        let work = ProfileFormats::from([(Some("Work".into()), all("%d").remove(&None).unwrap())]);
        consoles.get_mut(&ContentId(3)).unwrap().profile = Some("Work".into());
        assert_eq!(newly_titled(&session, &mut consoles, &all("%n")), [ContentId(2)]);
        assert!(!reformatted(&mut consoles, &all("%n"), &all("%n")));
        assert_eq!(newly_titled(&session, &mut consoles, &all("%n")), [], "nothing of it was changed");
        // The program is known, and the folder is not.
        assert!(reformatted(&mut consoles, &all("%n"), &all("%d")));
        assert_eq!(newly_titled(&session, &mut consoles, &all("%d")), [ContentId(2)]);
        assert!(reformatted(&mut consoles, &all("%d"), &work));
        assert_eq!(newly_titled(&session, &mut consoles, &work), [ContentId(3)]);
        assert!(reformatted(&mut consoles, &work, &all("%w")));
        assert_eq!(newly_titled(&session, &mut consoles, &all("%w")), []);
        assert!(consoles.values().all(|c| !c.titled));
    }

    #[test]
    fn the_preview_of_a_format_is_the_title_that_the_tab_gets() {
        let mut session = Session::default();
        let tab = session.open(ContentId(1), Place::NewWindow).map(|_| session.windows()[0].tabs()[0].id()).unwrap();
        let spec = ori_pty::Spec { command: vec!["bash".into()], directory: Some("/srv/shop".into()), ..Default::default() };
        let mut consoles = Consoles::from([(ContentId(1), console_of(&spec, "").0)]);
        let preview = |consoles: &Consoles| titles::preview("%d : %n", Form::Local, &consoles[&ContentId(1)].known(), Some(1));
        assert_eq!(preview(&consoles).unwrap(), "bash", "nobody asked for the folder yet");
        look_whole(consoles.get_mut(&ContentId(1)).unwrap());
        let shown = preview(&consoles).unwrap();
        assert_eq!(shown, "shop : bash");
        // Applied, the tab is looked at for what its format needs.
        let mut after = Consoles::from([(ContentId(1), console_of(&spec, "").0)]);
        session.format_tab(tab, Formats { local: Format::read("%d : %n"), ..Formats::default() }).unwrap();
        let tab = session.tab(tab).unwrap();
        take_in(after.get_mut(&ContentId(1)).unwrap(), None, Instant::now(), titles::shows_folder(tab, &ProfileFormats::new(), None));
        let title = titles::called(&session.windows()[0], tab, &ProfileFormats::new(), |c| after.get(&c).map(Console::known));
        assert_eq!(title, Some(shown));
    }

    #[test]
    fn a_question_is_a_line_without_an_end_and_stays_one_while_it_is_answered() {
        let mut t = Terminal::new(Size { rows: 4, columns: 10 }, 100);
        let mut print = |text: &str| {
            t.advance(text.as_bytes());
            Open::of(&t)
        };
        assert_eq!(print("done\r\n"), None);
        let first = print("Name: ").unwrap();
        assert_eq!(first.text, "Name:");
        assert!(print("me").unwrap().is(&first), "an answer is no question");
        let second = print("\r\nName: ").unwrap();
        assert!(!second.is(&first), "the same again is another");
        assert_eq!(print("\r\nGo on with all of it? ").unwrap().text, "Go on with all of it?");
        assert_eq!(print(&"x".repeat(500)).unwrap().text.len(), 10 * (ROWS as usize - 1) + 2, "no more than the end of a long one");
        assert_eq!(print("\x1b[?1049h\x1b[Hfile"), None, "a full-screen program asks nothing");
    }
}
