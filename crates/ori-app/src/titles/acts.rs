//! Gives a tab a title format, and the list in which one is written: what it would show now, and
//! below that all the placeholders there are, each of which goes into the line when it is chosen.

use super::{ABOUT, Forming, Here, Names, Pane, Panes, Where, preview, title};
use crate::app::App;
use crate::commands::{Declared, Outcome, act};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::restore::Was;
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::title::{Form,Format, Formats, LETTERS, MAX_FORMAT};
use ori_mux::{ContentId, Refusal, Tab, TabId, Window};
use serde_json::{Value, json};
use std::collections::HashMap;
use winit::event_loop::ActiveEventLoop;

const TOO_LONG: &str = "The tab title format is too long, so nothing was changed. Shorten it to {most} characters or fewer.";

pub fn commands() -> Vec<Declared> {
    let given = Schema::default()
        .with_default("tab", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the tab to act on. Defaults to the current tab.")
        .with_default("local", Kind::Text.optional(), Value::Null, "Local title format, such as `%d : %n` (up to 256 characters). An empty string removes the tab's format so settings apply. Omit both arguments to open the list.")
        .with_default("remote", Kind::Text.optional(), Value::Null, "SSH title format for remote hosts, such as `(%u) %H` (up to 256 characters). An empty string removes the tab's format so settings apply.");
    vec![act("tab.format", "Set tab title format", "Tabs", Effect::Arranges, given, |app, event_loop, at, given| {
        let tab = app.tab_meant(at, given)?;
        let said = |name: &str| given.get(name).and_then(Value::as_str);
        match (said("local"), said("remote")) {
            (None, None) => app.ask_for_format(at, tab)?,
            (local, remote) => app.format_tab(event_loop, tab, local, remote)?,
        }
        Ok(Outcome::DONE)
    })]
}

fn is_too_long(text: &str) -> bool {
    text.chars().count() > MAX_FORMAT
}

/// The formats of a tab with those that are given in place of its own.
fn changed(now: &Formats, local: Option<&str>, remote: Option<&str>) -> Result<Formats> {
    if [local, remote].into_iter().flatten().any(is_too_long) {
        bail!("{}", TOO_LONG.replace("{most}", &MAX_FORMAT.to_string()));
    }
    let read = |text: Option<&str>, now: &Format| text.map_or_else(|| now.clone(), Format::read);
    Ok(Formats { local: read(local, &now.local), remote: read(remote, &now.remote) })
}

/// What the first row says beside its title: what the text comes to, or what is wrong with it.
fn detail(forming: &Forming, pane: &Pane, number: Option<usize>, usual: &Formats) -> String {
    let format = Format::read(&forming.text);
    if is_too_long(&forming.text) {
        return TOO_LONG.replace("{most}", &MAX_FORMAT.to_string());
    }
    if !format.unknown().is_empty() {
        let letters: Vec<_> = format.unknown().iter().map(|c| format!("%{c}")).collect();
        return format!("Unknown: {} (shown as typed)", letters.join(" "));
    }
    let shown = if format.is_empty() {
        // Without an own format it is called by what the settings say.
        title(&written(forming), usual, pane, Here::own(), number)
    } else {
        preview(&forming.text, forming.form, pane, number)
    };
    shown.unwrap_or_else(|| "Nothing to show now (keeps usual title)".into())
}

/// The formats as they are typed so far.
fn written(forming: &Forming) -> Formats {
    let [local, remote] = forming.texts().map(Format::read);
    Formats { local, remote }
}

/// The rows below the line that the format is written in.
fn rows(forming: &Forming, pane: &Pane, number: Option<usize>, usual: &Formats) -> Vec<Item> {
    let row = |title: String, detail: String, choice: Choice| Item { title, detail, keys: String::new(), also: String::new(), choice };
    let [local, remote] = forming.texts();
    let given = Values::from_iter([("tab".to_string(), json!(forming.tab.0)), ("local".to_string(), json!(local)), ("remote".to_string(), json!(remote))]);
    let first = if forming.text.trim().is_empty() { "Use format from settings" } else { "Apply format to this tab" };
    let first = row(first.into(), detail(forming, pane, number, usual), Choice::Sure("tab.format".into(), given));
    let letters = LETTERS.iter().zip(ABOUT).filter(|(letter, _)| letter.forms.contains(&forming.form)).map(|(letter, (_, about))| {
        let sign = format!("%{}", letter.sign);
        // An example is better than nothing, and what is so now is better than that.
        let example = preview(&sign, forming.form, pane, number).unwrap_or_else(|| letter.example.into());
        row(format!("{sign}  {about}"), example, Choice::Value(json!(sign)))
    });
    let other = if forming.form == Form::Local { "Switch to SSH title format" } else { "Switch to local title format" };
    std::iter::once(first).chain(letters).chain([row(other.into(), String::new(), Choice::Value(Value::Null))]).collect()
}

fn list(forming: &Forming, items: Vec<Item>) -> Picker {
    let hint = if forming.form == Form::Local { "Type a local tab title format" } else { "Type an SSH tab title format" };
    let mut picker = Picker::new(hint, items).followed(None, Vec::new(), false, false);
    picker.insert(&forming.text);
    picker
}

impl Panes for HashMap<ContentId, Was> {
    fn known(&self, content: ContentId) -> Option<Pane<'_>> {
        self.get(&content).map(Was::known)
    }

    fn said(&self, content: ContentId, _: bool) -> Option<&str> {
        self.get(&content).map(|was| was.title.as_str())
    }
}

impl App {
    pub fn names(&self) -> Names<'_> {
        Names { consoles: &self.consoles, asleep: &self.asleep, formats: &self.settings.now.tab_formats }
    }

    /// What a tab is called if a format says so, see [`Names::formatted`].
    pub fn formatted(&self, window: &Window, tab: &Tab, is_told: bool) -> Option<String> {
        self.names().formatted(window, tab, is_told)
    }

    /// Calls all windows after their active tabs.
    pub fn entitle(&mut self) {
        let names = Names { consoles: &self.consoles, asleep: &self.asleep, formats: &self.settings.now.tab_formats };
        for window in &mut self.windows {
            let Some(shown) = self.session.window(window.id) else { continue };
            window.entitle(&names.of(shown, shown.active(), Where::Desktop));
        }
    }

    fn format_tab(&mut self, event_loop: &ActiveEventLoop, tab: TabId, local: Option<&str>, remote: Option<&str>) -> Result<()> {
        let now = self.session.tab(tab).context(Refusal::NoSuchPart)?;
        let (formats, current) = (changed(now.formats(), local, remote)?, now.current().map(|p| p.content));
        if formats == *now.formats() {
            return Ok(());
        }
        self.session.format_tab(tab, formats)?;
        // It is looked at anew, for what the format before did not need.
        current.and_then(|c| self.consoles.get_mut(&c)).into_iter().for_each(|c| c.titled = false);
        self.settle(event_loop);
        Ok(())
    }

    /// Opens the list for the format of a tab, at the form that counts there now.
    fn ask_for_format(&mut self, at: usize, tab: TabId) -> Result<()> {
        let current = self.session.tab(tab).context(Refusal::NoSuchPart)?.current().map(|p| p.content);
        current.into_iter().for_each(|content| self.look_for_preview(content));
        let own = self.session.tab(tab).context(Refusal::NoSuchPart)?;
        let form = own.current().and_then(|p| self.names().known(p.content, true)).map_or(Form::Local, |pane| pane.form());
        let text = |form| own.formats().of(form).text().to_string();
        let other = if form == Form::Local { Form::Remote } else { Form::Local };
        let forming = Forming { tab, form, text: text(form), other: text(other) };
        let picker = list(&forming, self.format_rows(&forming)?);
        self.open_overlay(at, Open::list(picker), None);
        if let Some(overlay) = &mut self.windows[at].overlay {
            overlay.forming = Some(forming);
        }
        Ok(())
    }

    /// The rows are told to whoever asks for the state of the app, so no command of ssh is in them.
    fn format_rows(&self, forming: &Forming) -> Result<Vec<Item>> {
        let window = self.session.windows().iter().find(|w| w.tabs().iter().any(|t| t.id() == forming.tab)).context(Refusal::NoSuchPart)?;
        let tab = self.session.tab(forming.tab).context(Refusal::NoSuchPart)?;
        let pane = tab.current().and_then(|p| self.names().known(p.content, true)).unwrap_or_default();
        let number = window.shown().position(|t| t.id() == tab.id()).map(|place| place + 1);
        Ok(rows(forming, &pane, number, super::usual(&self.settings.now.tab_formats, pane.profile)))
    }

    /// Has the rows of the list follow what is typed there.
    pub fn follow_format_typed(&mut self, at: usize) {
        let Some(overlay) = &mut self.windows[at].overlay else { return };
        let Some(typed) = overlay.picker().map(|p| p.field.text().to_string()) else { return };
        let Some(mut forming) = overlay.forming.take_if(|f| f.text != typed) else { return };
        forming.text = typed;
        let items = self.format_rows(&forming);
        if let Some(overlay) = &mut self.windows[at].overlay {
            // Without rows its tab is gone, and what is chosen then says so.
            if let (Some(picker), Ok(items)) = (overlay.picker_mut(), items) {
                picker.change(items);
            }
            overlay.forming = Some(forming);
        }
    }

    /// Does what the selected row of the list says, if that leaves the list open: a placeholder goes
    /// into the line, and the other form takes the place of this one. A text that is too long
    /// stays, too. False if that is not so.
    pub fn write_format(&mut self, at: usize) -> bool {
        let Some(overlay) = &mut self.windows[at].overlay else { return false };
        let Some(forming) = &overlay.forming else { return false };
        let Some(choice) = overlay.open.picker_mut().and_then(|p| p.chosen()).map(|i| i.choice.clone()) else { return false };
        match choice {
            Choice::Value(Value::String(sign)) => {
                overlay.open.picker_mut().into_iter().for_each(|p| p.insert(&sign));
                self.windows[at].refresh_overlay();
                self.follow_format_typed(at);
            }
            Choice::Value(_) => {
                let Some(mut forming) = overlay.forming.take() else { return false };
                forming.turn();
                match self.format_rows(&forming) {
                    Ok(items) => {
                        let picker = list(&forming, items);
                        if let Some(overlay) = &mut self.windows[at].overlay {
                            (overlay.open, overlay.forming) = (Open::list(picker), Some(forming));
                        }
                        self.windows[at].refresh();
                    }
                    // Its tab is gone.
                    Err(_) => self.close_overlay(at),
                }
            }
            _ => return forming.texts().into_iter().any(is_too_long),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::titles::Front;
    use std::borrow::Cow;

    const PANE: Pane = Pane { host: None, shell: "bash", front: None, there: None, directory: Some(Cow::Borrowed("/srv/ori")), title: "hello", profile: None, is_told: true };

    fn forming(form: Form, text: &str, other: &str) -> Forming {
        Forming { tab: TabId(7), form, text: text.into(), other: other.into() }
    }

    fn told(forming: &Forming, pane: &Pane) -> Vec<(String, String)> {
        rows(forming, pane, Some(2), &Formats::default()).into_iter().map(|i| (i.title, i.detail)).collect()
    }

    fn first(form: Form, text: &str, pane: &Pane) -> (String, String) {
        told(&forming(form, text, ""), pane).remove(0)
    }

    #[test]
    fn a_format_that_is_given_takes_the_place_of_one_and_an_empty_one_gives_it_back() {
        let now = changed(&Formats::default(), Some("%d"), Some("%H")).unwrap();
        assert_eq!((now.local.text(), now.remote.text()), ("%d", "%H"));
        let one = changed(&now, None, Some("")).unwrap();
        assert_eq!((one.local.text(), one.remote.is_empty()), ("%d", true));
        assert!(changed(&now, Some(&"é".repeat(MAX_FORMAT)), None).is_ok());
        let why = changed(&now, None, Some(&"x".repeat(MAX_FORMAT + 1))).unwrap_err().to_string();
        assert!(why.contains("256 characters") && !why.contains("xx"), "{why}");
    }

    #[test]
    fn the_first_row_says_what_the_text_comes_to() {
        let row = |title: &str, detail: &str| (title.to_string(), detail.to_string());
        assert_eq!(first(Form::Local, "%d : %n", &PANE), row("Apply format to this tab", "ori : bash"));
        assert_eq!(first(Form::Local, "%d %q %x", &PANE), row("Apply format to this tab", "Unknown: %q %x (shown as typed)"));
        assert_eq!(first(Form::Local, "%p", &PANE), row("Apply format to this tab", "Nothing to show now (keeps usual title)"));
        assert_eq!(first(Form::Remote, "%u", &PANE).1, "Nothing to show now (keeps usual title)", "nobody is there yet");
        assert_eq!(first(Form::Local, "", &PANE), row("Use format from settings", "Nothing to show now (keeps usual title)"));
        let usual = changed(&Formats::default(), Some("%n"), None).unwrap();
        assert_eq!(rows(&forming(Form::Local, "", ""), &PANE, None, &usual)[0].detail, "bash", "what the settings make of it");
        assert!(first(Form::Local, &"x".repeat(MAX_FORMAT + 1), &PANE).1.contains("too long"));
    }

    #[test]
    fn every_placeholder_of_a_form_has_a_row_with_what_it_is_now() {
        let local = told(&forming(Form::Local, "", ""), &PANE);
        let has = |rows: &[(String, String)], sign: &str| rows.iter().find(|(title, _)| title.starts_with(sign)).map(|(_, detail)| detail.clone());
        assert_eq!((has(&local, "%d"), has(&local, "%n"), has(&local, "%#")), (Some("ori".into()), Some("bash".into()), Some("2".into())));
        assert_eq!((has(&local, "%p"), has(&local, "%c")), (Some("Work".into()), None), "an example of what is not known, and nothing of the other form");
        assert_eq!(local.last().unwrap().0, "Switch to SSH title format");
        let remote = told(&forming(Form::Remote, "", ""), &PANE);
        assert!(has(&remote, "%c").is_some() && has(&remote, "%n").is_none());
        assert_eq!(remote.last().unwrap().0, "Switch to local title format");
    }

    #[test]
    fn both_texts_are_given_whichever_is_in_the_line_and_no_row_tells_a_command() {
        let given = |forming: &Forming| match &rows(forming, &PANE, None, &Formats::default())[0].choice {
            Choice::Sure(id, given) => (id.clone(), given["local"].clone(), given["remote"].clone(), given["tab"].clone()),
            _ => panic!("the first row does it"),
        };
        let wanted = ("tab.format".to_string(), json!("%d"), json!("%H"), json!(7));
        assert_eq!(given(&forming(Form::Local, "%d", "%H")), wanted);
        assert_eq!(given(&forming(Form::Remote, "%H", "%d")), wanted);
        let front = Front::of("ssh".into(), Some(&["srv".into(), "hush".into()]));
        let far = told(&forming(Form::Remote, "%h %c", ""), &Pane { front: Some(&front), ..PANE });
        assert_eq!(far[0].1, "srv");
        assert!(far.iter().all(|(title, detail)| !title.contains("hush") && !detail.contains("hush")));
    }

    #[test]
    fn a_placeholder_goes_in_at_the_caret_and_the_rows_keep_all_of_them() {
        let forming = forming(Form::Local, "%d : ", "");
        let items = rows(&forming, &PANE, None, &Formats::default());
        let count = items.len();
        let mut picker = list(&forming, items);
        picker.insert("%n");
        assert_eq!((picker.field.text(), picker.count()), ("%d : %n", count), "what is typed leaves no row out");
    }
}
