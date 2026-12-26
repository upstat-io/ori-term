//! Programs outside that drive the app: how much the person lets them do, and the sign
//! that they are at it. The leave is given by hand and is kept nowhere, since any
//! program could write it into a file.

use crate::app::{App, Signal};
use crate::chrome::Sign;
use crate::control;
use anyhow::{Context, Result, bail};
use ori_api::{Call, Server};
use ori_core::Effect;
use ori_pty::Full;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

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

fn level(value: &Value) -> usize {
    LEVELS.iter().position(|l| value == l).unwrap_or(0)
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
    /// Why something that it typed did not get to where it was typed.
    pub refused: Option<Full>,
}

impl Outside {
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
            bail!("Setting {id} cannot be changed this way. Change it in the settings window or settings file.");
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
        let now = level(self.settings.said(SETTING));
        // What is wrong with a call that names nothing is told when it runs.
        let effect = self.registry.command(&call.command).map_or(Effect::Reads, |c| c.effect);
        if most(now) < Some(effect) {
            bail!("Call {} was refused because programs from outside are {}. Change this in the settings window under permissions.", call.command, if now == 0 { "not allowed access" } else { ["", "only allowed to read", "only allowed to read and move things"][now] });
        }
        self.outside.until = None;
        if self.outside.sign < Some(effect) {
            self.outside.sign = Some(effect);
            self.windows.iter_mut().for_each(|w| w.refresh());
        }
        Ok(())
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
    fn the_sign_tells_reading_from_more() {
        let sign = |sign| Outside { sign, ..Outside::default() }.sign().map(|s| (s.says, s.warns));
        assert_eq!(sign(None), None);
        assert_eq!(sign(Some(Effect::Reads)), Some(("Window being read by script or AI".into(), false)));
        assert_eq!(sign(Some(Effect::Arranges)), Some(("Window controlled by script or AI".into(), true)));
    }
}
