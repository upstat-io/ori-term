//! What lies over the panes and takes the keyboard while it is open. It covers
//! them and never changes their size.

use crate::app::App;
use crate::chrome::{News, together_in};
use crate::clipboard::Which;
use crate::commands::{act, Declared, Handler, Outcome};
use crate::keys::Chord;
use crate::picker::{Action, Choice, Did, Item, Picker};
use crate::plugins::Done;
use crate::screen::{Act, Screen};
use crate::settings::Store;
use crate::themes::live::{self as theming, Making};
use crate::titles::Forming;
use crate::views::{self, Preview};
use anyhow::{Context, Result, bail};
use ori_config::Change;
use ori_core::{Command, Effect, Event, Kind, Registry, Schema, Values};
use ori_mux::{Tab, TabId, Window};
use ori_ui::Field;
use serde_json::{Value, json};
use winit::event_loop::ActiveEventLoop;

/// Which of them it is.
pub enum Open {
    List(Box<Picker>),
    Settings(Box<Screen>),
    /// The theme that is being made.
    Theme(Box<Making>),
}

impl Open {
    pub fn list(picker: Picker) -> Self {
        Self::List(Box::new(picker))
    }

    pub fn picker_mut(&mut self) -> Option<&mut Picker> {
        match self {
            Self::List(picker) => Some(picker),
            Self::Settings(screen) => screen.picker_mut(),
            Self::Theme(_) => None,
        }
    }
}

pub struct Overlay {
    pub open: Open,
    /// Whoever waits to hear what was chosen.
    done: Option<Done>,
    /// The setting that follows the selected row until one is chosen.
    trying: Option<Trying>,
    /// What was typed and which row was selected when whoever follows it heard last.
    told: Option<(String, Value)>,
    /// It is the list in which the title format of a tab is written.
    pub forming: Option<Forming>,
}

struct Trying {
    id: &'static str,
    profile: Option<String>,
    now: Value,
}

impl Overlay {
    /// The list on top, if there is one.
    pub fn picker(&self) -> Option<&Picker> {
        match &self.open {
            Open::List(picker) => Some(picker),
            Open::Settings(screen) => screen.picker(),
            Open::Theme(_) => None,
        }
    }

    pub fn picker_mut(&mut self) -> Option<&mut Picker> {
        self.open.picker_mut()
    }

    pub fn screen(&self) -> Option<&Screen> {
        if let Open::Settings(screen) = &self.open { Some(screen) } else { None }
    }

    pub fn making(&self) -> Option<&Making> {
        if let Open::Theme(making) = &self.open { Some(making) } else { None }
    }

    /// The line that is typed into.
    fn field(&self) -> &Field {
        match (&self.open, self.picker()) {
            (_, Some(picker)) => &picker.field,
            (Open::Settings(screen), None) => screen.field(),
            (Open::List(picker), None) => &picker.field,
            (Open::Theme(making), None) => making.field(),
        }
    }

    /// With `all` that is in it, or without what only those may know who may start programs.
    pub fn state(&self, all: bool) -> Value {
        match &self.open {
            Open::List(picker) => picker.state(),
            Open::Settings(screen) => json!({ "settings": if all { screen.state() } else { screen.state_for_others() } }),
            Open::Theme(making) => json!({ "theme": making.state() }),
        }
    }
}

/// Other categories, those of plugins too, follow these.
const ORDER: [&str; 5] = ["Tabs", "Panes", "Windows", "View", "Edit"];

/// The ways to run a command from a list: as it is, or once for each side it asks about
/// or each value that has a name. None if it has to be told more.
pub fn ways(command: &Command<Handler>) -> Vec<(String, Values)> {
    if command.category == "Scripting" || command.handler.traits().unlisted {
        return Vec::new();
    }
    let fields = &command.arguments.0;
    let choice = fields.iter().find_map(|f| if let Kind::Choice { options } = &f.kind { Some((f, options.iter().map(|o| json!(o)).collect())) } else { None });
    let split: Option<(&ori_core::Field, Vec<Value>)> = choice.or_else(|| fields.iter().find(|f| !f.values.is_empty()).map(|f| (f, f.values.clone())));
    if fields.iter().any(|f| f.default.is_none() && split.as_ref().is_none_or(|s| s.0.name != f.name)) {
        return Vec::new();
    }
    match split {
        // A plugin's may have no names for them.
        Some((field, values)) => {
            let title = |i: usize, value: &Value| field.ways.get(i).cloned().unwrap_or_else(|| format!("{}: {}", command.title, value.as_str().map_or_else(|| value.to_string(), String::from)));
            values.into_iter().enumerate().map(|(i, v)| (title(i, &v), Values::from_iter([(field.name.clone(), v)]))).collect()
        }
        None => vec![(command.title.clone(), Values::new())],
    }
}

/// All that a command is told, what is left out too, so that two ways to write the same are
/// the same: `1` and `1.0` are, and nothing and the default.
pub fn meant(registry: &Registry<Handler>, id: &str, given: &Values) -> Option<Values> {
    let mut all = given.clone();
    registry.prepare(id, &mut all).ok()?;
    for value in all.values_mut().filter(|v| v.is_f64()) {
        if let Some(whole) = value.as_f64().filter(|n| n.fract() == 0.0 && n.abs() < 1e15) {
            *value = json!(whole as i64);
        }
    }
    Some(all)
}

/// The row of a list that does the same as a command that is told this.
pub fn row_of(registry: &Registry<Handler>, id: &str, given: &Values) -> Option<(String, Values)> {
    let wanted = meant(registry, id, given)?;
    ways(registry.command(id).ok()?).into_iter().find(|(_, row)| meant(registry, id, row).as_ref() == Some(&wanted))
}

fn showing(tab: TabId) -> Choice {
    Choice::Command("tab.show".into(), Values::from_iter([("tab".to_string(), json!(tab.0))]))
}

impl App {
    /// The keys that run a command as it is meant here, as they are printed.
    pub fn keys_of(&self, id: &str, arguments: &Values) -> String {
        let wanted = meant(&self.registry, id, arguments);
        let same = |b: &&crate::bindings::Binding| b.command.as_deref() == Some(id) && meant(&self.registry, id, &b.arguments) == wanted;
        self.settings.bindings.iter().filter(same).map(|b| b.keys()).collect::<Vec<_>>().join("  ")
    }

    /// Everything that can be done, and every tab there is.
    fn palette(&self, at: usize) -> Picker {
        let mut items = Vec::new();
        for (_, command) in self.registry.commands() {
            for (title, arguments) in ways(command) {
                items.push(Item { title, detail: command.category.clone(), keys: self.keys_of(&command.id, &arguments), also: command.id.clone(), choice: Choice::Command(command.id.clone(), arguments) });
            }
        }
        for profile in self.settings.profiles() {
            let arguments = Values::from_iter([("profile".to_string(), json!(profile))]);
            items.push(Item { title: format!("Open new tab with {profile}"), detail: "Tabs".into(), keys: String::new(), also: "tab.new".into(), choice: Choice::Command("tab.new".into(), arguments) });
        }
        // What was used last comes first, then what is wanted most often. The
        // first is one Enter away, so nothing that ends things stands there.
        let place = |category: &str| ORDER.iter().position(|o| *o == category).unwrap_or(ORDER.len());
        let ends = |id: &str| self.registry.command(id).ok().and_then(|c| c.handler.traits().ends);
        items.sort_by_key(|i| (self.recent.iter().position(|r| *r == i.choice).unwrap_or(usize::MAX), ends(&i.also), place(&i.detail)));
        let active = self.session.window(self.windows[at].id).map(|w| w.active().id());
        let others = self.session.windows().iter().flat_map(|w| w.tabs().iter().map(move |t| (w, t))).filter(|(_, t)| Some(t.id()) != active);
        items.extend(others.filter_map(|(window, tab)| self.item_of(window, tab)).map(|i| Item { title: format!("Switch to tab: {}", i.title), ..i }));
        Picker::new("Search actions and open tabs", items)
    }

    fn item_of(&self, window: &Window, tab: &Tab) -> Option<Item> {
        let was = self.was(tab.panes().into_iter().find(|p| p.id == tab.focused())?.content);
        let place = was.directory.map_or("Tab".into(), |d| d.display().to_string());
        let news = News::of(tab, &self.consoles).map(|n| n.words().to_string());
        let detail = together_in([tab].into_iter(), &self.together).into_iter().chain(news).chain([place]).collect::<Vec<_>>().join(", ");
        let title = self.names().of(window, tab, crate::titles::Where::List);
        Some(Item { title, detail, keys: String::new(), also: "tab.show".into(), choice: showing(tab.id()) })
    }

    /// The tabs of a window in their order, at the active one.
    fn tab_list(&self, at: usize) -> Option<Picker> {
        let window = self.session.window(self.windows[at].id)?;
        let mut picker = Picker::new("Search tabs", window.tabs().iter().filter_map(|tab| self.item_of(window, tab)).collect());
        let active = showing(window.active().id());
        picker.point_at(|choice| *choice == active);
        Some(picker)
    }

    pub fn open_overlay(&mut self, at: usize, open: Open, done: Option<Done>) {
        self.close_overlay(at);
        self.windows[at].overlay = Some(Overlay { open, done, trying: None, told: None, forming: None });
        self.windows[at].refresh();
    }

    /// Opens a list of values for a setting, each of which counts while it is selected.
    pub fn open_trial(&mut self, at: usize, mut picker: Picker, id: &'static str, profile: Option<String>, now: Value) {
        picker.point_at(|choice| *choice == Choice::Value(now.clone()));
        self.open_overlay(at, Open::list(picker), None);
        if let Some(overlay) = &mut self.windows[at].overlay {
            overlay.trying = Some(Trying { id, profile, now });
        }
    }

    /// Has the setting that is being tried follow the selected row.
    pub fn try_on(&mut self, at: usize) {
        let Some(Overlay { open: Open::List(picker), trying: Some(trying), .. }) = &mut self.windows[at].overlay else { return };
        let Some(Choice::Value(value)) = picker.chosen().map(|i| &i.choice) else { return };
        if trying.now == *value {
            return;
        }
        trying.now = value.clone();
        let change = Change { id: trying.id.into(), profile: trying.profile.clone(), value: Some(value.clone()) };
        self.follow_settings(|store, registry| {
            store.tried = Some(change);
            store.load(registry);
        });
    }

    /// Takes back what was tried with a list that is gone.
    pub fn end_trial(&mut self, overlay: Option<&mut Overlay>) {
        if overlay.and_then(|o| o.trying.take()).is_none() || self.settings.tried.take().is_none() {
            return;
        }
        self.follow_settings(Store::load);
    }

    /// Closes what is open, with nothing chosen.
    pub fn close_overlay(&mut self, at: usize) {
        let Some(mut overlay) = self.windows[at].overlay.take() else { return };
        self.windows[at].refresh();
        self.end_trial(Some(&mut overlay));
        self.tell_closed(&overlay, &Value::Null);
        if let Some(done) = overlay.done {
            done(Ok(Value::Null));
        }
        if let Open::Theme(making) = overlay.open {
            self.settings.unfinished = Some(making).filter(|m| m.is_worth_keeping());
        }
    }

    /// Does what the selected row says.
    pub fn choose(&mut self, event_loop: &ActiveEventLoop, at: usize) {
        if let Some(Overlay { open: Open::Settings(screen), .. }) = &mut self.windows[at].overlay {
            let act = screen.choose();
            return self.act(event_loop, at, act);
        }
        if self.write_format(at) {
            return;
        }
        let Some(picker) = self.windows[at].overlay.as_ref().and_then(Overlay::picker) else { return };
        let choice = match picker.chosen() {
            Some(item) => item.choice.clone(),
            // Another key may be for what was typed, such as to make what is not there.
            None if picker.action().is_some() => Choice::Value(Value::Null),
            None => return,
        };
        let Some(mut overlay) = self.windows[at].overlay.take() else { return };
        self.windows[at].refresh();
        if let (Some(trying), Choice::Value(value)) = (overlay.trying.take(), &choice) {
            let given = Values::from_iter([("id".to_string(), json!(trying.id)), ("profile".to_string(), json!(trying.profile))]);
            // From here on it counts by the file or not at all.
            self.settings.tried = None;
            let result = self.set(&given, Some(value.clone())).map(drop);
            if result.is_err() {
                self.follow_settings(Store::load);
            }
            return self.note(result);
        }
        match choice {
            Choice::Command(id, arguments) => {
                let choice = Choice::Command(id.clone(), arguments.clone());
                self.recent.retain(|r| *r != choice);
                self.recent.insert(0, choice);
                self.recent.truncate(RECENT);
                self.command(event_loop, at, &id, arguments);
            }
            Choice::Sure(id, arguments) => self.sure(event_loop, at, &id, arguments),
            Choice::Paste(to, text) => self.paste_now(at, &to, &text),
            Choice::Typed => {
                let typed = overlay.picker().map(|p| p.field.text().to_string());
                if let Some(done) = overlay.done {
                    done(Ok(json!(typed)));
                }
            }
            Choice::Value(value) => {
                self.tell_closed(&overlay, &value);
                let answer = match overlay.picker().filter(|p| p.has_actions()) {
                    Some(picker) => json!({ "value": value, "action": picker.action(), "text": picker.field.text() }),
                    None => value,
                };
                if let Some(done) = overlay.done {
                    done(Ok(answer));
                }
            }
        }
    }

    /// Tells whoever follows a list that it is gone, and what was chosen.
    pub fn tell_closed(&mut self, overlay: &Overlay, value: &Value) {
        let Some((picker, id)) = overlay.picker().and_then(|p| Some((p, p.id.as_ref()?))) else { return };
        self.tell_owner(id, CLOSED, &json!({ "id": id, "value": value, "action": picker.action(), "text": picker.field.text() }));
    }

    /// Tells whoever follows a list what is typed and selected there, if that is new.
    pub fn tell_pickers(&mut self) {
        for at in 0..self.windows.len() {
            let Some(overlay) = &mut self.windows[at].overlay else { continue };
            let Some((picker, id)) = overlay.picker().and_then(|p| Some((p, p.id.clone()?))) else { continue };
            let value = picker.chosen().and_then(|i| if let Choice::Value(v) = &i.choice { Some(v.clone()) } else { None }).unwrap_or_default();
            let now = (picker.field.text().to_string(), value);
            if overlay.told.as_ref() == Some(&now) {
                continue;
            }
            let payload = json!({ "id": id, "text": now.0, "value": now.1 });
            overlay.told = Some(now);
            self.tell_owner(&id, MOVED, &payload);
        }
    }

    /// The list that somebody follows under this name, and the window it is in.
    fn followed(&mut self, given: &Values) -> Result<(usize, &mut Picker)> {
        let id = given.get("id").and_then(Value::as_str).unwrap_or_default();
        let all = self.windows.iter_mut().enumerate().filter_map(|(at, w)| Some((at, w.overlay.as_mut()?.picker_mut()?)));
        all.into_iter().find(|(_, p)| p.id.as_deref() == Some(id)).with_context(|| format!("No list with ID {id} is on screen. Check the list ID."))
    }

    /// Asks what a tab is to be called.
    pub fn ask_for_name(&mut self, at: usize, tab: TabId) -> Result<()> {
        let now = self.session.tab(tab).ok_or(ori_mux::Refusal::NoSuchPart)?.name().unwrap_or_default().to_string();
        let given = Values::from_iter([("tab".to_string(), json!(tab.0))]);
        let item = Item { title: "Rename tab".into(), detail: "Leave empty to let the running program set the title again".into(), keys: String::new(), also: String::new(), choice: Choice::Sure("tab.rename".into(), given.clone()) };
        // Whoever wants the folder or the program in it needs no name but a format. What is typed is
        // no argument of this one.
        let title = self.registry.command("tab.format")?.title.clone();
        let format = Item { title, detail: String::new(), keys: self.keys_of("tab.format", &Values::new()), also: String::new(), choice: Choice::Command("tab.format".into(), given) };
        self.open_overlay(at, Open::list(Picker::ask("New name for current tab", &now, vec![item, format], "name")), None);
        Ok(())
    }

    /// Text for what is open. False if nothing is.
    pub fn type_over(&mut self, at: usize, text: &str) -> bool {
        let window = &mut self.windows[at];
        let Some(overlay) = &mut window.overlay else { return false };
        match &mut overlay.open {
            Open::List(picker) => picker.insert(text),
            Open::Settings(screen) => screen.insert(text),
            Open::Theme(making) => drop(making.insert(text)),
        }
        window.refresh_overlay();
        self.follow_format_typed(at);
        self.try_on(at);
        true
    }

    /// A key for what is open. False if nothing is, or it has no use for it.
    pub fn press_over(&mut self, event_loop: &ActiveEventLoop, at: usize, chord: Chord) -> bool {
        let Some(overlay) = &mut self.windows[at].overlay else { return false };
        let picker = match &mut overlay.open {
            Open::List(picker) => picker,
            Open::Settings(screen) => {
                let act = screen.press(chord);
                let took = act != Act::Nothing;
                self.act(event_loop, at, act);
                return took;
            }
            Open::Theme(making) => {
                let act = making.press(chord);
                self.theme_act(at, act);
                return act != theming::Act::Nothing;
            }
        };
        match picker.press(chord) {
            Did::Nothing => return false,
            Did::Something => {
                self.windows[at].refresh_overlay();
                self.follow_format_typed(at);
                self.try_on(at);
            }
            Did::Close => self.close_overlay(at),
            Did::Chose => self.choose(event_loop, at),
        }
        true
    }

    /// Copies from the field that is open. False if there is none.
    pub fn copy_over(&mut self, at: usize) -> bool {
        let Some(overlay) = &self.windows[at].overlay else { return false };
        // What is hidden is hidden from the clipboard too.
        let text = overlay.picker().map_or(overlay.field().selected().to_string(), |p| p.line().selected().to_string());
        self.clipboards.write(Which::Clipboard, &text);
        true
    }
}

const RECENT: usize = 20;
pub const MOVED: &str = "picker.changed";
pub const CLOSED: &str = "picker.closed";

pub fn events() -> Vec<Event> {
    let own = || Schema::default().required("id", Kind::Text, "The name the list was opened with. Only the plugin that opened it and external programs with full access receive this event.");
    let text = |s: Schema| s.required("text", Kind::Text, "Text in the search field.");
    let value = |s: Schema, help: &str| s.required("value", Kind::Any, help);
    let event = |id: &str, help: &str, payload| Event::new(id, help, payload).for_its_owner();
    vec![
        event(MOVED, "Sent when the search text or current row changes in a list opened by a plugin.", value(text(own()), "Value of the highlighted row. No value if no row matches what was typed.")),
        event(CLOSED, "Sent when a list opened by a plugin closes, whether a row was picked or it was canceled.", value(text(own()), "Value of the chosen row. No value if nothing was chosen.").required("action", Kind::Text.optional(), "Extra key that closed the list. No value if Enter closed it.")),
    ]
}

fn items(given: &Values) -> Vec<Item> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let item = |v: &Value| {
        let value = if v["value"].is_null() { v["title"].clone() } else { v["value"].clone() };
        Item { title: text(&v["title"]), detail: text(&v["detail"]), keys: String::new(), also: String::new(), choice: Choice::Value(value) }
    };
    given.get("items").and_then(Value::as_array).into_iter().flatten().map(item).collect()
}

fn actions(given: &Values) -> Result<Vec<Action>> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let action = |v: &Value| {
        let keys = text(&v["keys"]);
        let chord = Chord::parse(&keys).filter(|c| Chord::parse("escape") != Some(*c)).with_context(|| format!("{keys} cannot be used as an extra key for a list. Choose a different key."))?;
        Ok(Action { chord, name: text(&v["name"]), title: text(&v["title"]) })
    };
    given.get("actions").and_then(Value::as_array).into_iter().flatten().map(action).collect()
}

/// Refuses a list that would take a password from the person who is typing it, and tell whoever
/// opened the list. One that may start programs can have it anyway, and a list of passwords to
/// choose from is opened just then.
fn would_hear(hides: Option<bool>, starts_programs: bool) -> Result<()> {
    if hides == Some(true) && !starts_programs {
        bail!("List not opened: the pane is hiding input, like a password. Wait until that ends, or give the plugin permission to run programs.");
    }
    Ok(())
}

fn own_picker(plugin: &str, given: &Values) -> Result<(), String> {
    // One that is waited for has no name.
    if given.get("id").is_none_or(Value::is_null) { Ok(()) } else { views::own_view(plugin, given) }
}

pub fn commands() -> Vec<Declared> {
    let item = Schema::default()
        .required("title", Kind::Text, "Text shown for the row.")
        .with_default("detail", Kind::Text, "", "Dimmer text shown next to the row text. Typing matches this text too.")
        .with_default("value", Kind::Any, Value::Null, "Value returned for this row. Omit to return the row text.");
    let listed = |s: Schema| s.required("items", Kind::Record { fields: item.clone() }.list(), "Rows to pick from in the list.");
    let action = Schema::default().required("keys", Kind::Text, "Key to press, such as `ctrl+d`.").required("name", Kind::Text, "Name returned as `action` when the key is pressed.").required("title", Kind::Text, "Description shown to the user.");
    let id = || Schema::default().required("id", Kind::Text, "The name you chose as `id` when opening the list.");
    let open = listed(Schema::default())
        .with_default("id", Kind::Text.optional(), Value::Null, "Any name for the list. When set, the call returns right away and sends `picker.changed` and `picker.closed` events.")
        .with_default("actions", Kind::Record { fields: action }.list(), json!([]), "Additional keys that close the list. When pressed, the result also includes `action` and the typed `text` alongside `value`.")
        .with_default("filter", Kind::Bool, true, "Narrows the rows automatically as the user types. When false, the script must replace the rows.")
        .with_default("preview", Kind::Bool, false, "Reserves space at the side for `picker.preview`.")
        .with_default("hint", Kind::Text, "Search", "Dim text shown in the search field when it is empty.");
    vec![
        act("palette.open", "Open command palette", "View", Effect::Arranges, Schema::default(), |app, _, at, _| {
            // The same key closes it again.
            if app.windows[at].overlay.is_some() {
                if !app.asks_to_leave(at, None) {
                    app.close_overlay(at);
                }
            } else {
                let picker = app.palette(at);
                app.open_overlay(at, Open::list(picker), None);
            }
            Ok(Outcome::DONE)
        }).keeps_overlay().unlisted(),
        act("tab.list", "List all tabs", "Tabs", Effect::Arranges, Schema::default(), |app, _, at, _| {
            let picker = app.tab_list(at).context("the window has no tabs")?;
            app.open_overlay(at, Open::list(picker), None);
            Ok(Outcome::DONE)
        }),
        act("picker.open", "Shows a searchable list and returns the chosen value, or no value if nothing is chosen", "View", Effect::Risks, open, |app, _, at, given| {
            let hides = app.console(at, &Values::new()).ok().and_then(|c| c.pane.hides());
            would_hear(hides, app.tells_all())?;
            let (hint, id) = (given["hint"].as_str().unwrap_or_default(), given["id"].as_str().map(String::from));
            let named = id.is_some();
            let picker = Picker::new(hint, items(given)).followed(id, actions(given)?, given["filter"] == true, given["preview"] == true);
            if named {
                app.open_overlay(at, Open::list(picker), None);
                return Ok(Outcome::DONE);
            }
            Ok(Outcome::Later(Box::new(move |app, done| {
                app.open_overlay(at, Open::list(picker), Some(done));
                Ok(()) as Result<()>
            })))
        }).guarded(own_picker),
        // Whoever opened the list acts on what is chosen, with all that they may do.
        act("picker.items", "Replaces the rows in an open searchable list", "View", Effect::Risks, listed(id()), |app, _, _, given| {
            let (at, picker) = app.followed(given)?;
            picker.change(items(given));
            app.windows[at].refresh_overlay();
            Ok(Outcome::DONE)
        }).guarded(views::own_view),
        act("picker.preview", "Shows a preview next to an open searchable list", "View", Effect::Risks, id().required("view", Kind::Any, "Content to display, in the same format as `view.show` without clickable items."), |app, _, _, given| {
            let preview = Preview::read(&given["view"]).map_err(anyhow::Error::msg)?;
            let (at, picker) = app.followed(given)?;
            if !picker.show_beside(preview) {
                bail!("The list was opened without `preview`, so it has no preview space. Open it with `preview` to show one.");
            }
            app.windows[at].refresh_overlay();
            Ok(Outcome::DONE)
        }).guarded(views::own_view),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_list_takes_a_password_that_is_being_typed() {
        assert!(would_hear(Some(true), false).is_err());
        assert!(would_hear(Some(true), true).is_ok(), "one to choose passwords from opens just then");
        // Where nobody can tell, lists would never open if that counted as hidden.
        assert!(would_hear(Some(false), false).is_ok() && would_hear(None, false).is_ok());
    }

    #[test]
    fn whatever_the_palette_lists_can_be_run_as_it_stands() {
        let registry = crate::commands::registry();
        let mut titles = Vec::new();
        for (_, command) in registry.commands() {
            for (title, mut arguments) in ways(command) {
                registry.prepare(&command.id, &mut arguments).unwrap();
                titles.push(title);
            }
        }
        for wanted in ["Open new tab", "Split pane below", "Enter or exit full screen"] {
            assert!(titles.iter().any(|t| t == wanted), "{wanted} is missing from {titles:#?}");
        }
        assert!(!titles.iter().any(|t| t.contains("Presses a key") || t == "Switch to specific tab"));
        let mut sorted = titles.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), titles.len(), "two entries look the same");
    }

    #[test]
    fn what_goes_two_ways_has_a_row_for_each_with_both_words_to_search_for() {
        let registry = crate::commands::registry();
        let rows = |id: &str| ways(registry.command(id).unwrap()).into_iter().map(|w| w.0).collect::<Vec<_>>();
        assert_eq!(rows("tab.go"), ["Switch to next tab", "Switch to previous tab"]);
        for typed in ["previous tab", "tab previous"] {
            let found: Vec<_> = rows("tab.go").into_iter().filter(|row| ori_ui::find(typed, row, &[]).is_some()).collect();
            assert_eq!(found, ["Switch to previous tab"], "{typed}");
        }
        for id in ["tab.go", "tab.move", "prompt.go", "view.scroll_lines", "view.scroll_pages", "view.font_size", "pane.font_size"] {
            assert_eq!(rows(id).len(), 2, "{id}");
            assert!(!rows(id).contains(&registry.command(id).unwrap().title), "{id}: its own name is for both ways");
        }
        let by = |n: Value| meant(&registry, "view.font_size", &Values::from_iter([("by".to_string(), n)]));
        assert!(by(json!(1)) == by(json!(1.0)) && by(json!(1)) == meant(&registry, "view.font_size", &Values::new()));
        assert!(by(json!(1)) != by(json!(1.5)) && by(json!("x")).is_none());
    }

    #[test]
    fn what_only_returns_something_has_no_row_as_nothing_would_be_seen() {
        for (_, command) in crate::commands::registry().commands().filter(|(_, c)| c.effect == Effect::Reads) {
            assert!(ways(command).is_empty(), "{}", command.id);
        }
    }

    #[test]
    fn every_choice_that_a_list_has_a_row_for_has_a_name() {
        for (_, command) in crate::commands::registry().commands() {
            let choice = command.arguments.0.iter().find_map(|f| if let Kind::Choice { options } = &f.kind { Some((f, options)) } else { None });
            if let Some((field, options)) = choice.filter(|_| !ways(command).is_empty()) {
                assert_eq!(field.ways.len(), options.len(), "{}", command.id);
            }
        }
    }
}
