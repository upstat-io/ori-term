//! The event loop: events in, commands run, windows drawn.

use crate::buttons::Controls;
use crate::chrome::Sign;
use crate::clipboard::Clipboards;
use crate::commands::{self, Handler, Outcome};
use crate::console::Consoles;
use crate::closing::Shuts;
use crate::drag::Carrying;
use crate::dropping::Dropping;
use crate::events::Told;
use crate::opening::Links;
use crate::pointer::Pointing;
use crate::access;
use crate::graphics::{Graphics, Started};
use serde_json::Value;
use crate::outside::Outside;
use crate::pane::News;
use crate::parting::{self, Happened, Parting};
use crate::picker::Choice;
use crate::plugins::{Done, Plugins, Word};
use crate::views::Views;
use crate::settings::{self, Store, Whose};
use crate::system;
use crate::theme::Theme;
use crate::timers::Timer;
use crate::typing::Keying;
use crate::window::{Scene, Window, composes, is_shortcut};
use crate::workspace::Shown;
use anyhow::{Context, Result};
use ori_api::{Answer, Call, Reply};
use ori_core::{Registry, Values};
use ori_mux::{ContentId, Place, Session};
use ori_pty::Spec;
use ori_render::ori_font::Apart;
use ori_render::text::Text;
use ori_vt::input::Button;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, Ime, MouseButton, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::window::WindowId;

/// The texture side every GPU takes, until the real limit is known.
const LEAST_TEXTURE: u32 = 2048;

/// What other threads tell the main one.
#[derive(Debug)]
pub enum Signal {
    Pane(ContentId, News),
    Graphics(Box<Started>),
    GraphicsFailed,
    /// A settings file may have changed.
    Settings,
    /// There are new themes to choose from in this window.
    Themes(ori_mux::WindowId),
    /// Something is to be done for files that programs send or ask for.
    Files,
    /// Fonts were found, or not, for something whose place is still empty.
    Glyphs,
    /// A thread that made effects is done, and what it made unless it was stopped.
    Effects(Option<Box<crate::effects::Made>>),
    /// The picture that lies behind a window, brought to its size.
    Paper(ori_mux::WindowId, crate::backdrop::Order, Result<ori_vt::graphics::Frame, String>),
    /// The fonts there are, to choose from in this window or else on the settings screen.
    Fonts(Option<ori_mux::WindowId>, [Vec<String>; 2]),
    /// A font of the system was found.
    Own(Box<crate::fonts::own::Answer>),
    /// What came of a look for shells, for this window.
    Shells(ori_mux::WindowId, crate::installed::News),
    /// What came of a look at the files that a link may mean.
    Link(crate::opening::News),
    /// The text of a pane is ready for the editor.
    Scrollback(crate::scrolledit::Written),
    /// What folders that panes wait for have answered.
    Folders(crate::restore::Heard),
    /// A command that ended later has failed.
    Failed(String),
    /// How the drag of this number out of a pane goes on.
    Out(ContentId, u64, crate::outgoing::Step),
    /// Something came of a look for a newer version.
    Update(crate::updates::Came),
    /// Whether the app under its earlier name is to go to the Trash.
    #[cfg(target_os = "macos")]
    OldApp(bool),
    /// Something came of a notification.
    Notice(crate::notices::News),
    Call(Call, Reply),
    /// A caller from outside has left.
    Left,
    /// How the line to a machine does, which has this number.
    #[cfg_attr(windows, allow(dead_code))]
    Host(String, u64, crate::hosts::News),
    /// What has to be known to log in there.
    #[cfg_attr(windows, allow(dead_code))]
    Asked(crate::hosts::ask::Question),
    /// The drop-down window is asked for, with what the desktop gave for the key.
    Dropdown(Option<String>),
    /// The app that had that window has gone, and with it the key.
    KeyFree,
    /// The app was started once more, and that start asks for a tab here.
    Start(Box<crate::handover::Asked>),
    /// Which plugin, in which of its runs, says what.
    Plugin(String, u64, Word),
    Access(ori_mux::WindowId, access::Word),
    /// Windows says nothing that the window library does not.
    #[cfg_attr(windows, allow(dead_code))]
    System(system::News),
}

/// Each takes the room of the largest kind, so one that is large and rare goes in a box. Here
/// and not in a test, as the same kind may be larger on another system.
const _: () = assert!(size_of::<Signal>() <= 136);

/// Has what the system says come as a signal.
pub fn system_tells(proxy: &EventLoopProxy<Signal>) -> system::Tell {
    let proxy = proxy.clone();
    std::sync::Arc::new(move |news| proxy.send_event(Signal::System(news)).is_ok())
}

/// How the app was asked to start.
pub struct Options {
    /// The settings file, which need not be there.
    pub settings: PathBuf,
    /// What the first pane runs. The others get its environment.
    pub spec: Spec,
    /// The workspace to open instead.
    pub workspace: Option<String>,
    /// The drop-down window instead.
    pub dropdown: Option<crate::dropdown::Start>,
    /// A command that another app may have run already, to be typed and not run.
    pub typed: Option<Vec<String>>,
}

pub struct App {
    pub options: Options,
    /// Which windows, tabs and panes there are. All else follows it.
    pub session: Session,
    pub consoles: Consoles,
    /// Who starts what runs in the panes, and owns it.
    pub host: Box<dyn ori_pty::Host>,
    pub hosts: crate::hosts::Hosts,
    pub tmux: crate::tmux::Tmux,
    pub windows: Vec<Window>,
    pub parting: Parting,
    /// How whoever started the app wants the windows that it begins with.
    pub shown: Shown,
    pub dropdown: crate::dropdown::Dropdown,
    /// The program that was told that it has the keyboard.
    pub keyboard: Option<ContentId>,
    pub notices: crate::notices::Notices,
    pub updates: crate::updates::Updates,
    pub carrying: Carrying,
    pub dropping: Dropping,
    pub clipboards: Clipboards,
    /// The files that came last.
    pub came: Option<crate::transfer::asking::Came>,
    pub registry: Registry<Handler>,
    /// Those of all parts, taken out of them once.
    pub timers: Vec<&'static Timer>,
    signs: Vec<fn(&App, ori_mux::WindowId) -> Option<Sign>>,
    pub plugins: Plugins,
    /// What they show around the panes.
    pub views: Views,
    pub told: Told,
    pub speaker: crate::sounding::Speaker,
    /// When the desktop last rang.
    pub rang: crate::pace::Rarely,
    pub settings: Store,
    pub keeper: crate::restore::Keeper,
    /// Panes of last time that nobody has looked at yet, and so have no shell.
    pub asleep: std::collections::HashMap<ContentId, crate::restore::Was>,
    pub keying: Keying,
    pub privacy: crate::secret::Privacy<crate::system::Secret>,
    /// What was chosen from the palette, the last first.
    pub recent: Vec<Choice>,
    /// Whether there may be anyone to tell what is on the screen. Where the
    /// system asks the window itself, there may always be.
    pub reader: bool,
    pub theme: Arc<Theme>,
    pub text: Text,
    pub watched: crate::watching::Watched,
    /// Whether the person can see a window.
    pub seen: bool,
    pub walked: crate::sight::Walked,
    pub pointing: Pointing,
    /// The panes that are typed into together.
    pub together: std::collections::BTreeSet<ContentId>,
    /// What was looked for last, in any pane.
    pub last_find: crate::finding::Wanted,
    pub links: Links,
    pub edited: crate::scrolledit::Edited,
    pub shut: Shuts,
    /// The fonts the settings screen offers, once it has been opened.
    pub fonts: [Vec<String>; 2],
    /// Missing until the driver is up, and for good if it does not come up.
    pub graphics: Option<Graphics>,
    /// The window the driver was started for.
    pub starting: Option<ori_mux::WindowId>,
    /// The only driver there is draws on the processor, so it waits until something needs it.
    pub none_faster: bool,
    pub making: crate::effects::Making,
    pub pictures: Vec<crate::control::Picture>,
    pub proxy: EventLoopProxy<Signal>,
    pub opened: u64,
    /// On Windows, the last shell that asked for the newer console had it.
    pub newer_console: bool,
    desktop: system::Desktop,
    controls: Controls,
    /// What did not work, for the status bar.
    pub failed: Option<String>,
    pub outside: Outside,
    /// Why the app stopped, if it had to.
    pub failure: Option<anyhow::Error>,
    /// The program that the start was given, and with which code it has ended.
    pub given: Option<(ContentId, Option<u32>)>,
    pub starts: crate::handover::Starts,
}

/// Hands a result to whoever waits for a reply.
fn answered(reply: Reply) -> Done {
    Box::new(move |result| reply.send(result.map_or_else(Answer::Error, Answer::Result)))
}

impl App {
    /// With what is declared and the settings, which the start needs before there is an app.
    pub fn new(options: Options, registry: Registry<Handler>, mut settings: Store, proxy: EventLoopProxy<Signal>, parts: &'static [commands::Part]) -> Self {
        settings.begin_fonts();
        if let Some(problem) = settings.problem() {
            eprintln!("ori-term: {problem}");
        }
        let mut text = Text::new(settings.now.text.clone(), LEAST_TEXTURE);
        let found = proxy.clone();
        // The first icon would have every font of the system opened in the middle of a frame.
        text.search_apart(Apart { memory: Some(settings.state().join("fonts")), wake: Arc::new(move || drop(found.send_event(Signal::Glyphs))) });
        let told = proxy.clone();
        crate::system::keep_apart(settings.now.own_scope);
        let host = crate::owner::begin(&options.settings, settings.now.outlive, move |why| drop(told.send_event(Signal::Failed(why))));
        let wakes = proxy.clone();
        crate::transfer::begin(move || drop(wakes.send_event(Signal::Files)));
        Self {
            theme: settings.theme(None).clone(),
            text,
            fonts: Default::default(),
            shut: Shuts::default(),
            together: Default::default(),
            privacy: Default::default(),
            last_find: Default::default(),
            links: Links::default(),
            edited: Default::default(),
            pointing: Pointing::default(),
            watched: Default::default(),
            seen: true,
            walked: Default::default(),
            registry,
            timers: parts.iter().flat_map(|p| p.timers).collect(),
            signs: parts.iter().filter_map(|p| p.sign).collect(),
            keeper: crate::restore::Keeper::new(settings.state().join("open")),
            asleep: Default::default(),
            settings,
            options,
            shown: system::asked_for(),
            session: Session::default(),
            consoles: Consoles::default(),
            host,
            hosts: Default::default(),
            tmux: Default::default(),
            windows: Vec::new(),
            parting: Parting::default(),
            dropdown: Default::default(),
            keyboard: None,
            notices: crate::notices::Notices::new(&proxy),
            updates: Default::default(),
            desktop: system::Desktop::watch(&system_tells(&proxy)),
            controls: Controls::default(),
            carrying: Carrying::default(),
            dropping: Dropping::default(),
            clipboards: Clipboards::default(),
            came: None,
            plugins: Plugins::default(),
            views: Views::default(),
            told: Told::default(),
            speaker: Default::default(),
            rang: Default::default(),
            keying: Keying::default(),
            recent: Vec::new(),
            reader: system::READERS_ASK,
            graphics: None,
            starting: None,
            none_faster: false,
            making: Default::default(),
            pictures: Vec::new(),
            proxy,
            opened: 0,
            newer_console: false,
            failure: None,
            given: None,
            starts: Default::default(),
            failed: None,
            outside: Outside::default(),
        }
    }

    pub fn set_font_size(&mut self, at: usize, size: f32) -> Result<()> {
        self.windows[at].font_size = size.clamp(*settings::SIZES.start(), *settings::SIZES.end());
        self.arrange(at)
    }

    /// Puts the panes of a window in their places again, after it changed.
    pub fn arrange(&mut self, at: usize) -> Result<()> {
        let window = &mut self.windows[at];
        window.measure();
        let size = window.size;
        if let Some(canvas) = &mut window.canvas {
            canvas.resize(self.graphics.as_ref(), size.width, size.height);
        }
        let shown = self.session.window(window.id).context("The window was not found. It may have been closed.")?;
        window.barred = window.shows_bar(shown.tabs().len());
        let result = window.arrange(shown.active(), &mut self.consoles, &self.text);
        self.tell_tmux();
        result
    }

    /// Runs a command for the person, who is told if it fails.
    /// One that would end what still runs is asked about first.
    pub fn command(&mut self, event_loop: &ActiveEventLoop, at: usize, command: &str, mut arguments: Values) {
        self.with_choice(at, command, &mut arguments);
        if !self.asks_first(at, command, &arguments) {
            self.sure(event_loop, at, command, arguments);
        }
    }

    /// Runs a command for the person, who was asked or need not be.
    pub fn sure(&mut self, event_loop: &ActiveEventLoop, at: usize, command: &str, arguments: Values) {
        let result = match self.run(event_loop, at, command, arguments) {
            Ok(Outcome::Later(rest)) => {
                let proxy = self.proxy.clone();
                rest(self, Box::new(move |r| drop(r.map_err(|e| proxy.send_event(Signal::Failed(e))))))
            }
            result => result.map(drop),
        };
        if let Err(error) = result {
            self.fail(format!("{error:#}"));
        }
    }

    /// Learns whether the desktop is light, first before the first picture, which would
    /// flash otherwise. A desktop that is slow to say so holds nothing up.
    fn ask_for_light(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(light) = self.desktop.is_light(event_loop) {
            self.lit(light);
        }
    }

    /// Gives the windows the buttons that the desktop has now, or ours.
    pub fn dress(&mut self) {
        let theirs = (self.settings.now.style.buttons == Whose::System).then(|| self.desktop.controls()).flatten();
        self.controls = theirs.unwrap_or_default();
        self.windows.iter_mut().for_each(Window::refresh);
    }

    /// Says in the status bar what did not work, until the next key.
    pub fn fail(&mut self, problem: String) {
        eprintln!("ori-term: {problem}");
        self.failed = Some(problem);
        self.windows.iter_mut().for_each(Window::refresh);
    }

    /// What the person should know of, for the status bar.
    pub fn problem(&self) -> Option<String> {
        self.failed.clone().or_else(|| self.hosts.problem()).or_else(|| self.settings.problem()).or_else(|| self.plugins.problem())
    }

    /// What a window says that the person has to know of or to decide.
    pub fn signs(&self, window: ori_mux::WindowId) -> Vec<Sign> {
        self.signs.iter().filter_map(|sign| sign(self, window)).collect()
    }

    /// Draws a window, on the screen or for a caller.
    pub fn draw<T>(&mut self, at: usize, how: impl FnOnce(&mut Window, &mut Scene, Option<&mut Graphics>) -> T) -> T {
        self.order_paper(at);
        let problem = self.problem();
        let signs = self.signs(self.windows[at].id);
        let mut scene = Scene { session: &self.session, consoles: &mut self.consoles, theme: &self.theme, tab_colors: &self.settings.now.tab_colors, tab_formats: &self.settings.now.tab_formats, numbers: self.settings.now.numbers == settings::Numbers::Always, text: &mut self.text, registry: &self.registry, views: &self.views, together: &self.together, asleep: &self.asleep, mode: self.keying.mode().map(|m| m.title.as_str()), problem, signs, moves: self.settings.now.effects.moves, controls: &self.controls };
        how(&mut self.windows[at], &mut scene, self.graphics.as_mut())
    }

    /// The one way to run a command, whoever asks.
    pub fn run(&mut self, event_loop: &ActiveEventLoop, at: usize, command: &str, mut arguments: Values) -> Result<Outcome> {
        match self.registry.prepare(command, &mut arguments)?.handler.clone() {
            Handler::App(run, _) => run(self, event_loop, at, &arguments),
            Handler::Plugin(name) => {
                let command = command.to_string();
                Ok(Outcome::Later(Box::new(move |app, done| {
                    app.ask_plugin(&name, &command, arguments, None, done);
                    Ok(())
                })))
            }
        }
    }

    /// Runs a command for a caller from outside, or for a plugin.
    pub fn answer(&mut self, event_loop: &ActiveEventLoop, call: Call, from: Option<&str>, reply: Reply) {
        // One plugin asks another, and must not end up waiting for itself.
        if let Some(from) = from
            && let Ok(Handler::Plugin(other)) = self.registry.command(&call.command).map(|c| c.handler.clone())
        {
            let mut arguments = call.arguments;
            return match self.registry.prepare(&call.command, &mut arguments) {
                Ok(_) => self.ask_plugin(&other, &call.command, arguments, Some(from), answered(reply)),
                Err(error) => reply.send(Answer::Error(error.to_string())),
            };
        }
        let at = match call.window {
            Some(id) => self.windows.iter().position(|w| w.id.0 == id),
            None => self.windows.iter().position(|w| w.focused).or(self.windows.len().checked_sub(1)),
        };
        // It may ask where things are, or click on them.
        (0..self.windows.len()).for_each(|at| self.draw(at, |window, scene, _| window.lay_out(scene)));
        let before = std::mem::replace(&mut self.outside.acting, true);
        // There may be no window at all while the one that drops down is hidden.
        let anywhere = self.registry.command(&call.command).is_ok_and(|c| c.handler.traits().anywhere);
        let at = at.or((anywhere && call.window.is_none()).then_some(0));
        let outcome = at.context("The window was not found. It may have been closed.").and_then(|at| self.run(event_loop, at, &call.command, call.arguments));
        self.outside.acting = before;
        let refused = self.outside.refused.take();
        let outcome = outcome.and_then(|done| refused.map_or(Ok(done), |full| Err(full.into())));
        match outcome {
            Ok(Outcome::Now(value)) => reply.send(Answer::Result(value)),
            Ok(Outcome::When(mut waiting)) => {
                waiting.reply = Some(reply);
                self.told.wait(waiting);
                self.look_for_waiting();
            }
            Ok(Outcome::Later(rest)) => {
                // Whichever comes first, the answer or a failure to ask.
                let reply = Arc::new(Mutex::new(Some(reply)));
                let later = reply.clone();
                let take = |r: &Mutex<Option<Reply>>| r.lock().unwrap_or_else(|e| e.into_inner()).take();
                let done = move |result| {
                    if let Some(reply) = take(&later) {
                        answered(reply)(result);
                    }
                };
                if let Err(error) = rest(self, Box::new(done))
                    && let Some(reply) = take(&reply)
                {
                    reply.send(Answer::Error(format!("{error:#}")));
                }
            }
            Err(error) => reply.send(Answer::Error(format!("{error:#}"))),
        }
    }

    /// For what the person asked for: if it did not work they are told where they look.
    pub fn fail_if(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.fail(format!("{error:#}"));
        }
    }

    /// For what nobody asked for: problems that do not stop the app go to its log.
    pub fn note(&self, result: Result<()>) {
        if let Err(error) = result {
            eprintln!("ori-term: {error:#}");
        }
    }

    pub fn focus(&mut self, at: usize, focused: bool) {
        if self.windows[at].focused != focused {
            self.pointing.wake(focused);
            // Who types elsewhere may never move it here again.
            self.windows[at].hide_pointer(false);
        }
        self.windows[at].focused = focused;
        self.windows[at].calls &= !focused;
        if !focused {
            self.windows[at].preedit.clear();
            self.stop_seeking(at);
        }
        if let Some(access) = &mut self.windows[at].access {
            access.focus(focused);
        }
        // Also when it is left: a window that had the keyboard already when the app that took starts
        // went away gets no other sign of it, and whoever starts something elsewhere leaves it first.
        self.let_starts_in();
        if focused {
            // Every window on show is in the session.
            let _ = self.session.focus_window(self.windows[at].id);
        }
        self.give_keyboard();
        self.windows[at].light();
    }

}

impl ApplicationHandler<Signal> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.ask_for_light(event_loop);
        self.dress();
        match self.begin_dropdown(event_loop) {
            Ok(false) => {}
            Ok(true) => return,
            Err(error) => {
                self.failure = Some(error);
                return event_loop.exit();
            }
        }
        let started = match self.options.workspace.clone() {
            Some(name) => {
                let base = self.options.spec.directory.clone();
                self.open_workspace(event_loop, &name, base.as_deref(), None).map(|()| true)
            }
            None => self.come_back(event_loop),
        };
        match started {
            Ok(true) => return,
            Ok(false) => {}
            Err(error) => self.fail(format!("{error:#}")),
        }
        let spec = self.first();
        if !self.windows.is_empty() {
            return;
        }
        match self.open(event_loop, Place::NewWindow, &spec, self.settings.now.profile.clone()) {
            Ok(pane) => {
                if !self.options.spec.command.is_empty() || self.options.typed.is_some() {
                    self.given = self.session.content(pane).map(|content| (content, None));
                }
                self.type_unsure(pane);
                #[cfg(target_os = "macos")]
                self.begin_handed(pane);
            }
            Err(error) => {
                self.failure = Some(error);
                event_loop.exit();
            }
        }
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            self.act_in_time();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, signal: Signal) {
        if let Some(now) = self.parting.now(Happened::Signal(signal)) {
            self.happened(event_loop, now);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(now) = self.parting.now(Happened::Window(id, event)) {
            self.happened(event_loop, now);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // What opens from here on, somebody asked for just now.
        self.shown = Shown::default();
        for held in self.parting.waited() {
            self.happened(event_loop, held);
        }
        self.files_fell();
        self.quieten();
        self.follow_starts();
        self.take_left_over(event_loop);
        self.settle_option();
        self.keep_private();
        #[cfg(target_os = "linux")]
        self.lend_key();
        self.tell_changes();
        self.tell_pickers();
        self.tell_begun();
        self.tell_seen();
        for mut window in self.parting.part() {
            self.end_trial(window.overlay.as_mut());
            if let Some(overlay) = window.overlay.take() {
                self.tell_closed(&overlay, &Value::Null);
            }
        }
        // Nothing runs until something happens, unless a window asked to.
        event_loop.set_control_flow(self.next_due().map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.privacy = Default::default();
        self.remember_dropdown();
        self.keep_last();
        // Not before, as that asks them how they are shown.
        self.windows.iter().for_each(parting::fade);
        self.leave_every_tmux();
        let hosts = &self.hosts;
        self.consoles.retain(|content, _| hosts.of(*content).is_none());
        self.hosts.finish();
        self.edited.end(self.settings.state());
    }
}

impl App {
    fn happened(&mut self, event_loop: &ActiveEventLoop, what: Happened) {
        match what {
            Happened::Signal(signal) => self.signalled(event_loop, signal),
            Happened::Window(id, event) => self.windowed(event_loop, id, event),
        }
    }

    /// Lets what plugins show rest while nobody can see it.
    fn tell_seen(&mut self) {
        let seen = self.windows.iter().any(|w| !w.is_hidden());
        if std::mem::replace(&mut self.seen, seen) != seen {
            self.plugins.seen(seen);
        }
    }

    fn signalled(&mut self, event_loop: &ActiveEventLoop, signal: Signal) {
        match signal {
            Signal::Pane(id, News::Output) => {
                system::has_printed(|| self.consoles.get(&id)?.pane.pid());
                self.heard(id);
            }
            Signal::Pane(id, News::Tmux) => self.tmux_said(event_loop, id),
            Signal::Pane(id, News::Exited(code)) => self.exited(event_loop, id, code),
            Signal::Graphics(started) => {
                self.started(*started);
                // Not before, so that it delays no launch.
                self.watch_settings();
                self.look_for_own_fonts();
                self.begin_updates();
                #[cfg(target_os = "macos")]
                self.begin_default();
                crate::transfer::sweep(&self.settings.state());
            }
            Signal::Files => self.files_said(),
            Signal::Settings => {
                self.reload_settings();
                #[cfg(target_os = "macos")]
                self.follow_default();
            }
            Signal::Glyphs => {
                if self.text.arrived() {
                    self.windows.iter_mut().for_each(Window::refresh);
                }
                self.give_pictures();
                let missing = self.text.absent().map(String::from).collect();
                if self.settings.misses_fonts(missing) {
                    self.follow_settings(Store::load);
                }
            }
            Signal::Paper(id, order, result) => self.paper_came(id, order, result),
            Signal::Effects(made) => {
                self.effects_came(made);
                let result = self.start_graphics(event_loop, true);
                self.note(result);
            }
            Signal::Themes(id) => {
                if let Some(at) = self.windows.iter().position(|w| w.id == id) {
                    self.choose_theme(at);
                }
            }
            Signal::Fonts(Some(id), names) => {
                if let Some(at) = self.windows.iter().position(|w| w.id == id) {
                    self.choose_font(at, names);
                }
            }
            Signal::Fonts(None, names) => {
                if self.fonts != names {
                    self.fonts = names;
                    self.show_settings();
                }
            }
            Signal::Own(answer) => self.own_font_found(*answer),
            Signal::Shells(window, news) => self.shells_said(event_loop, window, news),
            Signal::Folders(heard) => self.folders_answered(event_loop, heard),
            Signal::Failed(problem) => self.fail(problem),
            Signal::Out(content, number, step) => self.goes_out(content, number, step),
            Signal::Host(name, line, news) => self.host_said(event_loop, &name, line, news),
            Signal::Asked(question) => self.ssh_asks(question),
            Signal::Update(came) => self.update_came(came),
            #[cfg(target_os = "macos")]
            Signal::OldApp(goes) => self.old_app_answered(goes),
            Signal::Notice(news) => self.noticed(event_loop, news),
            Signal::Link(news) => self.linked(event_loop, news),
            Signal::Scrollback(written) => self.scrollback_written(event_loop, written),
            Signal::GraphicsFailed => {
                let result = self.graphics_failed(event_loop);
                self.note(result);
            }
            Signal::Call(call, reply) => match self.allows(&call) {
                Ok(()) => self.answer(event_loop, call, None, reply),
                Err(why) => reply.send(Answer::Error(why.to_string())),
            },
            Signal::Left => self.outsider_left(),
            // The desktop tells of this key in place of the key itself.
            Signal::Dropdown(_) if self.seek_dropdown() => {}
            Signal::Dropdown(token) => {
                let result = self.toggle_dropdown(event_loop, token);
                self.fail_if(result.map(drop));
            }
            Signal::KeyFree => self.key_is_free(),
            Signal::Start(asked) => self.start_came(event_loop, *asked),
            Signal::Plugin(name, run, word) => self.said(event_loop, &name, run, word),
            Signal::System(news) => self.system_says(event_loop, news),
            Signal::Access(window, word) => self.accessed(event_loop, window, word),
        }
    }

    fn system_says(&mut self, event_loop: &ActiveEventLoop, news: system::News) {
        match news {
            system::News::Carry(news) => self.carried(event_loop, news),
            system::News::Files(news) => self.files_say(event_loop, news),
            system::News::Light(on) => self.lit(on),
            system::News::Buttons => self.dress(),
            system::News::Font(font, wish) => self.font_wished(font, wish),
            system::News::Turned => self.ask_for_light(event_loop),
            system::News::Reader(on) => {
                self.reader = on;
                self.make_accessible(event_loop);
            }
            system::News::Quit => {
                if self.windows.is_empty() {
                    return self.quit_unseen(event_loop);
                }
                // One on the screen asks rather than one in the Dock.
                let on_screen = || self.windows.iter().position(|w| w.handle.is_minimized() != Some(true));
                let at = self.windows.iter().position(|w| w.focused).or_else(on_screen).unwrap_or(0);
                self.command(event_loop, at, "app.quit", Values::new());
                // If the app goes on there is a question, which nobody may see where that window is.
                #[cfg(target_os = "macos")]
                if !event_loop.exiting() && let Some(window) = self.windows.get(at) {
                    system::call_up(&window.handle);
                }
            }
            system::News::Open(folder) => {
                let at = self.windows.iter().position(|w| w.focused).unwrap_or(0);
                // It is a folder of this machine, whichever one the pane in front is on.
                let given = Values::from_iter([("directory".to_string(), folder.into()), ("host".to_string(), "".into())]);
                self.command(event_loop, at, "window.new", given);
            }
            #[cfg(target_os = "macos")]
            system::News::Handed => self.open_handed(event_loop),
            #[cfg(not(target_os = "macos"))]
            system::News::Handed => {}
            system::News::Reframed(id) => self.windows.iter_mut().filter(|w| w.id == id).for_each(Window::refresh),
        }
    }

    fn windowed(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(at) = self.windows.iter().position(|w| w.handle.id() == id) else {
            if let WindowEvent::ModifiersChanged(modifiers) = event {
                self.keying.hears(id, false, modifiers);
            }
            return;
        };
        let hidden =self.waits_to_hang(self.windows[at].id);
        let window = &mut self.windows[at];
        let mods = self.keying.mods();
        if let Some(access) = &mut window.access {
            access.event(&window.handle, &event);
        }
        if let WindowEvent::Resized(size) = event {
            window.told(size);
        }
        if let WindowEvent::ScaleFactorChanged { scale_factor, inner_size_writer } = &event
            && let Some(size) = window.reopening(&self.settings.now, &self.text, *scale_factor)
            && inner_size_writer.clone().request_inner_size(size).is_ok()
        {
            // The system says next that it has this size.
            return;
        }
        match event {
            WindowEvent::RedrawRequested if hidden => {}
            WindowEvent::RedrawRequested => {
                if window.holds_picture() {
                    return;
                }
                self.draw(at, |window, scene, graphics| window.draw(scene, graphics));
                if let Some(window) = self.windows.get(at) {
                    system::was_drawn(&window.handle, &window.native);
                }
                let result = self.start_graphics(event_loop, true);
                self.note(result);
            }
            WindowEvent::Moved(at) => window.moved_to(at),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                window.lose_pointer();
                let result = self.arrange(at);
                self.note(result);
                if system::STRETCHES && !hidden {
                    self.draw(at, |window, scene, graphics| window.draw(scene, graphics));
                }
            }
            WindowEvent::ActivationTokenDone { serial, token } => self.token_came(serial, token.into_raw()),
            WindowEvent::CloseRequested => self.command(event_loop, at, "window.close", Values::new()),
            WindowEvent::ThemeChanged(theme) => self.lit(theme == winit::window::Theme::Light),
            WindowEvent::Focused(focused) => {
                if focused {
                    self.keying.turn_to(id);
                }
                self.focus(at, focused);
                if focused { self.reach_dropdown(at) } else { self.leave_dropdown(at) }
                self.heed_drops(event_loop);
            }
            WindowEvent::Occluded(true) => window.covered = true,
            WindowEvent::Occluded(false) => {
                window.refresh();
                // A click or a file may come before the picture.
                self.draw(at, |window, scene, _| window.lay_out(scene));
                self.windows[at].covered = false;
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.keying.hears(id, true, modifiers);
                self.watch_presses(event_loop, at);
                self.point_again(at, self.keying.mods());
            }
            // While text is being composed, keys belong to the input method.
            WindowEvent::KeyboardInput { event, is_synthetic, .. } if window.preedit.is_empty() => {
                if event.state == ElementState::Pressed {
                    window.pictures.typed(Instant::now());
                }
                self.key(event_loop, at, &event, is_synthetic);
            }
            WindowEvent::Ime(Ime::Preedit(text, _)) => {
                if composes(&mut window.preedit, text) {
                    window.pictures.typed(Instant::now());
                    if window.overlay.is_some() || self.is_finding(at) {
                        self.windows[at].refresh();
                    }
                    self.windows[at].handle.request_redraw();
                }
            }
            // Whoever begins to listen knows nothing of what was said before.
            WindowEvent::Ime(Ime::Enabled) => window.caret.forget(),
            // It may go without a word on what it was at. What is left of that would
            // keep every key from the program.
            WindowEvent::Ime(Ime::Disabled) => {
                window.preedit.clear();
                window.caret.forget();
                window.refresh();
            }
            WindowEvent::Ime(Ime::Commit(text)) if is_shortcut(&text, self.keying.mods()) => {}
            WindowEvent::Ime(Ime::Commit(text)) => {
                window.pictures.typed(Instant::now());
                self.committed(event_loop, at, &text);
            }
            WindowEvent::CursorMoved { position, .. } => self.moved(event_loop, at, (position.x, position.y), mods),
            WindowEvent::CursorLeft { .. } => {
                window.hide_pointer(false);
                self.left(at);
                self.heed_drops(event_loop);
            }
            WindowEvent::HoveredFile(_) => self.file_hangs(at),
            WindowEvent::HoveredFileCancelled => self.file_leaves(),
            WindowEvent::DroppedFile(path) => self.file_falls(at, path),
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => Button::Left,
                    MouseButton::Middle => Button::Middle,
                    MouseButton::Right => Button::Right,
                    MouseButton::Back => Button::Back,
                    MouseButton::Forward => Button::Forward,
                    MouseButton::Other(number) => match further(number) {
                        Some(button) => button,
                        None => return,
                    },
                };
                self.clicked(event_loop, at, button, state == ElementState::Pressed, mods);
            }
            WindowEvent::MouseWheel { delta, phase, .. } => self.wheel(event_loop, at, delta, phase, mods),
            _ => {}
        }
    }
}

/// The buttons after forward. Each system counts them in its own way: X11 from 1 with the
/// wheel among them, Wayland as the kernel does, and macOS from 0.
fn further(number: u16) -> Option<Button> {
    match number {
        10 | 0x117 => Some(Button::Tenth),
        11 | 0x118 => Some(Button::Eleventh),
        5 if cfg!(target_os = "macos") => Some(Button::Tenth),
        6 if cfg!(target_os = "macos") => Some(Button::Eleventh),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buttons_after_forward_are_known_by_each_count() {
        assert_eq!([10, 0x117].map(further), [Some(Button::Tenth); 2]);
        assert_eq!([11, 0x118].map(further), [Some(Button::Eleventh); 2]);
        let mac = cfg!(target_os = "macos");
        assert_eq!([5, 6].map(further), [mac.then_some(Button::Tenth), mac.then_some(Button::Eleventh)]);
        assert_eq!([0, 7, 12, 0x119].map(further), [None; 4]);
    }
}
