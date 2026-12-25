//! The tabs follow what tmux says, and tmux is told what the person looks at.

use super::{Gateway, Tie, Tmux, Wanted};
use crate::app::App;
use crate::console::{Console, Site};
use crate::pane::Begin;
use anyhow::Result;
use ori_core::{Event, Kind, Schema};
use ori_mux::{Axis, Cells, ContentId, Given, PaneId, Part, Place, TabId};
use ori_pty::{Host, Source, Spec};
use ori_tmux::{Cell, Link, News, Shape, Window};
use ori_vt::palette::{Palette, Slot};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use winit::event_loop::ActiveEventLoop;

/// How long an answer may take before it is looked whether tmux is there at all.
const PATIENCE: Duration = Duration::from_secs(1);
/// After how many looks the person is told, who may know more.
const LOOKS: u32 = 5;

/// One pane of tmux as what runs in a pane here.
struct Shown<'a>(&'a Link, u64);

impl Host for Shown<'_> {
    fn start(&self, _: &Spec, _: ori_pty::Size, hear: ori_pty::Hear) -> Result<Box<dyn Source>> {
        Ok(self.0.show(self.1, hear))
    }
}

impl Tie {
    pub fn state(&self) -> Value {
        match self {
            Self::Gateway { session } => json!({ "session": session }),
            Self::Pane { window, pane, .. } => json!({ "window": window, "pane": pane }),
        }
    }
}

impl Tmux {
    /// When to look whether one that owes an answer is still there. While none does, never.
    pub fn due(&self) -> Option<Instant> {
        self.gateways.values().filter_map(|g| g.link.waits_since()).min().map(|since| since + PATIENCE)
    }
}

impl Gateway {
    fn new(link: Link) -> Self {
        Self { link, session: String::new(), windows: Vec::new(), panes: HashMap::new(), window: None, active: HashMap::new(), wanted: Wanted::default(), sizes: HashMap::new(), colours: None, looks: 0 }
    }

    fn tab(&self, window: u64) -> Option<TabId> {
        self.windows.iter().find(|w| w.0 == window).map(|w| w.1)
    }

    /// What tmux says of a window, with our panes for its own.
    fn given(&self, shape: &Shape) -> Option<Given> {
        fn cells(cell: &Cell, panes: &HashMap<u64, ContentId>) -> Option<Cells> {
            Some(match cell {
                Cell::Pane { pane, columns, rows } => Cells::Pane { content: *panes.get(pane)?, columns: *columns, rows: *rows },
                Cell::Split { across, parts } => {
                    let axis = if *across { Axis::Row } else { Axis::Column };
                    Cells::Split { axis, parts: parts.iter().map(|p| cells(p, panes)).collect::<Option<_>>()? }
                }
            })
        }
        let floats = shape.floats.iter().map(|f| Some((*self.panes.get(&f.pane)?, [f.column, f.row, f.columns, f.rows])));
        Some(Given { root: cells(&shape.root, &self.panes)?, floats: floats.collect::<Option<_>>()?, zoomed: shape.zoomed.and_then(|z| self.panes.get(&z).copied()) })
    }
}

impl App {
    /// The talk in a pane has brought something.
    pub fn tmux_said(&mut self, event_loop: &ActiveEventLoop, content: ContentId) {
        let Some(line) = self.consoles.get(&content).map(|c| c.pane.tmux()) else { return };
        let (news, link) = (line.take_news(), line.link());
        let mut turned = false;
        for news in news {
            turned |= !matches!(news, News::Answered | News::Runs(..) | News::Said(_) | News::Doubt(_));
            match news {
                News::Session(name) => {
                    if let Some(gateway) = self.gateway(content, link.as_ref()) {
                        gateway.session = name.clone();
                        self.tie(content, Some(Tie::Gateway { session: name }));
                    }
                }
                News::Windows(all) => self.show_windows(content, link.as_ref(), &all),
                News::Shape(window, shape) => self.shape_window(content, window, &shape),
                News::Closed(window) => self.drop_windows(content, |w| w == window),
                News::ActiveWindow(window) => {
                    if let Some(gateway) = self.tmux.gateways.get_mut(&content) {
                        gateway.wanted.window = Some(window);
                    }
                }
                News::ActivePane(pane) => {
                    if let Some(gateway) = self.tmux.gateways.get_mut(&content) {
                        gateway.wanted.pane = Some(pane);
                    }
                }
                News::Runs(pane, name) => {
                    let shown = self.tmux.gateways.get(&content).and_then(|g| g.panes.get(&pane)).and_then(|c| self.consoles.get_mut(c));
                    if let Some(console) = shown {
                        console.program = name.clone().unwrap_or_else(|| "tmux".into());
                        if let Some(Tie::Pane { runs, .. }) = &mut console.tmux {
                            *runs = name;
                        }
                    }
                    self.windows.iter_mut().for_each(crate::window::Window::refresh);
                }
                News::Said(words) => self.fail(format!("Error from tmux: {words}")),
                // Its only use is that the time is no longer counted.
                News::Answered => {
                    if let Some(gateway) = self.tmux.gateways.get_mut(&content) {
                        gateway.looks = 0;
                    }
                }
                News::Doubt(_) => self.doubt(content),
                News::Over(why) => self.tmux_over(content, why.as_deref()),
            }
        }
        if turned {
            self.follow_choice(content);
            self.settle(event_loop);
        }
    }

    /// The one that was started in a pane, which begins with the first word of it.
    fn gateway(&mut self, content: ContentId, link: Option<&Link>) -> Option<&mut Gateway> {
        // One that has ended meanwhile is nothing to begin with.
        let link = link?;
        Some(self.tmux.gateways.entry(content).or_insert_with(|| Gateway::new(link.clone())))
    }

    fn tie(&mut self, content: ContentId, tie: Option<Tie>) {
        if let Some(console) = self.consoles.get_mut(&content) {
            console.tmux = tie;
        }
    }

    fn doubt(&mut self, content: ContentId) {
        let new = self.tmux.gateways.get_mut(&content).is_some_and(|g| std::mem::replace(&mut g.looks, LOOKS) < LOOKS);
        if new {
            self.fail("The tmux session is not responding. Press Escape where tmux was started to leave it; its programs keep running.".into());
        }
    }

    fn place_of(&self, tab: TabId) -> Option<(ori_mux::WindowId, usize)> {
        self.session.windows().iter().find_map(|w| Some((w.id(), w.tabs().iter().position(|t| t.id() == tab)?)))
    }

    fn pane_of(&self, content: ContentId) -> Option<(PaneId, TabId)> {
        self.session.showing(content).map(|(p, s)| (p.id, s.tab))
    }

    /// Makes something the active one where it is. Another tab or window that the person is at
    /// stays in front, unless `show` says that this is to be seen.
    fn activate(&mut self, part: Part, show: bool) {
        let tab = match part {
            Part::Tab(tab) => Some(tab),
            Part::Pane(pane) => self.session.spot(pane).map(|s| s.tab),
            Part::Split(_) => None,
        };
        let front = self.session.windows().first().map(|w| w.id());
        let active = tab.and_then(|t| self.place_of(t)).and_then(|(w, _)| self.session.window(w)).map(|w| w.active().id());
        let _ = match part {
            Part::Pane(pane) => self.session.focus_pane(pane),
            Part::Tab(tab) => self.session.focus_tab(tab),
            Part::Split(_) => Ok(()),
        };
        if !show && let Some(active) = active {
            let _ = self.session.focus_tab(active);
        }
        if let Some(front) = front {
            let _ = self.session.focus_window(front);
        }
    }

    /// Whether the person is at that tmux where this tab is: at one of its tabs, or where it
    /// was started.
    fn is_at(&self, content: ContentId, tab: TabId) -> bool {
        let Some(active) = self.place_of(tab).and_then(|(w, _)| self.session.window(w)).map(|w| w.active().id()) else { return false };
        self.tmux.of_tab(active).is_some_and(|o| o.0 == content) || self.pane_of(content).is_some_and(|p| p.1 == active)
    }

    /// Shows all windows that there are, in their order after the pane that tmux was started in.
    fn show_windows(&mut self, content: ContentId, link: Option<&Link>, all: &[Window]) {
        if self.gateway(content, link).is_none() {
            return;
        }
        let gateway = |app: &Self| app.tmux.gateways.get(&content).map(|g| (g.windows.is_empty(), g.session.clone()));
        let Some((first, session)) = gateway(self) else { return };
        self.drop_windows(content, |w| !all.iter().any(|a| a.window == w));
        let mut after = self.pane_of(content).map(|p| p.1);
        for window in all {
            let known = self.tmux.gateways.get(&content).and_then(|g| g.tab(window.window));
            let tab = known.or_else(|| self.open_window(content, window, after?));
            let Some(tab) = tab else { continue };
            self.shape_window(content, window.window, &window.shape);
            let _ = self.session.name_tab(tab, window.name.clone());
            if known.is_none() {
                let pane = self.tmux.gateways.get_mut(&content).and_then(|g| {
                    g.active.insert(window.window, window.pane);
                    g.panes.get(&window.pane).copied()
                });
                if let Some((pane, _)) = pane.and_then(|c| self.pane_of(c)) {
                    self.activate(Part::Pane(pane), false);
                }
            }
            after = Some(tab);
        }
        if first {
            if let Some(gateway) = self.tmux.gateways.get_mut(&content) {
                gateway.wanted.window = all.iter().find(|w| w.active).map(|w| w.window);
            }
            if let Some(console) = self.consoles.get(&content) {
                let words = format!("\r\n[The tmux session {session} is now shown as tabs. Press Escape to disconnect.]\r\n");
                console.pane.tell(|t| t.advance(words.as_bytes()));
            }
            self.tell_of(content, ATTACHED, json!({ "session": session }));
            // Whoever takes this up after a crash has to know what speaks there.
            self.tell_where();
        }
    }

    /// Opens the tab of a window, behind another tab.
    fn open_window(&mut self, content: ContentId, window: &Window, after: TabId) -> Option<TabId> {
        let (home, index) = self.place_of(after)?;
        let active = self.session.window(home)?.active().id();
        let front = self.session.windows().first()?.id();
        self.opened += 1;
        let own = ContentId(self.opened);
        let (pane, _) = self.session.open(own, Place::Bar(home, index + 1)).ok()?;
        let tab = self.session.spot(pane)?.tab;
        let _ = self.session.focus_tab(active);
        let _ = self.session.focus_window(front);
        let gateway = self.tmux.gateways.get_mut(&content)?;
        // It is there before its arrangement, which has to find it.
        gateway.panes.insert(*window.shape.panes().first()?, own);
        gateway.windows.push((window.window, tab));
        Some(tab)
    }

    /// Arranges a tab as tmux says.
    fn shape_window(&mut self, content: ContentId, window: u64, shape: &Shape) {
        let Some(gateway) = self.tmux.gateways.get_mut(&content) else { return };
        let Some(tab) = gateway.tab(window) else { return };
        for pane in shape.panes() {
            gateway.panes.entry(pane).or_insert_with(|| {
                self.opened += 1;
                ContentId(self.opened)
            });
        }
        let Some(given) = gateway.given(shape) else { return };
        let (link, contents) = (gateway.link.clone(), shape.panes().iter().filter_map(|p| Some((*p, *gateway.panes.get(p)?))).collect::<Vec<_>>());
        if let Err(refusal) = self.session.give(tab, &given) {
            return self.fail(format!("A window of the tmux session cannot be shown: {refusal}"));
        }
        for (pane, own) in contents {
            if !self.consoles.contains_key(&own) {
                let shown = self.show_pane(content, &link, pane, own, tab);
                match shown {
                    Ok(console) => drop(self.consoles.insert(own, console)),
                    Err(error) => self.note(Err(error)),
                }
            }
            let runs = match self.consoles.get_mut(&own).and_then(|c| c.tmux.take()) {
                Some(Tie::Pane { runs, .. }) => runs,
                _ => None,
            };
            self.tie(own, Some(Tie::Pane { gateway: content, window, pane, runs }));
        }
    }

    fn show_pane(&self, content: ContentId, link: &Link, pane: u64, own: ContentId, tab: TabId) -> Result<Console> {
        let gateway = self.consoles.get(&content).ok_or(ori_mux::Refusal::NoSuchPart)?;
        let tab = self.session.tab(tab).ok_or(ori_mux::Refusal::NoSuchPart)?;
        let id = tab.panes().iter().find(|p| p.content == own).ok_or(ori_mux::Refusal::NoSuchPart)?.id;
        let window = self.place_of(tab.id()).and_then(|(w, _)| self.windows.iter().find(|o| o.id == w));
        // One behind a zoomed one, or in a window that is hidden, has no place yet.
        let place = window.and_then(|w| Some(w.site(tab.layout(&w.frame()).pane(id)?))).unwrap_or(gateway.site);
        let site = Site { given: tab.given(id), ..place };
        let (settings, profile) = (&self.settings, gateway.profile.clone());
        let theme = settings.theme(profile.as_deref());
        let rules = settings.rules(&self.registry, profile.as_deref());
        let proxy = self.proxy.clone();
        let wake = move |news| drop(proxy.send_event(crate::app::Signal::Pane(own, news)));
        let mut console = Console::spawn(&Shown(link, pane), &Begin::from(&Spec::default()), site, rules, theme, wake)?;
        console.pane.follow(gateway.pane.tmux(), pane);
        console.profile = profile;
        console.follow(settings);
        console.program = "tmux".into();
        if let Some([text, back]) = self.tmux.gateways.get(&content).and_then(|g| g.colours) {
            link.ask(move |talk| talk.colours(pane, text, back));
        }
        Ok(console)
    }

    /// Closes the tabs of windows that are gone.
    fn drop_windows(&mut self, content: ContentId, gone: impl Fn(u64) -> bool) {
        let Some(gateway) = self.tmux.gateways.get_mut(&content) else { return };
        let closed: Vec<_> = gateway.windows.extract_if(.., |w| gone(w.0)).collect();
        for (window, tab) in closed {
            gateway.sizes.remove(&window);
            gateway.active.remove(&window);
            let _ = self.session.close(Part::Tab(tab));
        }
        gateway.panes.retain(|_, own| self.session.panes().any(|(p, _)| p.content == *own));
    }

    /// Goes to the window and the pane that tmux made the active ones, once they are here.
    fn follow_choice(&mut self, content: ContentId) {
        let Some(gateway) = self.tmux.gateways.get(&content) else { return };
        let window = gateway.wanted.window.and_then(|w| Some((w, gateway.tab(w)?)));
        let pane = gateway.wanted.pane.and_then(|p| Some((p, self.pane_of(*gateway.panes.get(&p)?)?)));
        let of = pane.and_then(|p| gateway.windows.iter().find(|w| w.1 == p.1.1)).map(|w| w.0);
        if let Some((_, tab)) = window {
            self.activate(Part::Tab(tab), self.is_at(content, tab));
        }
        if let Some((_, (pane, tab))) = pane {
            let shown = self.place_of(tab).and_then(|(w, _)| self.session.window(w)).is_some_and(|w| w.active().id() == tab);
            self.activate(Part::Pane(pane), shown);
        }
        let Some(gateway) = self.tmux.gateways.get_mut(&content) else { return };
        if let Some((window, _)) = window {
            (gateway.window, gateway.wanted.window) = (Some(window), None);
        }
        if let (Some((pane, _)), Some(of)) = (pane, of) {
            gateway.active.insert(of, pane);
            gateway.wanted.pane = None;
        }
    }

    /// The talk is over: its tabs go, and the pane is an ordinary one again.
    pub fn tmux_over(&mut self, content: ContentId, why: Option<&str>) {
        let Some(gateway) = self.tmux.gateways.remove(&content) else {
            // It ended before it had anything to show.
            return why.into_iter().for_each(|w| self.fail(format!("tmux: {w}")));
        };
        let home = self.pane_of(content);
        let was_at = home.is_some_and(|(_, tab)| {
            let active = self.place_of(tab).and_then(|(w, _)| self.session.window(w)).map(|w| w.active().id());
            gateway.windows.iter().any(|w| Some(w.1) == active)
        });
        for (_, tab) in &gateway.windows {
            let _ = self.session.close(Part::Tab(*tab));
        }
        if let Some((pane, _)) = home.filter(|_| was_at) {
            self.activate(Part::Pane(pane), true);
        }
        self.tie(content, None);
        self.tell_of(content, DETACHED, json!({ "session": gateway.session }));
        self.tell_where();
        if let Some(why) = why {
            self.fail(format!("tmux: {why}"));
        }
    }

    /// Lets go of a tmux, which goes on without us.
    pub fn leave_tmux(&mut self, content: ContentId) {
        if let Some(console) = self.consoles.get(&content) {
            console.pane.tmux().let_go();
        }
        self.tmux_over(content, None);
    }

    /// Goes on with the tmux that somebody talked with in a pane until they were cut off.
    pub fn join_tmux(&mut self, content: ContentId) {
        // No answer to one before us may look like one to us.
        let number = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |t| t.subsec_nanos());
        let is_far = self.hosts.of(content).is_some();
        if let Some(console) = self.consoles.get(&content) {
            console.pane.join_tmux(number, is_far);
        }
    }

    /// Those whose pane is gone take their tabs with them.
    pub fn tidy_tmux(&mut self) {
        let gone: Vec<_> = self.tmux.gateways.keys().copied().filter(|c| self.pane_of(*c).is_none()).collect();
        gone.into_iter().for_each(|c| self.leave_tmux(c));
    }

    /// Tells every tmux of the room there is and of what the person is at, where that is not as
    /// it was last told.
    pub fn tell_tmux(&mut self) {
        if self.tmux.is_empty() {
            return;
        }
        let mut palette = Palette::default();
        self.theme.apply(&mut palette);
        let colours = [Slot::Foreground, Slot::Background].map(|s| palette.get(s).unwrap_or_default());
        let at = self.session.windows().first().map(|w| w.active());
        let session = &self.session;
        for gateway in self.tmux.gateways.values_mut() {
            for (window, tab) in &gateway.windows {
                let own = session.windows().iter().find(|w| w.tabs().iter().any(|t| t.id() == *tab)).and_then(|w| self.windows.iter().find(|o| o.id == w.id()));
                let Some(room) = own.and_then(|w| Some(session.tab(*tab)?.room(&w.frame()))) else { continue };
                if gateway.sizes.insert(*window, room) != Some(room) {
                    let window = *window;
                    gateway.link.ask(move |talk| talk.resize(window, room));
                }
            }
            if gateway.colours.replace(colours) != Some(colours) {
                let (panes, [text, back]) = (gateway.panes.keys().copied().collect::<Vec<_>>(), colours);
                gateway.link.ask(move |talk| panes.into_iter().for_each(|p| talk.colours(p, text, back)));
            }
            // What it chose and is not here yet must not be taken back.
            if gateway.wanted.window.is_some() || gateway.wanted.pane.is_some() {
                continue;
            }
            let Some((tab, window)) = at.and_then(|t| Some((t, gateway.windows.iter().find(|w| w.1 == t.id())?.0))) else { continue };
            if gateway.window.replace(window) != Some(window) {
                gateway.link.ask(move |talk| talk.select_window(window));
            }
            let focused = tab.panes().iter().find(|p| p.id == tab.focused()).map(|p| p.content);
            let Some(pane) = gateway.panes.iter().find(|p| Some(*p.1) == focused).map(|p| *p.0) else { continue };
            if gateway.active.insert(window, pane) != Some(pane) {
                gateway.link.ask(move |talk| talk.select_pane(pane));
            }
        }
    }

    /// One that has owed an answer for long is gone if the shell it was started from is back.
    pub fn look_for_tmux(&mut self) {
        let now = Instant::now();
        let late: Vec<_> = self.tmux.gateways.iter().filter(|(_, g)| g.link.waits_since().is_some_and(|s| s + PATIENCE <= now)).map(|(c, _)| *c).collect();
        for content in late {
            if self.hosts.is_cut(content) {
                // It waits for its line, not for tmux.
                self.tmux.gateways.get(&content).into_iter().for_each(|g| g.link.wait_on());
                continue;
            }
            if self.consoles.get(&content).is_some_and(|c| c.pane.running().is_none()) {
                // The second time it does not wait for a word of tmux.
                self.leave_tmux(content);
                self.leave_tmux(content);
                let _ = self.proxy.send_event(crate::app::Signal::Pane(content, crate::pane::News::Tmux));
                continue;
            }
            let Some(gateway) = self.tmux.gateways.get_mut(&content) else { continue };
            gateway.link.wait_on();
            if gateway.looks + 1 < LOOKS {
                gateway.looks += 1;
            } else {
                self.doubt(content);
            }
        }
    }
}

const ATTACHED: &str = "tmux.attached";
const DETACHED: &str = "tmux.detached";

pub fn events() -> Vec<Event> {
    let id = |s: Schema, name: &str| s.required(name, Kind::Integer { min: 0, max: i64::MAX }, "");
    let of = || id(id(id(Schema::default(), "window"), "tab"), "pane").required("session", Kind::Text, "Name of the tmux session.");
    let event = |id: &str, help: &str| Event { id: id.into(), help: help.into(), payload: of() };
    vec![event(ATTACHED, "Sent when a tmux session starts showing as tabs. The given pane is where tmux was started."), event(DETACHED, "Sent when a tmux session stops showing as tabs and its pane returns to normal.")]
}
