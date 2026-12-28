//! Where a key goes: to a command, to whatever is open over the panes, or to the program.

use crate::app::App;
use crate::bindings::{self, Binding, Found, Now};
use crate::console::Console;
use crate::keys::{self, Chord, Pressed, Ways};
use crate::modes::{Does, Mode};
use crate::outside::Maker;
use crate::system;
use crate::{flags, secret};
use crate::tmux::Tie;
use crate::window::Window;
use ori_core::Values;
use ori_pty::Question;
use ori_vt::input::{Key, Kind, Mods};
use std::cell::OnceCell;
use std::time::{Duration, Instant};
use winit::event::Modifiers;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

/// So long may a key wait for what runs in its pane, and so may all else for which the app stands
/// still meanwhile.
pub const PATIENCE: Duration = Duration::from_millis(50);

/// What runs there, or nothing if there is no answer in time.
fn runs(console: &Console) -> Option<Option<String>> {
    match &console.tmux {
        Some(Tie::Gateway { .. }) => Some(None),
        Some(Tie::Pane { runs, .. }) => Some(runs.clone()),
        None => console.pane.running_within(&Question::within(PATIENCE)),
    }
}

/// What a binding may go by in a pane. What runs there is looked up once, and only if one asks.
pub fn with_now<T>(console: Option<&Console>, split: bool, found: impl FnOnce(Now) -> T) -> T {
    let known = OnceCell::new();
    let runs = |name: &str| known.get_or_init(|| console.and_then(runs)).as_ref().map(|r| r.as_deref() == Some(name));
    let selected = console.is_some_and(|c| c.pane.selection.is_some());
    found(Now { selected, split, runs: Some(&runs), variables: console.map(|c| &c.variables) })
}

/// What the keys pressed so far have led to.
#[derive(Default)]
pub struct Keying {
    mode: Option<Mode>,
    /// The first keys of a binding that has several, and those that were told of last.
    begun: Vec<Chord>,
    told: Vec<Chord>,
    /// Keys whose press was ours, so that their release is no news to programs.
    ours: Vec<Key>,
    held: Modifiers,
    /// The window that told of them, while it is open.
    holder: Option<WindowId>,
    /// The window that Option was settled for, and whether something was composed there.
    heeded: Option<(ori_mux::WindowId, bool)>,
    /// Until when a script has modes for held keys go on. It is kept apart from the keys of
    /// the person, so that nothing they type or click has a key that they do not hold.
    lent: Option<Instant>,
}

/// A script that crashed holds nothing for longer.
const LENT: Duration = Duration::from_secs(10);

/// What a key in a pane is for.
#[derive(Debug, PartialEq)]
enum Goes {
    Nowhere,
    /// The command, and who made the mode that has it.
    Run(String, Values, Option<Maker>),
    Program,
}

impl Keying {
    pub fn mode(&self) -> Option<&Mode> {
        self.mode.as_ref()
    }

    /// Has keys mean something else, and says which mode was on before.
    pub fn enter(&mut self, mut mode: Mode) -> Option<Mode> {
        mode.begin(Instant::now());
        self.begun.clear();
        let before = self.mode.replace(mode);
        self.check_held();
        before
    }

    pub fn leave(&mut self) -> Option<Mode> {
        let left = self.mode.take()?;
        self.begun.clear();
        Some(left)
    }

    /// Whether a mode keeps from the program what runs nothing.
    fn is_deaf(&self) -> bool {
        self.mode.as_ref().is_some_and(Mode::is_deaf)
    }

    /// The modifier keys that are down.
    pub fn mods(&self) -> Mods {
        keys::mods(self.held.state())
    }

    fn hold(&mut self, modifiers: impl Into<Modifiers>) {
        self.held = modifiers.into();
        self.check_held();
    }

    /// A window says which modifier keys are down. One that is closed already may still be
    /// the only one told: GNOME names the keys before the window that they are meant for.
    pub fn hears(&mut self, window: WindowId, open: bool, modifiers: impl Into<Modifiers>) {
        let modifiers = modifiers.into();
        // That none is down is also what a window hears when it loses the keyboard, and
        // then it is no news of the one that has it.
        if self.holder.is_some_and(|h| h != window) && (!open || modifiers.state().is_empty()) {
            return;
        }
        self.holder = open.then_some(window);
        self.hold(modifiers);
    }

    /// A window got the keyboard. What another heard last holds no longer: closed with keys
    /// down, it never hears of their release. Windows tells the new one of its keys before
    /// this, X11 and Wayland after it, and macOS with the next key, each only if some are
    /// down or always.
    pub fn turn_to(&mut self, window: WindowId) {
        if self.holder.replace(window).is_some_and(|h| h != window) {
            self.hold(Modifiers::default());
        }
    }

    /// A key that was down when a window got the keyboard, which Windows and X11 tell of as
    /// if it was pressed then. It was meant for the window before, and so is its release.
    pub fn was_down(&mut self, key: Key) {
        self.ours.push(key);
    }

    /// Has Option settled anew, since other keys are bound or another choice was made.
    pub fn forget_option(&mut self) {
        self.heeded = None;
    }

    /// Behaves as if keys were held, for a while, or no longer.
    pub fn lend(&mut self, on: bool) {
        self.lent = on.then(|| Instant::now() + LENT);
        self.check_held();
    }

    /// A mode for as long as keys are held is over at once if none is.
    fn check_held(&mut self) {
        if self.held.state().is_empty() {
            let end = self.lent.unwrap_or_else(Instant::now);
            self.end_held(end);
        }
    }

    /// The same if no window has the keyboard, since nobody tells then what is let go.
    pub fn lose(&mut self) {
        self.end_held(Instant::now());
    }

    fn end_held(&mut self, at: Instant) {
        if let Some(mode) = self.mode.as_mut().filter(|m| m.while_held) {
            mode.until = Some(mode.until.map_or(at, |until| until.min(at)));
        }
    }

    /// The first keys of several, if they are others than those that were told of.
    pub fn news(&mut self) -> Option<String> {
        if self.begun == self.told {
            return None;
        }
        self.told.clone_from(&self.begun);
        Some(self.begun.iter().map(|c| c.written()).collect::<Vec<_>>().join(" "))
    }

    /// Whether the key let go is one whose press was ours.
    fn lets_go(&mut self, key: Key) -> bool {
        let before = self.ours.len();
        self.ours.retain(|k| *k != key);
        self.ours.len() < before
    }

    /// The command that a key is bound to, after those pressed before it.
    fn bound(&mut self, bindings: &[Binding], pressed: &Pressed, now: Now) -> Option<(String, Values)> {
        let before = std::mem::take(&mut self.begun);
        let (found, last) = bindings::find(bindings, &before, pressed.chords(), now);
        let bound = if let Found::Bound(b) = found { Some((b.command.clone()?, b.arguments.clone())) } else { None };
        if let Some(last) = last {
            self.begun = before;
            self.begun.push(last);
        }
        bound
    }

    /// What a key pressed in a pane is for, and the mode that ended with it.
    fn route(&mut self, bindings: &[Binding], pressed: &Pressed, now: Now) -> (Goes, Option<Mode>) {
        let (mut left, mut usual) = (None, true);
        if let Some(mode) = &mut self.mode {
            mode.begin(Instant::now());
            self.check_held();
        }
        if let Some(mode) = &mut self.mode {
            let does = mode.key(&self.begun, pressed.chords(), now);
            if let Does::Wait(chord) = does {
                self.begun.push(chord);
                return (Goes::Nowhere, None);
            }
            if self.begun.is_empty() && matches!(does, Does::Program | Does::Nothing)
                && let Some(kept) = bindings::kept(bindings, &mode.keep, pressed.chords(), now)
                && let Some(command) = &kept.command
            {
                return (Goes::Run(command.clone(), kept.arguments.clone(), None), None);
            }
            if does != Does::Usual {
                self.begun.clear();
            }
            // The mode may be over before its command runs.
            let maker = mode.maker.clone();
            if mode.once || does == Does::Leave {
                left = self.leave();
            }
            match does {
                Does::Run(command, arguments) => return (Goes::Run(command, arguments, Some(maker)), left),
                Does::Leave | Does::Nothing | Does::Wait(_) => return (Goes::Nowhere, left),
                Does::Program => usual = false,
                Does::Usual => {}
            }
        }
        // Keys that lead to nothing after the first are no news to programs either.
        let begun = !self.begun.is_empty();
        let bound = if usual { self.bound(bindings, pressed, now) } else { None };
        let goes = match bound {
            Some((command, arguments)) => Goes::Run(command, arguments, None),
            None if begun || !self.begun.is_empty() || usual && self.is_deaf() => Goes::Nowhere,
            None => Goes::Program,
        };
        (goes, left)
    }
}

/// The keys that run commands with Option and no Ctrl or Command, each with whether Shift is
/// held too. On many layouts such a key begins an accent, and would never come.
fn with_option(bindings: &[Binding]) -> Vec<(char, bool)> {
    let chords = bindings.iter().filter(|b| b.command.is_some()).flat_map(|b| &b.chords);
    let bound = |c: &Chord| match c.key()? {
        Key::Char(key) if c.mods().without(Mods::SHIFT) == Mods::ALT => Some((key, c.mods().has(Mods::SHIFT))),
        _ => None,
    };
    chords.filter_map(bound).collect()
}

impl App {
    /// Tells the system what Option is to do in the window with the keyboard, if that has
    /// become another since.
    pub fn settle_option(&mut self) {
        if !system::HAS_OPTION {
            return;
        }
        let Some(window) = self.windows.iter().find(|w| w.focused) else { return };
        let now = (window.id, !window.preedit.is_empty());
        if self.keying.heeded.replace(now) != Some(now) {
            system::heed_option(&window.handle, self.settings.now.option, with_option(&self.settings.bindings), now.1);
        }
    }

    /// Keeps other programs from reading what is typed, or lets them again, by what is so
    /// after whatever has just happened.
    pub fn keep_private(&mut self) {
        if !system::KEEPS_SECRETS {
            return;
        }
        let keyboard = self.windows.iter().position(|w| w.focused).and_then(|at| self.current_content(at));
        let consoles = &self.consoles;
        let keyboard = keyboard.filter(|c| consoles.get(c).is_some_and(|c| c.pane.ended.is_none()));
        let hides = |content| consoles.get(&content).and_then(|c| c.pane.hides()) == Some(true);
        if !self.privacy.settle(self.settings.now.private, keyboard, hides, system::Secret::keep) {
            return;
        }
        let held = self.privacy.held();
        for (content, console) in &mut self.consoles {
            flags::put(&mut console.flags, "secret", (Some(*content) == held).then_some(("secure", "accent")));
        }
        self.windows.iter_mut().for_each(|w| w.refresh());
    }

    /// The look itself is the one that follows everything that happens, this among it.
    pub fn look_at_privacy(&mut self) {
        self.privacy.look = None;
    }

    fn ways(&self) -> Ways {
        let alt = self.keying.mods().has(Mods::ALT);
        Ways { option: if alt { system::option_keys() } else { None }, ctrl_alt: system::CTRL_ALT_TYPES.then_some(self.settings.now.ctrl_alt_is_altgr) }
    }

    /// A made-up one tells of a key that was pressed, or let go, while another window had
    /// the keyboard.
    pub fn key(&mut self, event_loop: &ActiveEventLoop, at: usize, event: &winit::event::KeyEvent, made_up: bool) {
        // The made-up release is for the window that loses the keyboard, whose program may
        // have had the press.
        if made_up && event.state.is_pressed() {
            if let Some(pressed) = keys::translate(event, &self.keying.held, self.ways()) {
                self.keying.was_down(pressed.event().key);
            }
            return;
        }
        if event.state.is_pressed() && event.text.as_ref().is_some_and(|t| system::was_given(t)) {
            return;
        }
        let Some(at) = self.after_left_over(event_loop, at) else { return };
        if let Some(pressed) = keys::translate(event, &self.keying.held, self.ways()) {
            self.pressed(event_loop, at, &pressed);
        }
    }

    pub fn pressed(&mut self, event_loop: &ActiveEventLoop, at: usize, pressed: &Pressed) {
        if pressed.chords().next() == Chord::parse("escape") && self.cancel_drag(event_loop) {
            return;
        }
        let event = pressed.event();
        if event.kind == Kind::Press && self.failed.take().is_some() {
            self.windows.iter_mut().for_each(Window::refresh);
        }
        if event.kind == Kind::Release && self.keying.lets_go(event.key) {
            return;
        }
        if self.windows[at].overlay.is_some() || self.is_finding(at) {
            return self.pressed_over(event_loop, at, pressed);
        }
        let modifier = matches!(event.key, Key::Named(named) if named.is_modifier());
        let down = event.kind != Kind::Release && !modifier;
        if down && self.pick_key(at, pressed) {
            return self.keying.ours.push(event.key);
        }
        let content = self.current(at).and_then(|p| self.content(p));
        let ended = match content.and_then(|c| self.consoles.get(&c)) {
            Some(console) => console.pane.ended,
            // Its program is yet to start. The app's own keys work, and the others wait for it.
            None if content.is_some_and(|c| self.asleep.contains_key(&c)) => None,
            None => return,
        };
        if down {
            let console = content.and_then(|c| self.consoles.get(&c));
            let split = self.session.window(self.windows[at].id).is_some_and(|w| w.active().is_split());
            let (goes, left) = with_now(console, split, |now| self.keying.route(&self.settings.bindings, pressed, now));
            if goes != Goes::Program {
                self.keying.ours.push(event.key);
            }
            // Before the command, which may begin another.
            if let Some(mode) = left {
                self.mode_ended(&mode);
            }
            match goes {
                Goes::Nowhere => return,
                Goes::Run(command, arguments, Some(maker)) => return self.command_of(event_loop, at, &maker, command, arguments),
                Goes::Run(command, arguments, None) => return self.command(event_loop, at, &command, arguments),
                Goes::Program => {}
            }
            // Whoever sees tabs marked and presses it means them. The program gets the next one.
            if event.kind == Kind::Press && pressed.chords().next() == Chord::parse("escape") && self.end_choice(at) {
                return self.keying.ours.push(event.key);
            }
        }
        if let Some(gateway) = content.filter(|c| !self.hosts.is_cut(*c) && self.consoles.get(c).is_some_and(|c| c.pane.tmux().talks())) {
            // tmux would run what is typed.
            if event.kind == Kind::Press && pressed.chords().next() == Chord::parse("escape") {
                self.leave_tmux(gateway);
                self.settle(event_loop);
            }
            return self.keying.ours.push(event.key);
        }
        let enters = event.kind == Kind::Press && pressed.chords().next() == Chord::parse("enter");
        if content.is_some_and(|c| self.hosts.is_cut(c)) {
            // What is typed now would never arrive.
            if enters && let Some(content) = content {
                self.keying.ours.push(event.key);
                self.join_now(content);
            }
        } else if ended.is_none() {
            if event.kind != Kind::Release {
                // One that is held on until it repeats here is the program's after all, and
                // so is its release.
                self.keying.lets_go(event.key);
            }
            if down {
                self.hide_pointer(at);
            }
            self.send_key(at, &event);
            self.privacy.stir(self.settings.now.private, secret::ends(event.key, event.mods, event.kind), Instant::now());
        } else if let Some(content) = content
            && (enters || event.kind == Kind::Press && pressed.chords().next() == Chord::parse("ctrl+d"))
        {
            // Not Ctrl+C: whoever presses it twice to stop a program would close the pane.
            self.keying.ours.push(event.key);
            if enters { self.start_again(event_loop, content) } else { self.close_ended(event_loop, content) }
        }
    }

    /// A key while something is open over the panes, or a search has the keyboard. It gets
    /// all of them.
    fn pressed_over(&mut self, event_loop: &ActiveEventLoop, at: usize, pressed: &Pressed) {
        let event = pressed.event();
        if event.kind == Kind::Release {
            return;
        }
        self.keying.ours.push(event.key);
        // A key that is only looked for runs nothing, whoever has it.
        if self.seek_key(at, &pressed.chords().collect::<Vec<_>>()) {
            return;
        }
        if pressed.chords().any(|c| self.press_over(event_loop, at, c) || self.press_find(at, c)) {
            return;
        }
        if let Some((command, arguments)) = self.keying.bound(&self.settings.bindings, pressed, Now::default()) {
            // What is open is not for the panes behind it.
            // The settings close themselves by the key that opened them.
            if !self.registry.command(&command).is_ok_and(|c| c.handler.traits().keeps_overlay) {
                if self.asks_to_leave(at, Some((command.clone(), arguments.clone()))) {
                    return;
                }
                self.close_overlay(at);
            }
            return self.command(event_loop, at, &command, arguments);
        }
        if !event.text.is_empty() && !event.mods.has(Mods::CTRL.with(Mods::SUPER)) && !self.type_over(at, event.text) {
            self.type_find(at, event.text);
        }
    }

    /// The keys that ended a composition, if nobody has told of them.
    pub fn take_left_over(&mut self, event_loop: &ActiveEventLoop) {
        while let Some((text, key)) = system::left_over() {
            let Some(at) = self.windows.iter().position(|w| w.focused) else { continue };
            match key {
                Some((key, shift)) => self.pressed(event_loop, at, &Pressed::with_alt(key, shift)),
                None => self.composed(at, &text),
            }
        }
    }

    /// Types what is older first. The window may have another place after that, or none.
    fn after_left_over(&mut self, event_loop: &ActiveEventLoop, at: usize) -> Option<usize> {
        let id = self.windows[at].handle.id();
        self.take_left_over(event_loop);
        self.windows.iter().position(|w| w.handle.id() == id)
    }

    /// What an input method is done with.
    pub fn committed(&mut self, event_loop: &ActiveEventLoop, at: usize, text: &str) {
        if let Some(at) = self.after_left_over(event_loop, at) {
            self.composed(at, text);
        }
    }

    /// Text that comes whole, as from an input method.
    pub fn composed(&mut self, at: usize, text: &str) {
        self.windows[at].preedit.clear();
        if self.type_over(at, text) || self.type_find(at, text) || self.keying.is_deaf() {
            return;
        }
        self.hide_pointer(at);
        self.send_text(at, text);
    }

    fn hide_pointer(&mut self, at: usize) {
        let console = self.current_pane(at).and_then(|p| self.consoles.get(&p.content));
        if console.is_some_and(|c| c.hides_pointer(self.settings.now.pointer_hides)) {
            self.windows[at].hide_pointer(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modes;
    use serde_json::{Value, json};
    use winit::keyboard::ModifiersState;

    /// What each of these keys is for, one after the other.
    fn typed(keying: &mut Keying, own: Value, keys: &str) -> Vec<String> {
        let Value::Object(own) = own else { panic!("not a table") };
        let (bindings, wrong) = bindings::all(&crate::commands::registry(), &own, false, &[]);
        assert_eq!(wrong, []);
        let goes = |key: &str| {
            let (goes, left) = keying.route(&bindings, &Pressed::parse(key).unwrap(), Now::default());
            let what = match goes {
                Goes::Run(command, _, Some(_)) => format!("{command} of m"),
                Goes::Run(command, _, None) => command,
                goes => format!("{goes:?}"),
            };
            if left.is_some() { what + ", ends" } else { what }
        };
        keys.split(' ').map(goes).collect()
    }

    #[test]
    fn a_key_of_a_mode_is_of_whoever_made_the_mode_whatever_that_is_called() {
        for once in [false, true] {
            let given = json!({ "keys": { "x": { "run": "input.text", "text": "id" } }, "once": once });
            for maker in [Maker::Person, Maker::Outside, Maker::Plugin("mine".into())] {
                let mut mode = modes::read(&crate::commands::registry(), "other.mode", &given).unwrap().0;
                mode.maker = maker.clone();
                let mut keying = Keying::default();
                keying.enter(mode);
                let (goes, _) = keying.route(&[], &Pressed::parse("x").unwrap(), Now::default());
                assert!(matches!(goes, Goes::Run(command, _, Some(of)) if command == "input.text" && of == maker));
            }
        }
    }

    #[test]
    fn a_mode_for_held_keys_ends_when_they_are_let_go_or_the_keyboard_is_lost() {
        let given = json!({ "keys": { "tab": "tab.go" }, "while_held": true });
        let over = |k: &Keying| k.mode().unwrap().until.is_some();
        let mode = || modes::read(&crate::commands::registry(), "m", &given).unwrap().0;
        let mut keying = Keying::default();
        keying.hold(ModifiersState::CONTROL);
        keying.enter(mode());
        assert!(!over(&keying));
        keying.hold(ModifiersState::CONTROL | ModifiersState::SHIFT);
        keying.hold(ModifiersState::CONTROL);
        assert!(!over(&keying), "one is still down");
        keying.hold(ModifiersState::empty());
        assert!(over(&keying));

        // What is let go in another window is told to that one.
        keying.hold(ModifiersState::CONTROL);
        keying.enter(mode());
        assert!(!over(&keying));
        keying.lose();
        assert!(over(&keying));
        // Entered with nothing held it is over at once.
        keying.hold(ModifiersState::empty());
        keying.enter(mode());
        assert!(over(&keying));
        // A script holds for a while at most, and its keys are none of the person's.
        keying.lend(true);
        keying.enter(mode());
        let until = |k: &Keying| k.mode().unwrap().until.unwrap();
        assert!(until(&keying) > Instant::now() && until(&keying) <= Instant::now() + LENT);
        assert_eq!(keying.mods(), Mods::default());
        keying.hold(ModifiersState::CONTROL);
        keying.hold(ModifiersState::empty());
        assert!(until(&keying) > Instant::now(), "the person let go, the script did not");
        keying.lend(false);
        assert!(until(&keying) <= Instant::now());
        let mut other = in_mode(json!({ "keys": {} }));
        other.lose();
        assert!(!over(&other));
    }

    /// What is said when the keyboard goes from one window to another.
    enum Said {
        /// By an open window, or by one that is closed.
        Mods(u64, bool, ModifiersState),
        Keyboard(u64),
        MadeUp(char),
    }
    use Said::{Keyboard, MadeUp, Mods as Down};

    const NONE: ModifiersState = ModifiersState::empty();
    const CTRL: ModifiersState = ModifiersState::CONTROL;

    /// The modifiers that count in the end, after the first window had the keyboard with
    /// Ctrl down.
    fn after(said: impl IntoIterator<Item = Said>) -> (Keying, Mods) {
        let mut keying = Keying::default();
        keying.turn_to(1.into());
        keying.hears(1.into(), true, CTRL);
        assert_eq!(keying.mods(), Mods::CTRL);
        for one in said {
            match one {
                Down(window, open, state) => keying.hears(window.into(), open, state),
                Keyboard(window) => keying.turn_to(window.into()),
                MadeUp(key) => keying.was_down(Key::Char(key)),
            }
        }
        let mods = keying.mods();
        (keying, mods)
    }

    #[test]
    fn on_windows_the_modifiers_are_those_of_the_window_with_the_keyboard() {
        // Both stay open. The new one hears first, and only of keys that are down.
        assert_eq!(after([Down(1, true, NONE), MadeUp('n'), Down(2, true, CTRL), Keyboard(2)]).1, Mods::CTRL);
        assert_eq!(after([Down(1, true, NONE), MadeUp('n'), Keyboard(2)]).1, Mods::default());
        // The first is closed by a key, and says that none is down or nothing at all.
        assert_eq!(after([Down(1, false, NONE), Keyboard(2)]).1, Mods::default());
        assert_eq!(after([Keyboard(2)]).1, Mods::default());
        assert_eq!(after([Down(2, true, CTRL), Keyboard(2)]).1, Mods::CTRL);
        // It comes back later, after no window of ours had the keyboard.
        assert_eq!(after([Down(1, true, NONE), Keyboard(1)]).1, Mods::default());
        assert_eq!(after([Down(1, true, NONE), Down(1, true, CTRL), Keyboard(1)]).1, Mods::CTRL);
    }

    #[test]
    fn on_x11_the_modifiers_are_those_of_the_window_with_the_keyboard() {
        // It always tells of them, after the keys that it makes up.
        assert_eq!(after([Down(1, true, NONE), Keyboard(2), MadeUp('n'), Down(2, true, CTRL)]).1, Mods::CTRL);
        assert_eq!(after([Down(1, true, NONE), Keyboard(2), MadeUp('n'), Down(2, true, NONE)]).1, Mods::default());
        // The first is closed.
        assert_eq!(after([Keyboard(2)]).1, Mods::default(), "until it is told");
        assert_eq!(after([Keyboard(2), MadeUp('n'), Down(2, true, CTRL)]).1, Mods::CTRL);
    }

    #[test]
    fn on_wayland_the_modifiers_are_those_of_the_window_with_the_keyboard() {
        assert_eq!(after([Down(1, true, NONE), Keyboard(2), Down(2, true, CTRL)]).1, Mods::CTRL);
        assert_eq!(after([Down(1, true, NONE), Keyboard(2), Down(2, true, NONE)]).1, Mods::default());
        assert_eq!(after([Keyboard(2), Down(2, true, CTRL)]).1, Mods::CTRL);
        // GNOME tells of them first, which reaches the closed window and no other.
        assert_eq!(after([Down(1, false, CTRL), Keyboard(2)]).1, Mods::CTRL);
        assert_eq!(after([Down(1, false, NONE), Keyboard(2)]).1, Mods::default());
    }

    #[test]
    fn on_a_mac_the_modifiers_are_those_of_the_window_with_the_keyboard() {
        // The new window hears with the next key, and only if some are down.
        assert_eq!(after([Down(1, true, NONE), Keyboard(2)]).1, Mods::default());
        assert_eq!(after([Keyboard(2)]).1, Mods::default());
        assert_eq!(after([Keyboard(2), Down(2, true, CTRL)]).1, Mods::CTRL);
    }

    #[test]
    fn a_window_without_the_keyboard_says_nothing_of_the_keys() {
        assert_eq!(after([Keyboard(2), Down(2, true, CTRL), Down(1, true, NONE)]).1, Mods::CTRL);
        assert_eq!(after([Keyboard(2), Down(1, false, CTRL)]).1, Mods::default());
    }

    #[test]
    fn a_key_that_was_down_already_is_no_press_and_no_release() {
        let (mut keying, _) = after([Down(1, true, NONE), MadeUp('n'), Down(2, true, CTRL), Keyboard(2)]);
        assert_eq!([keying.lets_go(Key::Char('n')), keying.lets_go(Key::Char('n'))], [true, false], "the next one is the program's");
    }

    #[test]
    fn a_mode_for_held_keys_goes_on_in_the_next_window_only_if_they_are_held_there() {
        let given = json!({ "keys": { "tab": "tab.go" }, "while_held": true });
        let over = |then: &[(u64, ModifiersState)]| {
            let (mut keying, _) = after([]);
            keying.enter(modes::read(&crate::commands::registry(), "m", &given).unwrap().0);
            then.iter().for_each(|(window, state)| keying.hears((*window).into(), true, *state));
            keying.turn_to(2.into());
            keying.mode().unwrap().until.is_some()
        };
        assert!(over(&[]));
        assert!(!over(&[(2, CTRL)]));
    }

    #[test]
    fn keys_bound_with_option_are_known_before_they_are_pressed() {
        let Value::Object(own) = json!({ "alt+e": "tab.new", "ctrl+a alt+shift+n": "tab.new", "alt+u": false, "ctrl+alt+i": "tab.new", "alt+left": "tab.new" }) else { panic!("not a table") };
        let (bindings, wrong) = bindings::all(&crate::commands::registry(), &own, false, &[]);
        assert_eq!(wrong, []);
        let mut bound = with_option(&bindings);
        bound.sort();
        assert_eq!(bound, [('e', false), ('n', true)]);
    }

    #[test]
    fn a_mode_can_keep_the_usual_keys_of_some_commands() {
        let own = json!({ "f5": "edit.copy", "f6": "tab.new", "ctrl+a c": "edit.copy" });
        let mode = |others: &str| in_mode(json!({ "keys": { "q": "keys.leave" }, "others": others, "keep": ["edit.copy"] }));
        assert_eq!(typed(&mut mode("program"), own.clone(), "x f5 f6 f5"), ["Program", "edit.copy", "Program", "edit.copy"]);
        assert_eq!(typed(&mut mode("nothing"), own, "x f5 f6 q"), ["Nowhere", "edit.copy", "Nowhere", "keys.leave of m"]);
        let unknown = json!({ "keys": {}, "keep": ["no.such"] });
        assert!(modes::read(&crate::commands::registry(), "m", &unknown).unwrap_err().contains("no.such"));
    }

    fn in_mode(given: Value) -> Keying {
        let mut keying = Keying::default();
        keying.enter(modes::read(&crate::commands::registry(), "m", &given).unwrap().0);
        keying
    }

    #[test]
    fn a_key_goes_to_its_command_or_to_the_program() {
        let own = json!({ "f5": "tab.new", "ctrl+a c": "tab.close" });
        let mut keying = Keying::default();
        assert_eq!(typed(&mut keying, own.clone(), "x f5 ctrl+a c x"), ["Program", "tab.new", "Nowhere", "tab.close", "Program"]);
        // What leads nowhere after the first is no news to the program, and is over then.
        assert_eq!(typed(&mut keying, own.clone(), "ctrl+a x x"), ["Nowhere", "Nowhere", "Program"]);
        // The first keys are told of once, and once more when they are over.
        typed(&mut keying, own.clone(), "ctrl+a");
        assert_eq!((keying.news(), keying.news()), (Some("ctrl+a".into()), None));
        typed(&mut keying, own, "c");
        assert_eq!(keying.news(), Some(String::new()));
    }

    #[test]
    fn a_mode_is_asked_first_and_ends_when_it_should() {
        let (own, keys) = (json!({ "f5": "tab.new", "ctrl+a c": "tab.close" }), json!({ "h": "pane.zoom", "g n": "pane.even", "x": false }));
        let of = |others: &str, once: bool| in_mode(json!({ "keys": keys, "others": others, "once": once }));
        assert_eq!(typed(&mut of("nothing", false), own.clone(), "h g n q f5 x"), ["pane.zoom of m", "Nowhere", "pane.even of m", "Nowhere", "Nowhere", "Program"]);
        assert_eq!(typed(&mut of("usual", false), own.clone(), "q f5 ctrl+a c"), ["Program", "tab.new", "Nowhere", "tab.close"]);
        assert_eq!(typed(&mut of("commands", false), own.clone(), "q f5"), ["Nowhere", "tab.new"]);
        assert_eq!(typed(&mut of("nothing", false), own.clone(), "escape q"), ["Nowhere, ends", "Program"]);
        // Once: the key counts and the mode is over. What it began is waited for.
        assert_eq!(typed(&mut of("nothing", true), own.clone(), "g n h"), ["Nowhere", "pane.even of m, ends", "Program"]);
        assert_eq!(typed(&mut of("commands", true), own, "q q"), ["Program, ends", "Program"]);
    }

    #[test]
    fn a_release_belongs_to_whoever_got_the_press() {
        let mut keying = Keying::default();
        keying.ours.extend([Key::Char('a'), Key::Char('b')]);
        assert_eq!([keying.lets_go(Key::Char('a')), keying.lets_go(Key::Char('a')), keying.lets_go(Key::Char('b'))], [true, false, true]);
    }
}
