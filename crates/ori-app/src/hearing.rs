//! What programs do in their panes, and what follows from it.

use crate::app::App;
use crate::clipboard::Which;
use crate::clipboard::asking::Request;
use crate::console::{Console, directory};
use crate::installed;
use crate::marks::{self, Announce};
use crate::pane::Begin;
use crate::printed;
use crate::settings::Restore;
use ori_mux::{ContentId, Part};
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
const STUCK: &str = "Could not start the program again: {why}. Press Enter to try again or Ctrl+D to close the pane.";
/// How many lines of the last one stay above it.
const KEPT: usize = 10_000;

/// What a batch of events comes to, however many there were.
#[derive(Default)]
struct Heard<'a> {
    /// The title or the folder is another.
    renamed: bool,
    /// The title or the folder was told, though it may be the same. Shells that mark no
    /// commands show a prompt by nothing else.
    prompted: bool,
    rung: bool,
    /// The bell itself, with the tone that the program wants for it, if any.
    bell: Option<Option<&'a Note>>,
    /// The program chose another pointer.
    shaped: bool,
    /// The progress or the colour that its tab shows is another.
    moved: bool,
    /// A command started or ended, or the folder is another.
    changed: bool,
    /// How long the command took that ended last.
    took: Option<Duration>,
    /// What a command ended with that the person should know of.
    ended: Option<i32>,
    clipboard: Option<&'a [u8]>,
    primary: Option<&'a [u8]>,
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
                    heard.renamed |= self.set_title(title.clone());
                    heard.prompted = true;
                }
                Event::TabTitle(name) => heard.renamed |= self.name_tab(name),
                Event::Directory(reported) => {
                    let to = directory(reported).or_else(|| installed::inside(&self.command, reported));
                    let moves = self.directory != to;
                    self.directory = to;
                    heard.renamed |= moves;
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
                    heard.changed = true;
                }
                // Shells tell of an end at every prompt, whether anything ran or not.
                Event::CommandFinished { exit } => {
                    // A program that was killed never says that it is done.
                    self.progress = None;
                    heard.took = self.started.take().map(|s| s.elapsed());
                    heard.changed = true;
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
        heard.moved = (self.progress, self.tab) != before;
        heard.moved |= doing && self.show_doing(tells);
        heard
    }
}

impl App {
    /// Output that nobody can see wakes the app no more once its tab is marked.
    pub fn quieten(&mut self) {
        let (mut missed, mut turned, mut resting) = (Vec::new(), Vec::new(), Vec::new());
        let listened = self.plugins.hear(printed::EVENT) || self.plugins.hear(crate::watching::EVENT) || self.plugins.hear(crate::watching::ASKED);
        // The panes of a tab come one after the other, and are seen alike.
        let mut last = None;
        for (pane, spot) in self.session.panes() {
            let (shown, pictured, visible, kept) = match last {
                Some((tab, sight)) if tab == spot.tab => sight,
                _ => {
                    let front = self.session.window(spot.window).is_some_and(|w| w.active().id() == spot.tab);
                    // One that dropped down and is hidden has no window.
                    let shown = front && self.windows.iter().any(|w| w.id == spot.window);
                    let pictured = self.windows.iter().any(|w| w.pictured == Some(spot.tab));
                    // People go back and forth between two.
                    let kept = pictured || self.session.window(spot.window).is_some_and(|w| w.recent().iter().take(2).any(|t| *t == spot.tab));
                    (shown, pictured, self.may_be_seen(spot.tab, spot.window), kept)
                }
            };
            last = Some((spot.tab, (shown, pictured, visible, kept)));
            let Some(console) = self.consoles.get(&pane.content) else { continue };
            let seen = shown || pictured || !console.news || listened || self.told.hears(pane.content);
            if console.pane.set_seen(seen) {
                missed.push(pane.content);
            }
            if !kept && console.pane.is_drawn() {
                resting.push(pane.content);
            }
            if console.visible != visible {
                turned.push((pane.content, visible));
            }
        }
        resting.iter().for_each(|content| self.consoles.get_mut(content).into_iter().for_each(|c| c.pane.rest()));
        turned.into_iter().for_each(|(content, visible)| crate::doing::tell_visible(&mut self.consoles, content, visible));
        missed.into_iter().for_each(|content| self.heard(content));
    }

    pub fn look_for_waiting(&mut self) {
        self.told.look(&self.consoles, |c| self.asleep.contains_key(&c));
    }

    pub fn heard(&mut self, content: ContentId) {
        let Some((pane, spot)) = self.session.showing(content) else { return };
        // The one that drops down has none while it is hidden, and its programs go on.
        let mut window = self.windows.iter_mut().find(|w| w.id == spot.window);
        let Some(console) = self.consoles.get_mut(&content) else { return };
        let shown = window.is_some() && self.session.window(spot.window).is_some_and(|w| w.active().id() == spot.tab);
        let watched = shown && window.as_ref().is_some_and(|w| w.focused);
        let events = console.pane.events();
        let Heard { renamed, prompted, moved, rung, bell, shaped, changed, took, ended, clipboard, primary } = console.gather(&events, shown, watched, self.settings.now.announce, self.settings.now.progress);
        let copied = [(Which::Clipboard, clipboard), (Which::Primary, primary)].map(|(which, data)| data.filter(|d| !d.is_empty()).map(|d| Request::Copied(which, d.to_vec())));
        if rung && let Some(window) = &mut window {
            window.call();
        }
        if bell.is_some() && shown && self.settings.now.bell_flash && let Some(window) = &mut window {
            window.flash(pane.id);
        }
        let bell = bell.map(Option::<&Note>::cloned);
        if let Some(window) = window.as_mut().filter(|_| renamed && shown) && self.session.tab(spot.tab).is_some_and(|t| t.focused() == pane.id && t.name().is_none()) {
            window.entitle(console.title());
        }
        // Output out of sight is marked once, and costs no more frames.
        let marked = !shown && !std::mem::replace(&mut console.news, true);
        console.news &= !shown;
        match &mut window {
            Some(window) if renamed || marked || moved => window.refresh(),
            Some(window) if shown || window.pictured == Some(spot.tab) => window.handle.request_redraw(),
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
        if let Some(exit) = ended {
            self.announce_end(content, exit);
        }
        self.watch(content);
        self.tell_printed(content);
    }

    pub fn exited(&mut self, event_loop: &ActiveEventLoop, content: ContentId, code: u32) {
        // It is the line to it that ended, of which there is news of its own.
        if self.hosts.is_over(content) {
            return;
        }
        // One that failed before anyone typed has something to say, and would
        // take it along.
        if let Some(console) = self.consoles.get_mut(&content)
            && code != 0
            && !console.pane.typed
        {
            let line = ENDED.replace("{code}", &code.to_string()).replace("{program}", &console.program);
            console.pane.end(code, &line);
            return self.heard(content);
        }
        if self.shut.alive().any(|c| c == content) {
            self.consoles.remove(&content);
        }
        self.shell_ends(KILLED.contains(&code));
        self.close_ended(event_loop, content);
    }

    /// Runs the program of an ended pane once more, in its place and below what the last one
    /// printed. It is what the pane was opened with that counts, and not what a profile says by now.
    pub fn start_again(&mut self, event_loop: &ActiveEventLoop, content: ContentId) {
        let host = self.hosts.of(content).map(String::from);
        let Some((console, (pane, _))) = self.consoles.get(&content).zip(self.session.showing(content)) else { return };
        let before = console.pane.with(|t| t.written(KEPT));
        let (pane, profile, steps) = (pane.id, console.profile.clone(), console.steps);
        let spec = Spec { command: console.command.clone(), directory: console.whereabouts(), host, ..self.options.spec.clone() };
        let spec = self.profiled(spec, profile.as_deref());
        // It has to be told anew that it has the keyboard.
        self.keyboard = self.keyboard.filter(|c| *c != content);
        match self.bring_up(event_loop, content, pane, &Begin { spec: &spec, left: None, before: &before, talks: false }, profile) {
            Ok(()) => self.consoles.get_mut(&content).into_iter().for_each(|c| c.steps = steps),
            Err(why) => self.fail(STUCK.replace("{why}", &format!("{why:#}"))),
        }
        self.settle(event_loop);
    }

    pub fn close_ended(&mut self, event_loop: &ActiveEventLoop, content: ContentId) {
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

    #[test]
    fn what_is_told_again_changes_nothing_but_is_still_a_prompt() {
        let (mut console, _read) = console("");
        let mut hear = |events: &[Event]| {
            let heard = console.gather(events, true, true, Announce { on: false, after: Duration::ZERO }, true);
            (heard.renamed, heard.changed, heard.prompted)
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
        let first = hear(&[folder("file:///srv")]);
        assert_eq!(first, (true, true, true));
        assert_eq!(hear(&[folder("file:///srv")]), (false, false, true));
        assert_eq!(hear(&[]), (false, false, false));
    }
}
