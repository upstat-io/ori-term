//! What programs do in their panes, and what follows from it.

use crate::access::Access;
use crate::app::App;
use crate::chrome::News;
use crate::clipboard::Which;
use crate::clipboard::asking::Request;
use crate::closing::STUCK;
use crate::console::{Console, directory};
use crate::installed;
use crate::marks::{self, Announce};
use crate::pane::{Begin, regrouped};
use crate::printed;
use crate::screen::Next;
use crate::settings::{Restore, Stays};
use crate::sight::{self, Around, Glass};
use crate::titles::{self, Names, Where};
use crate::tmux::Tie;
use crate::window::Window;
use ori_mux::{ContentId, Part, Spot, TabId, WindowId};
use ori_pty::Spec;
use ori_vt::Event;
use ori_vt::mode::Mode;
use ori_vt::music::Note;
use ori_vt::terminal::Wish;
use serde_json::json;
use std::mem::discriminant;
use std::time::{Duration, Instant};
use winit::event_loop::ActiveEventLoop;

/// What a program ends with that the system ended: by a signal, or as Windows does when a
/// console goes or a process is stopped.
const KILLED: [u32; 5] = [128 + 1, 128 + 9, 128 + 15, 0xC000_013A, 0x4001_0004];

/// What stands in a pane whose program ended, and what is said if it does not start again.
const ENDED: &str = "{program} exited with code {code}. Press Enter to run it again or Ctrl+D to close the pane.";
const DONE: &str = "{program} exited. Press Enter to run it again or Ctrl+D to close the pane.";

fn glasses(windows: &[Window]) -> impl Iterator<Item = Glass> + Clone {
    windows.iter().map(|w| Glass { id: w.id, covered: w.covered, pictured: w.picture.pictured })
}

/// Whether a pane stays when its program has ended with this code. `edits` is for the editor that
/// shows what another pane printed.
fn stays(by: Stays, code: u32, typed: bool, edits: bool) -> bool {
    match by {
        // One that failed before anyone typed has something to say, and would take it along. In an
        // editor everyone types, and that says nothing about how it ended.
        Stays::Failed => code != 0 && (edits || !typed),
        // Whoever quits the editor is done with the text, and nothing is left to read.
        Stays::Always => code != 0 || !edits,
        Stays::Never => false,
    }
}

/// What a batch of events comes to, however many there were.
#[derive(Default)]
struct Heard<'a> {
    /// The title or the name for the tab is another.
    titled: bool,
    /// The folder is another.
    placed: bool,
    /// The same for one on another machine, which only titles made by a format show.
    far: bool,
    /// The title or the folder was told, though it may be the same. Shells that mark no
    /// commands show a prompt by nothing else.
    prompted: bool,
    rung: bool,
    /// The bell itself, with the tone that the program wants for it, if any.
    bell: Option<Option<&'a Note>>,
    /// The program chose another pointer.
    shaped: bool,
    /// The progress or what a program says that it does is another.
    moved: bool,
    /// The colour for the tab is another.
    colored: bool,
    /// A command started or ended, or the folder is another.
    changed: bool,
    /// A command started or ended, so that something else is in front.
    turned: bool,
    /// How long the command took that ended last.
    took: Option<Duration>,
    /// What a command ended with that the person should know of.
    ended: Option<i32>,
    clipboard: Option<&'a [u8]>,
    primary: Option<&'a [u8]>,
}

/// Where a pane stands in its tab and window, for what they show of it.
#[derive(Clone, Copy)]
struct Stand {
    /// It has the keyboard in its tab, which then goes by its title, folder and colour.
    leads: bool,
    /// The tab has a name that the person gave it.
    named: bool,
    /// A format says what the tab is called, from its title and its folder.
    formatted: bool,
    /// The tab is the one in front.
    shown: bool,
    /// A picture of the tab is shown, with the title and the folder.
    pictured: bool,
}

impl Heard<'_> {
    fn is_renamed(&self) -> bool {
        self.titled || self.placed
    }

    /// Whether the bars around the panes say something else now.
    fn is_told(&self, at: Stand) -> bool {
        let title = self.titled && (!at.named || at.pictured || at.formatted);
        let folder = self.placed && (at.shown || at.pictured) || at.formatted && (self.placed || self.far);
        self.moved || at.leads && (title || folder || self.colored)
    }
}

impl Console {
    /// Takes in what is of this pane alone, and says what else has to follow.
    fn gather<'a>(&mut self, events: &'a [Event], shown: bool, watched: bool, announce: Announce, tells: bool) -> Heard<'a> {
        let mut heard = Heard::default();
        let calls = self.pane.with(|t| t.mode(Mode::BellAttention));
        let (before, mut recolored, mut doing) = ((self.progress, self.tab), false, false);
        for event in events {
            match event {
                Event::Title(title) => {
                    heard.titled |= self.set_title(title.clone());
                    heard.prompted = true;
                }
                Event::TabTitle(name) => heard.titled |= self.name_tab(name),
                Event::Directory(reported) => {
                    let to = directory(reported).or_else(|| installed::inside(&self.command, reported));
                    let (moves, far) = self.move_to(reported, to);
                    heard.placed |= moves;
                    heard.far |= far;
                    heard.changed |= moves;
                    heard.prompted = true;
                }
                Event::Bell(tone) => {
                    heard.rung |= calls;
                    heard.bell = Some(tone.as_ref());
                }
                Event::Attention => heard.rung = true,
                Event::Progress(progress) => self.progress = progress.filter(|_| tells),
                Event::PointerShape => heard.shaped = true,
                Event::Status => doing = true,
                Event::PaletteChanged => recolored = true,
                Event::CommandStarted => {
                    self.started = Some(Instant::now());
                    (heard.changed, heard.turned) = (true, true);
                }
                // Shells tell of an end at every prompt, whether anything ran or not.
                Event::CommandFinished { exit } => {
                    // A program that was killed never says that it is done.
                    self.progress = None;
                    heard.took = self.started.take().map(|s| s.elapsed());
                    (heard.changed, heard.turned) = (true, true);
                    if let Some(offer) = self.offer.take() {
                        let _ = self.pane.offer(offer.told());
                    }
                    if announce.on && heard.took.is_some_and(|t| t >= announce.after) && !watched {
                        heard.rung = true;
                        heard.ended = Some(exit.unwrap_or(0));
                        self.done = (!shown).then_some(exit.unwrap_or(0) == 0);
                    }
                }
                Event::ClipboardWrite { selection, data } => *(if selection.contains('p') { &mut heard.primary } else { &mut heard.clipboard }) = Some(data),
                _ => {}
            }
        }
        // Looked up once, however many colours were set.
        if recolored {
            self.tab = self.pane.with(|t| t.palette().tab());
        }
        heard.moved = self.progress != before.0;
        heard.colored = self.tab != before.1;
        heard.moved |= doing && self.show_doing(tells);
        heard
    }
}

impl App {
    /// Output that nobody can see wakes the app no more once its tab is marked.
    pub fn quieten(&mut self) {
        let listened = self.plugins.hear(printed::EVENT) || self.plugins.hear(crate::watching::EVENT) || self.plugins.hear(crate::watching::ASKED);
        let around = Around { made: Console::made(), regrouped: regrouped(), listened, awaited: self.told.due().is_some() };
        let due = self.walked.is_due(&self.session, glasses(&self.windows), around);
        // A shown pane that stayed quiet would look frozen, so tests and trials go on to see
        // that there was nothing to do.
        if !due && !cfg!(debug_assertions) {
            return;
        }
        if due {
            self.look_for_titles();
            self.entitle();
        }
        let (mut missed, mut turned, mut resting) = (Vec::new(), Vec::new(), Vec::new());
        for (pane, sight) in sight::walk(&self.session, glasses(&self.windows)) {
            let Some(console) = self.consoles.get(&pane.content) else { continue };
            let seen = sight.drawn || !console.news || listened || console.titled || self.told.hears(pane.content);
            if console.pane.set_seen(seen) {
                missed.push(pane.content);
            }
            if !sight.kept && console.pane.is_drawn() {
                resting.push(pane.content);
            }
            // Of several that show the same one speaks for all, and as long as any is seen it is.
            let others = console.pane.common().is_some();
            let visible = sight.visible || others && sight::is_any_visible(&self.session, glasses(&self.windows),self.showing_same(pane.content).iter().map(|(_, spot)| *spot));
            if console.visible != visible && console.pane.acts() {
                turned.push((pane.content, visible));
            }
        }
        debug_assert!(due || missed.is_empty() && resting.is_empty(), "a pane is shown otherwise, and nothing said so");
        resting.iter().for_each(|content| self.consoles.get_mut(content).into_iter().for_each(|c| c.pane.rest()));
        turned.into_iter().for_each(|(content, visible)| crate::doing::tell_visible(&mut self.consoles, content, visible));
        missed.into_iter().for_each(|content| self.heard(content));
    }

    pub fn look_for_waiting(&mut self) {
        self.told.look(&self.consoles, |c| self.asleep.contains_key(&c));
    }

    pub fn heard(&mut self, content: ContentId) {
        let Some((pane, spot)) = self.session.showing(content) else { return };
        if self.consoles.get(&content).is_some_and(Console::is_misplaced) {
            self.place_again(spot.window, spot.tab);
        }
        // The person may be looking at the same program in another window.
        let beside = self.consoles.get(&content).is_some_and(|c| c.pane.common().is_some()) && self.is_looked_at(content);
        // The one that drops down has none while it is hidden, and its programs go on.
        let mut window = self.windows.iter_mut().find(|w| w.id == spot.window);
        let shown = window.is_some() && self.session.window(spot.window).is_some_and(|w| w.active().id() == spot.tab);
        let tab = self.session.tab(spot.tab);
        // The tab in front has no mark.
        let mark = |consoles: &_| tab.filter(|_| !shown).and_then(|t| News::of(t, consoles));
        let marked_before = mark(&self.consoles);
        let Some(console) = self.consoles.get_mut(&content) else { return };
        let watched = beside || shown && window.as_ref().is_some_and(|w| w.focused);
        let events = console.pane.events();
        let heard = console.gather(&events, shown, watched, self.settings.now.announce, self.settings.now.progress);
        let formatted = tab.is_some_and(|t| titles::is_formatted(t, &self.settings.now.tab_formats, console.profile.as_deref()));
        let at = Stand { leads: tab.is_some_and(|t| t.focused() == pane.id), named: tab.is_some_and(|t| t.name().is_some()), formatted, shown, pictured: window.as_ref().is_some_and(|w| w.picture.pictured == Some(spot.tab)) };
        // A screen reader is told the title of every pane in sight.
        let read = heard.titled && shown && window.as_ref().is_some_and(|w| w.access.as_ref().is_some_and(Access::wanted));
        let (renamed, told) = (heard.is_renamed(), heard.is_told(at) || read);
        let entitles = shown && at.leads && (renamed || heard.far);
        let Heard { prompted, rung, bell, shaped, changed, turned, took, ended, clipboard, primary, .. } = heard;
        let copied = [(Which::Clipboard, clipboard), (Which::Primary, primary)].map(|(which, data)| data.filter(|d| !d.is_empty()).map(|d| Request::Copied(which, d.to_vec())));
        if rung && let Some(window) = &mut window {
            window.call();
        }
        if bell.is_some() && shown && self.settings.now.bell_flash && let Some(window) = &mut window {
            window.flash(pane.id);
        }
        let bell = bell.map(Option::<&Note>::cloned);
        // Output out of sight is marked once, and costs no more frames.
        self.walked.marked |= !shown && !std::mem::replace(&mut console.news, true);
        console.news &= !shown;
        if entitles && let Some(((window, home), tab)) = window.as_mut().zip(self.session.window(spot.window)).zip(tab) {
            let names = Names { consoles: &self.consoles, asleep: &self.asleep, formats: &self.settings.now.tab_formats };
            window.entitle(&names.of(home, tab, Where::Desktop));
        }
        let told = told || mark(&self.consoles) != marked_before;
        match &mut window {
            Some(window) if told => window.refresh_bars(),
            Some(window) if shown || at.pictured => window.redraw(),
            _ => {}
        }
        if shaped && window.is_some_and(|w| w.under == crate::window::Under::Pane(pane.id)) {
            let at = self.windows.iter().position(|w| w.id == spot.window);
            at.into_iter().for_each(|at| self.point_again(at, self.keying.mods()));
        }
        if changed {
            self.changed();
        } else if renamed || prompted && self.settings.now.restore == Restore::Text {
            // What was printed before that prompt is to be kept too.
            self.retitled();
        }
        if let Some(tone) = bell {
            self.ring(spot.window, tone);
        }
        self.look_for_waiting();
        for event in &events {
            match event {
                Event::Variable { name, value } => self.set_variable(content, name, value.as_deref()),
                Event::CommandFinished { exit } if self.is_heard() => {
                    let command = took.and_then(|_| self.consoles.get(&content)?.pane.with(marks::last));
                    self.tell_of(content, crate::events::COMMAND_FINISHED, json!({ "exit": exit, "seconds": took.map(|t| t.as_secs_f64()), "command": command }));
                }
                Event::Status if self.is_heard() => {
                    let news = self.consoles.get(&content).map(|c| c.pane.with(crate::doing::news));
                    news.into_iter().for_each(|news| self.tell_of(content, crate::events::DOING, news));
                }
                _ => self.tell(content, event),
            }
        }
        copied.into_iter().flatten().for_each(|c| self.asks_clipboard(content, c));
        let mut wishes: Vec<Wish> = Vec::new();
        for event in events {
            match event {
                // Of many of one kind only the last would stay.
                Event::Wish(wish) => {
                    wishes.retain(|w| discriminant(w) != discriminant(&wish));
                    wishes.push(wish);
                }
                Event::Music(notes) => self.sing(notes),
                Event::Notify(notice) => self.announce(content, *notice),
                Event::NoticeClosed(id) => self.take_back(content, &id),
                Event::NoticesAsked(id) => self.tell_alive(content, &id),
                Event::Drag(said) => self.drag_said(content, said),
                Event::Clip(said) => self.clip_said(content, said),
                Event::ClipboardRead { selection, bell } => self.asks_clipboard(content, Request::Text { selection, bell }),
                _ => {}
            }
        }
        wishes.into_iter().for_each(|wish| self.wished(content, wish));
        if let Some(exit) = ended.filter(|_| self.consoles.get(&content).is_some_and(|c| c.pane.acts())) {
            self.announce_end(content, exit);
        }
        // Nobody waits for the name in a tab out of sight.
        self.watch(content, turned && shown);
        self.tell_printed(content);
    }

    /// Puts the panes of a window in their places, as one of them was given another size.
    fn place_again(&mut self, window: WindowId, tab: TabId) {
        let shown = self.session.window(window).map(|w| w.active()).filter(|t| t.id() == tab);
        if let Some((window, tab)) = self.windows.iter_mut().find(|w| w.id == window).zip(shown) {
            let result = window.arrange(tab, &mut self.consoles, &self.text);
            self.note(result);
        }
    }

    /// Whether any pane with the program of this one is where the person is.
    fn is_looked_at(&self, content: ContentId) -> bool {
        let focused = |spot: &Spot| self.windows.iter().any(|w| w.id == spot.window && w.focused) && self.session.window(spot.window).is_some_and(|w| w.active().id() == spot.tab);
        self.showing_same(content).iter().any(|(_, spot)| focused(spot))
    }

    pub fn exited(&mut self, event_loop: &ActiveEventLoop, content: ContentId, code: u32) {
        // It is the line to it that ended, of which there is news of its own.
        if self.hosts.is_over(content) {
            return;
        }
        // One that was closed did not come to its end, whatever it makes of that.
        let closed = self.shut.alive().any(|c| c == content);
        if let Some((given, ended)) = &mut self.given && *given == content && !closed {
            *ended = Some(code);
        }
        let number = self.consoles.get(&content).and_then(|c| c.pane.number());
        // Each pane with the program hears of its end, a closed one maybe first. One that still
        // shows it knows how it went.
        if !closed || self.shown_elsewhere(content).is_none() {
            self.starts.ended(content, number, if closed { 1 } else { code });
        }
        let (by, edits) = (self.settings.now.stays, self.edited.is_in(content));
        let killed = KILLED.contains(&code);
        // Nobody knows here what was typed in the others.
        let stays = self.consoles.get(&content).is_some_and(|console| console.pane.common().is_none() && stays(by, code, console.pane.typed, edits));
        if (stays || self.asks_before_last(event_loop, content, killed)) && let Some(console) = self.consoles.get_mut(&content) {
            let line = if code == 0 { DONE } else { ENDED };
            let line = line.replace("{code}", &code.to_string()).replace("{program}", &console.program);
            console.pane.end(code, &line);
            return self.heard(content);
        }
        if self.shut.alive().any(|c| c == content) {
            self.consoles.remove(&content);
            self.host.let_go();
        }
        self.shell_ends(killed);
        self.close_ended(event_loop, content);
    }

    /// Another pane that is open and has the program of this one. Other machines number their own.
    pub fn shown_elsewhere(&self, content: ContentId) -> Option<ContentId> {
        let number = |of: ContentId| self.consoles.get(&of).filter(|_| self.hosts.of(of).is_none()).and_then(|c| c.pane.number());
        let own = number(content)?;
        self.session.panes().map(|(p, _)| p.content).find(|other| *other != content && number(*other) == Some(own))
    }

    /// What the start gives back. Whoever asked for a command, as git does for an editor, hears how
    /// that went, and nothing good of one that was closed before its end.
    pub fn code(&self) -> u32 {
        self.given.map_or(0, |(_, ended)| ended.unwrap_or(1))
    }

    /// Runs the program of a pane once more, in its place and below what the last one printed.
    /// If that one still runs, it ends. It is what the pane was opened with that counts, and not what
    /// a profile says by now.
    pub fn run_again(&mut self, event_loop: &ActiveEventLoop, content: ContentId) -> anyhow::Result<()> {
        let host = self.hosts.of(content).map(String::from);
        let Some((console, (pane, _))) = self.consoles.get(&content).zip(self.session.showing(content)) else { return Ok(()) };
        let before = console.pane.written();
        let (pane, profile, steps) = (pane.id, console.profile.clone(), console.steps);
        let spec = Spec { command: console.command.clone(), directory: console.whereabouts(), host, inherited: console.inherited.clone(), ..self.options.spec.clone() };
        let spec = self.profiled(spec, profile.as_deref());
        let session = self.session.clone();
        // Late news of the old one, its end among it, must not reach the new one.
        self.opened += 1;
        let new = ContentId(self.opened);
        let begun = self.session.renew(pane, new).map_err(anyhow::Error::from).and_then(|()| {
            self.bring_up(event_loop, new, pane, &Begin { spec: &spec, left: None, before: &before, talks: false }, profile)
        });
        if begun.is_ok() {
            self.consoles.get_mut(&new).into_iter().for_each(|c| c.steps = steps);
            self.edited.passes(content, new);
            self.starts.passes(content, new, self.consoles.get(&new).and_then(|c| c.pane.number()));
            self.given = self.given.map(|given| if given.0 == content { (new, None) } else { given });
            if self.together.remove(&content) {
                self.together.insert(new);
            }
        } else {
            self.session = session;
        }
        self.settle(event_loop);
        begun
    }

    /// The same for one that has ended, as its line offers.
    pub fn start_again(&mut self, event_loop: &ActiveEventLoop, content: ContentId) {
        if let Err(why) = self.run_again(event_loop, content) {
            self.fail(STUCK.replace("{why}", &format!("{why:#}")));
        }
    }

    /// Changes to the settings that wait would be lost with the last pane, which nobody closed if
    /// its program ended by itself. Asks what is to become of them, and says whether the pane has
    /// to stay until there is an answer.
    fn asks_before_last(&mut self, event_loop: &ActiveEventLoop, content: ContentId, killed: bool) -> bool {
        if !self.settings.waits() || !self.are_the_last(|c| c == content) {
            return false;
        }
        // tmux has ended with it, and its panes do not wait for an answer.
        if matches!(self.consoles.get(&content).and_then(|c| c.tmux.as_ref()), Some(Tie::Gateway { .. })) {
            self.leave_tmux(content);
            self.settle(event_loop);
        }
        let Some(window) = self.session.showing(content).map(|(_, spot)| spot.window) else { return false };
        // The quick terminal may be hidden. Then its pane says what happened when it is shown again,
        // and closing that asks.
        if let Some(at) = self.windows.iter().position(|w| w.id == window) {
            self.asks_for_unsaved(at, Next::End(content, killed));
        }
        true
    }

    pub fn close_ended(&mut self, event_loop: &ActiveEventLoop, content: ContentId) {
        if self.asks_before_last(event_loop, content, false) {
            return;
        }
        let pane = self.session.showing(content).map(|(p, _)| p.id);
        if let Some(pane) = pane {
            let result = self.close(event_loop, Part::Pane(pane));
            self.note(result);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::mouse::console;
    use ori_vt::terminal::{Progress, ProgressState};

    #[test]
    fn a_pane_stays_as_the_setting_says_and_an_editor_that_was_quit_goes() {
        // Each time: ended well, and with an error before and after something was typed.
        let table = |by, edits| [stays(by, 0, true, edits), stays(by, 1, false, edits), stays(by, 1, true, edits)];
        assert_eq!(table(Stays::Failed, false), [false, true, false]);
        assert_eq!(table(Stays::Always, false), [true, true, true]);
        assert_eq!(table(Stays::Never, false), [false, false, false]);
        assert_eq!(table(Stays::Failed, true), [false, true, true]);
        assert_eq!(table(Stays::Always, true), [false, true, true]);
        assert_eq!(table(Stays::Never, true), [false, false, false]);
    }

    #[test]
    fn what_is_told_again_changes_nothing_but_is_still_a_prompt() {
        let (mut console, _read) = console("");
        let mut hear = |events: &[Event]| {
            let heard = console.gather(events, true, true, Announce { on: false, after: Duration::ZERO }, true);
            (heard.is_renamed(), heard.changed, heard.prompted)
        };
        let title = |t: &str| Event::Title(t.into());
        assert_eq!(hear(&[title("one")]), (true, false, true));
        assert_eq!(hear(&[title("one")]), (false, false, true));
        assert_eq!(hear(&[title("two"), title("two")]), (true, false, true), "the second must not hide the first");
        let tab = |t: &str| Event::TabTitle(t.into());
        assert_eq!(hear(&[tab("short")]), (true, false, false));
        assert_eq!(hear(&[tab("short")]), (false, false, false));
        assert_eq!(hear(&[tab("")]), (true, false, false));
        let folder = |f: &str| Event::Directory(f.into());
        // On Windows a path without a drive names no folder.
        let srv = if cfg!(windows) { "file:///C:/srv" } else { "file:///srv" };
        let first = hear(&[folder(srv)]);
        assert_eq!(first, (true, true, true));
        assert_eq!(hear(&[folder(srv)]), (false, false, true));
        assert_eq!(hear(&[]), (false, false, false));
    }

    #[test]
    fn the_bars_are_drawn_anew_only_for_what_they_show() {
        let (mut console, _read) = console("");
        let mut hear = |event: Event, at: Stand| console.gather(&[event], at.shown, true, Announce { on: false, after: Duration::ZERO }, true).is_told(at);
        let mut count = 0;
        let mut title = || {
            count += 1;
            Event::Title(count.to_string())
        };
        let front = Stand { leads: true, named: false, formatted: false, shown: true, pictured: false };
        let (beside, named, hidden) = (Stand { leads: false, ..front }, Stand { named: true, ..front }, Stand { shown: false, ..front });
        let pictured = Stand { pictured: true, named: true, ..hidden };
        assert!(hear(title(), front) && hear(title(), hidden), "the tab goes by it");
        assert!(!hear(title(), beside) && !hear(title(), named), "nothing shows it");
        assert!(hear(title(), pictured), "the picture of a tab shows it even if the tab has a name");
        let folder = |f: &str| Event::Directory(format!("file:///{}{f}", if cfg!(windows) { "C:/" } else { "" }));
        assert!(hear(folder("one"), front) && hear(folder("two"), named), "the status bar shows it");
        assert!(!hear(folder("three"), beside) && !hear(folder("four"), hidden));
        assert!(hear(folder("five"), pictured));
        let formatted = Stand { formatted: true, named: true, ..hidden };
        assert!(hear(folder("six"), formatted) && hear(title(), formatted), "a format is made of both");
        assert!(!hear(folder("seven"), Stand { leads: false, ..formatted }), "it goes by another pane");
        let far = |f: &str| Event::Directory(format!("file://far.invalid/{f}"));
        hear(far("one"), formatted);
        assert!(hear(far("two"), formatted) && !hear(far("three"), hidden), "only a format shows a folder elsewhere");
        assert!(!hear(far("three"), formatted), "it is the same");
        let progress = |percent| Event::Progress(Some(Progress { state: ProgressState::Normal, percent }));
        let (one, two) = (progress(1), progress(2));
        assert!(hear(one, Stand { leads: false, ..hidden }) && hear(two, beside), "a tab shows that of any of its panes");
    }
}
