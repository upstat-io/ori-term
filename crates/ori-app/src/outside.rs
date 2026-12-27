//! Programs outside that drive the app: how much the person lets them do, and the sign
//! that they are at it. The leave is given by hand and is kept nowhere, since any
//! program could write it into a file.

use crate::app::{App, Signal};
use crate::chrome::Sign;
use crate::commands::Handler;
use crate::{control, plugins};
use anyhow::{Context, Result, bail};
use ori_api::{Call, Server};
use ori_core::{Command, Effect, Registry, Right, Values};
use ori_pty::Full;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};
use winit::event_loop::ActiveEventLoop;

/// The setting with the leave.
pub const SETTING: &str = "control.outside";

/// What it takes, from the least to the most.
pub const LEVELS: [&str; 4] = ["nothing", "reading", "arranging", "everything"];

/// How long the sign stays after the last caller left, to be seen at all.
const STAYS: Duration = Duration::from_secs(3);

/// What a leave allows. The first allows nothing.
fn most(level: usize) -> Option<Effect> {
    [None, Some(Effect::Reads), Some(Effect::Arranges), Some(Effect::Risks)][level]
}

/// The leave that a call takes. What a plugin has to be allowed beyond seeing the screens is not
/// given to somebody who may only read either, and some calls need it only for what they ask.
fn takes(registry: &Registry<Handler>, command: &Command<Handler>, given: &Values) -> Effect {
    let more = plugins::needed(registry, &command.handler.traits(), given, None).any(|r| r != Right::Screens);
    if command.effect == Effect::Reads && more { Effect::Risks } else { command.effect }
}

fn level(value: &Value) -> usize {
    LEVELS.iter().position(|l| value == l).unwrap_or(0)
}

/// The leave that a call asks to be held to. A word that is not known is from something newer than
/// this, which meant to hold it back.
fn held_to(call: &Call) -> usize {
    call.most.as_deref().map_or(LEVELS.len() - 1, |most| LEVELS.iter().position(|l| *l == most).unwrap_or(1))
}

/// What this word allows, if it is one of the levels and allows anything.
pub fn allowing(word: &str) -> Option<Effect> {
    most(LEVELS.iter().position(|l| *l == word)?)
}

/// The word that holds a call to this and no more, or none if that is everything.
pub fn holding(effect: Effect) -> Option<Box<str>> {
    (0..LEVELS.len() - 1).find(|l| most(*l) == Some(effect)).map(|l| LEVELS[l].into())
}

/// Whether an app that cannot be told what a call is held to might answer with passwords.
pub fn gives_away(registry: &Registry<Handler>, call: &Call) -> bool {
    registry.command(&call.command).is_ok_and(|c| c.handler.traits().leaves_out || takes(registry, c, &call.arguments) > c.effect)
}

/// Takes out of the state of all windows what may repeat a secret setting, for an app that cannot be
/// told what a call is held to. Refusing the call would leave most callers with nothing.
pub fn without_settings(windows: &mut Value) {
    for window in windows.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        let screen = window.get_mut("overlay").filter(|o| o.get("settings").is_some());
        let open = screen.map(|o| *o = json!({ "left_out": true })).is_some();
        let wrong = window.get_mut("problem").filter(|p| !p.is_null()).map(Value::take).is_some();
        if open || wrong {
            window.insert("left_out".into(), json!(true));
        }
    }
}

/// What a call does, or why a caller with this leave may not have it done.
fn permitted(registry: &Registry<Handler>, now: usize, call: &Call) -> Result<Effect, String> {
    // What is wrong with a call that names nothing is told when it runs.
    let effect = registry.command(&call.command).map_or(Effect::Reads, |c| takes(registry, c, &call.arguments));
    if most(now) < Some(effect) {
        return Err(format!("The call {} was refused because external programs are {}. Change this on the settings screen under permissions.", call.command, if now == 0 { "not allowed access" } else { ["", "only allowed to read", "only allowed to read and move things"][now] }));
    }
    Ok(effect)
}

/// Who placed something that runs commands later, such as a key or a button. Its name says
/// nothing of that, since anybody can choose one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Maker {
    /// By hand, in the settings or in the app itself.
    #[default]
    Person,
    Plugin(String),
    /// A caller from outside.
    Outside,
}

impl Maker {
    /// Whether what it placed may do this now. `rights` are those of a plugin that is there.
    fn may<'a>(&self, registry: &Registry<Handler>, rights: impl Fn(&str) -> Option<&'a BTreeSet<Right>>, now: usize, call: &Call) -> Result<(), String> {
        match self {
            Self::Person => Ok(()),
            Self::Plugin(name) => match rights(name) {
                Some(rights) => plugins::allowed(registry, name, rights, call),
                None => Err(format!("Plugin {name} is no longer running, so nothing happened")),
            },
            // The caller may be long gone, and what it left can do no more than one that comes now.
            Self::Outside => permitted(registry, now, call).map(drop).map_err(|_| format!("Action {} was blocked: external programs are not allowed to run it. Change this on the settings screen under permissions.", call.command)),
        }
    }
}

#[derive(Default)]
pub struct Outside {
    /// There while anything is allowed. Removes the socket when it goes.
    server: Option<Server>,
    /// The most that was done since the sign came.
    sign: Option<Effect>,
    /// When the sign goes, once nobody is connected.
    pub until: Option<Instant>,
    /// What happens now was asked for by a program and not by a hand.
    pub acting: bool,
    /// For whom it happens, if that is a plugin, or if a key or button runs it that somebody
    /// placed. What it places in turn is theirs too.
    behind: Option<Maker>,
    /// Why something that it typed did not get to where it was typed.
    pub refused: Option<Full>,
    /// The leave of the caller from outside for whom something happens now.
    leave: usize,
}

impl Outside {
    /// Whether whoever asks now may know what takes this right. `rights` are those of a plugin
    /// that is there. To read screens is the least that a caller from outside is allowed.
    fn may_know<'a>(&self, right: Right, rights: impl Fn(&str) -> Option<&'a BTreeSet<Right>>) -> bool {
        match self.maker() {
            Maker::Person => true,
            Maker::Plugin(name) => rights(&name).is_some_and(|r| r.contains(&right)),
            Maker::Outside => most(self.leave) >= Some(if right == Right::Screens { Effect::Reads } else { Effect::Risks }),
        }
    }

    /// Whose it is what is placed now.
    pub fn maker(&self) -> Maker {
        self.behind.clone().unwrap_or(if self.acting { Maker::Outside } else { Maker::Person })
    }

    /// What the sign says, and whether more than reading was done.
    pub fn sign(&self) -> Option<Sign> {
        let warns = self.sign? != Effect::Reads;
        Some(Sign { says: if warns { "Window controlled by script or AI" } else { "Window being read by script or AI" }.into(), warns, leads: "settings.open" })
    }
}

impl App {
    /// Lets programs outside do everything, as whoever started the app asked for.
    pub fn let_in(&mut self) -> Result<()> {
        self.settings.say(SETTING, Some(json!(LEVELS[3])));
        self.open_door()
    }

    /// Opens or closes the way in, as the leave has it.
    fn open_door(&mut self) -> Result<()> {
        let open = level(self.settings.said(SETTING)) > 0;
        if open && self.outside.server.is_none() {
            let (calls, left) = (self.proxy.clone(), self.proxy.clone());
            let server = Server::new(&control::own_path(), move |call, reply| drop(calls.send_event(Signal::Call(call, reply))), move || drop(left.send_event(Signal::Left)));
            self.outside.server = Some(server.context("Could not open the connection for scripts")?);
        } else if !open {
            self.outside.server = None;
            self.outside.until = self.outside.sign.map(|_| Instant::now() + STAYS);
        }
        // Without one of ours, programs would drive the terminal that this was started in.
        let path = self.outside.server.as_ref().map(|s| s.path().display().to_string());
        self.options.spec.environment.insert(control::VARIABLE.into(), path);
        Ok(())
    }

    /// Whether a setting that only a hand may change can be changed now. A program that types
    /// and clicks may take leave away, never give more.
    pub fn may_say_by_hand(&self, id: &str, value: Option<&Value>) -> Result<()> {
        if id != SETTING {
            bail!("The setting {id} cannot be set this way. Change it in the settings file or on the settings screen.");
        }
        if self.outside.acting && value.map_or(0, level) > level(self.settings.said(SETTING)) {
            bail!("Scripts cannot give programs more access. Change this permission yourself.");
        }
        Ok(())
    }

    /// Changes what programs outside may do, or leaves it if the way in cannot be opened.
    pub fn say_by_hand(&mut self, value: Option<Value>) -> Result<()> {
        let before = Some(self.settings.said(SETTING).clone()).filter(|v| !v.is_null());
        self.settings.say(SETTING, value);
        let opened = self.open_door();
        if opened.is_err() {
            self.settings.say(SETTING, before);
        }
        opened
    }

    /// Whether a caller from outside may have this done. If so, the sign comes.
    pub fn allows(&mut self, call: &Call) -> Result<()> {
        let (given, held) = (level(self.settings.said(SETTING)), held_to(call));
        // The person has nothing to change where the caller itself wants no more.
        let refused = |why| if held < given { format!("Call {} was refused because the calling program was started with less access than this call needs. Start the program with higher access and try again.", call.command) } else { why };
        let effect = permitted(&self.registry, given.min(held), call).map_err(refused).map_err(anyhow::Error::msg)?;
        self.outside.leave = given.min(held);
        self.outside.until = None;
        if self.outside.sign < Some(effect) {
            self.outside.sign = Some(effect);
            self.windows.iter_mut().for_each(|w| w.refresh());
        }
        Ok(())
    }

    /// Runs a command that somebody put on a key or a button. It may do no more than they may
    /// at this moment.
    pub fn command_of(&mut self, event_loop: &ActiveEventLoop, at: usize, maker: &Maker, command: String, arguments: Values) {
        let call = Call { command, arguments, window: None, most: None };
        let now = level(self.settings.said(SETTING));
        self.outside.leave = now;
        match maker.may(&self.registry, |name| self.plugins.rights(name), now, &call) {
            Ok(()) if *maker == Maker::Person => self.command(event_loop, at, &call.command, call.arguments),
            Ok(()) => self.on_behalf(maker.clone(), |app| app.command(event_loop, at, &call.command, call.arguments)),
            Err(problem) => self.fail(problem),
        }
    }

    /// Does something for somebody, whose all is then that it places.
    pub fn on_behalf<T>(&mut self, maker: Maker, act: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.outside.behind.replace(maker);
        let done = act(self);
        self.outside.behind = before;
        done
    }

    /// Whether what is answered now may have in it what the person keeps for their programs and
    /// keys, among which are passwords. It is for those who may start programs.
    pub fn tells_all(&self) -> bool {
        self.outside.may_know(Right::Processes, |name| self.plugins.rights(name))
    }

    /// Whether what is answered now may have texts in it that stand on a screen.
    pub fn tells_texts(&self) -> bool {
        self.outside.may_know(Right::Screens, |name| self.plugins.rights(name))
    }

    /// A caller has left.
    pub fn outsider_left(&mut self) {
        if self.outside.server.as_ref().is_some_and(|s| s.callers() > 0) {
            return;
        }
        // One that crashed did not let go itself.
        self.keying.lend(false);
        if self.outside.sign.is_some() {
            self.outside.until = Some(Instant::now() + STAYS);
        }
    }

    /// Takes the sign away when its time has come.
    pub fn end_sign(&mut self) {
        if self.outside.until.is_some_and(|until| until <= Instant::now()) {
            (self.outside.until, self.outside.sign) = (None, None);
            self.windows.iter_mut().for_each(|w| w.refresh());
        }
    }

    /// Whether only a hand may change a setting.
    pub fn is_by_hand(&self, id: &str) -> bool {
        self.registry.setting(id).is_ok_and(|s| s.scope == ori_core::SettingScope::Hand)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_core::Kind;

    #[test]
    fn each_leave_allows_what_it_says_and_no_more() {
        let allowed = |name: &str| {
            let most = most(level(&json!(name)));
            [Effect::Reads, Effect::Arranges, Effect::Risks].map(|e| most >= Some(e))
        };
        assert_eq!(allowed("nothing"), [false, false, false]);
        assert_eq!(allowed("reading"), [true, false, false]);
        assert_eq!(allowed("arranging"), [true, true, false]);
        assert_eq!(allowed("everything"), [true, true, true]);
        // Whatever it is, what is not known allows nothing.
        assert_eq!(allowed("all"), [false, false, false]);
    }

    #[test]
    fn only_full_leave_reaches_files_and_variables() {
        let registry = crate::commands::registry();
        for (_, command) in registry.commands() {
            // What it says of itself is what a client is shown, so it says no less than it takes.
            assert_eq!(takes(&registry, command, &Values::new()), command.effect, "{}", command.id);
            if plugins::needed(&registry, &command.handler.traits(), &Values::new(), None).any(|r| r == Right::Files) {
                assert_eq!(command.effect, Effect::Risks, "{} reaches files", command.id);
            }
        }
        let get = |id: &str| takes(&registry, registry.command("settings.get").unwrap(), &Values::from_iter([("id".into(), json!(id))]));
        assert_eq!(get("text.size"), Effect::Reads);
        // Passwords stand in these.
        for id in ["shell.environment", "input.keys", "input.modes"] {
            assert_eq!(get(id), Effect::Risks, "{id}");
        }
    }

    #[test]
    fn what_the_keys_carry_is_told_to_whoever_may_start_programs() {
        let knows = |right: Right, leave: usize, behind: Option<Maker>, rights: Option<&[Right]>| {
            let rights = rights.map(|r| r.iter().copied().collect::<BTreeSet<_>>());
            Outside { acting: true, leave, behind, ..Outside::default() }.may_know(right, |name| rights.as_ref().filter(|_| name == "mine"))
        };
        let of = |leave, behind, rights| knows(Right::Processes, leave, behind, rights);
        assert_eq!([0, 1, 2, 3].map(|leave| of(leave, None, None)), [false, false, false, true]);
        // A plugin has its rights, whatever the leave is that others have.
        let plugin = || Some(Maker::Plugin("mine".into()));
        assert!(of(1, plugin(), Some(&[Right::Processes])));
        assert!(!of(3, plugin(), Some(&[Right::Input, Right::Screens])) && !of(3, plugin(), None));
        assert!(of(0, Some(Maker::Person), None));
        // The texts on a screen are for all who may read, and for a plugin with that right alone.
        assert_eq!([0, 1, 2, 3].map(|leave| knows(Right::Screens, leave, None, None)), [false, true, true, true]);
        assert!(knows(Right::Screens, 0, plugin(), Some(&[Right::Screens])));
        assert!(!knows(Right::Screens, 3, plugin(), Some(&[Right::Processes, Right::Network])) && !knows(Right::Screens, 3, plugin(), None));
    }

    #[test]
    fn a_command_that_says_it_leaves_something_out_does_so_for_all_but_full_leave() {
        let registry = crate::commands::registry();
        let own = Values::from_iter([("ctrl+f5".into(), json!({ "run": "edit.paste", "text": "no-secret" }))]);
        let keys = crate::bindings::all(&registry, &own, false, &[]).0;
        let marked: Vec<_> = registry.commands().map(|(_, c)| c).filter(|c| c.handler.traits().leaves_out).collect();
        assert!(!marked.is_empty());
        for command in marked {
            let answer = |all: bool| match command.id.as_str() {
                "keys.list" => keys.iter().map(|b| crate::modes::told(&registry, b, all)).collect::<Value>().to_string(),
                "settings.file" => {
                    let problem = ori_config::Problem { file: None, line: 3, column: 1, what: "value \"no-secret\" is the wrong type".into() };
                    crate::settings::told_problem(&problem, std::path::Path::new("ori-term.toml"), all).to_string()
                }
                other => panic!("{other} says that it leaves something out, and nobody looks whether it does"),
            };
            for (leave, level) in LEVELS.iter().enumerate() {
                let caller = Outside { acting: true, leave, ..Outside::default() };
                assert_eq!(answer(caller.may_know(Right::Processes, |_| None)).contains("no-secret"), leave == 3, "{} with {level}", command.id);
            }
        }
    }

    #[test]
    fn a_call_can_ask_for_less_than_the_leave_and_never_for_more() {
        let held = |most: Option<&str>| held_to(&Call { most: most.map(Into::into), ..call("app.state", json!({})) });
        assert_eq!([None, Some("everything"), Some("arranging"), Some("reading"), Some("nothing")].map(held), [3, 3, 2, 1, 0]);
        assert_eq!(held(Some("something newer")), 1, "it is held back, and still answered");
        for effect in [Effect::Reads, Effect::Arranges, Effect::Risks] {
            assert_eq!(most(held(holding(effect).as_deref())), Some(effect));
        }
        assert_eq!(holding(Effect::Risks), None, "nothing is said that an older app would not know");
        assert_eq!(["reading", "arranging", "everything"].map(allowing), [Some(Effect::Reads), Some(Effect::Arranges), Some(Effect::Risks)]);
        assert_eq!(["nothing", "", "all"].map(allowing), [None; 3]);
        let registry = crate::commands::registry();
        let secret = call("settings.get", json!({ "id": "input.keys" }));
        // An older app is not asked for these on behalf of somebody with less leave.
        assert!(gives_away(&registry, &secret) && gives_away(&registry, &call("keys.list", json!({}))));
        assert!(!gives_away(&registry, &call("settings.get", json!({ "id": "text.size" }))) && !gives_away(&registry, &call("app.state", json!({}))));
        assert!(permitted(&registry, held(None), &secret).is_ok() && permitted(&registry, held(Some("reading")), &secret).is_err());
    }

    fn call(command: &str, arguments: Value) -> Call {
        let Value::Object(arguments) = arguments else { panic!("not a table") };
        Call { command: command.into(), arguments, window: None, most: None }
    }

    /// Whether a value of this kind can hold a command with what it is told, or anything else
    /// that nobody looks into.
    fn holds_anything(kind: &Kind) -> bool {
        match kind {
            Kind::Any | Kind::Map { .. } => true,
            Kind::List { of } | Kind::Optional { of } => holds_anything(of),
            Kind::Record { fields } => fields.0.iter().any(|f| holds_anything(&f.kind)),
            _ => false,
        }
    }

    #[test]
    fn only_full_leave_can_place_what_runs_later() {
        let registry = crate::commands::registry();
        let open: Vec<_> = registry.commands().map(|(_, c)| c).filter(|c| c.arguments.0.iter().any(|f| holds_anything(&f.kind))).collect();
        for id in ["keys.enter", "view.show", "picker.open", "picker.items", "picker.preview"] {
            assert!(open.iter().any(|c| c.id == id), "{id} is found by what it takes");
        }
        for command in open {
            assert_eq!(command.effect, Effect::Risks, "{} takes what may be a command", command.id);
        }
    }

    #[test]
    fn whoever_may_only_arrange_places_no_keys_and_takes_no_protection_away() {
        let registry = crate::commands::registry();
        let calls = [
            call("keys.enter", json!({ "name": "x", "keys": { "a": { "run": "input.text", "text": "id" } } })),
            call("view.show", json!({ "id": "x", "place": "over", "view": { "text": "x", "click": "app.quit" } })),
            call("picker.items", json!({ "id": "snippets.pick1", "items": [] })),
            call("input.wheel", json!({ "notches": 1 })),
            // What takes away a protection, or what the person has not saved.
            call("input.focus", json!({ "focused": false })),
            call("pane.watch", json!({ "on": false })),
            call("pane.watch", json!({})),
            call("settings.cancel", json!({})),
            // What is typed into the list of a plugin.
            call("app.wait", json!({ "event": "picker.changed" })),
            call("app.wait", json!({ "event": "picker.closed" })),
        ];
        for call in &calls {
            for (now, level) in LEVELS.iter().enumerate().take(3) {
                assert!(permitted(&registry, now, call).is_err(), "{} with {level}", call.command);
            }
            assert_eq!(permitted(&registry, 3, call), Ok(Effect::Risks));
        }
        assert_eq!(permitted(&registry, 2, &call("view.scroll_lines", json!({}))), Ok(Effect::Arranges));
    }

    #[test]
    fn what_was_placed_does_no_more_than_its_maker_may_now() {
        let registry = crate::commands::registry();
        let may = |maker: &Maker, rights: Option<&[Right]>, now: usize, call: &Call| {
            let rights = rights.map(|r| r.iter().copied().collect::<BTreeSet<_>>());
            maker.may(&registry, |name| rights.as_ref().filter(|_| name == "mine"), now, call).is_ok()
        };
        let (types, moves) = (call("input.text", json!({ "text": "id" })), call("tab.go", json!({})));
        // The person's own keys do everything, whatever anybody else may.
        assert!(may(&Maker::Person, None, 0, &types));
        let plugin = Maker::Plugin("mine".into());
        assert!(may(&plugin, Some(&[Right::Input]), 0, &types) && may(&plugin, Some(&[]), 0, &moves));
        assert!(!may(&plugin, Some(&[]), 3, &types));
        // One that failed or was unloaded does nothing at all, not even what takes no right.
        assert!(!may(&plugin, None, 3, &types) && !may(&plugin, None, 3, &moves));
        // The leave of now counts, and not the one when it was placed.
        assert_eq!([0, 1, 2, 3].map(|now| (may(&Maker::Outside, None, now, &moves), may(&Maker::Outside, None, now, &types))), [(false, false), (false, false), (true, false), (true, true)]);
    }

    #[test]
    fn what_a_key_or_button_places_is_of_the_same_maker() {
        assert_eq!(Outside::default().maker(), Maker::Person);
        assert_eq!(Outside { acting: true, ..Outside::default() }.maker(), Maker::Outside);
        for acting in [false, true] {
            let behind = Some(Maker::Plugin("mine".into()));
            assert_eq!(Outside { acting, behind, ..Outside::default() }.maker(), Maker::Plugin("mine".into()));
        }
    }

    #[test]
    fn the_sign_tells_reading_from_more() {
        let sign = |sign| Outside { sign, ..Outside::default() }.sign().map(|s| (s.says, s.warns));
        assert_eq!(sign(None), None);
        assert_eq!(sign(Some(Effect::Reads)), Some(("Window being read by script or AI".into(), false)));
        assert_eq!(sign(Some(Effect::Arranges)), Some(("Window controlled by script or AI".into(), true)));
    }
}
