//! Colours that the person gives to tabs, and the menu of a tab. A colour is shown as the stripe
//! that programs can ask for too, and never hides which tab is the active one.

use crate::app::App;
use crate::chrome::Area;
use crate::commands::{Declared, Outcome, act};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::restore::duplicate;
use crate::theme::{TAB_COLORS, tab_color};
use crate::window::Under;
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::TabId;
use serde_json::{Value, json};
use winit::event_loop::ActiveEventLoop;

/// The rows of the list, for `theme::TAB_COLORS`.
const TITLES: [&str; TAB_COLORS.len()] = ["Red", "Yellow", "Green", "Cyan", "Blue", "Magenta"];

pub fn commands() -> Vec<Declared> {
    let tab = || Schema::default().with_default("tab", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the tab to act on. Defaults to the current tab.");
    vec![
        act(
            "tab.color",
            "Set tab color",
            "Tabs",
            Effect::Arranges,
            tab().with_default("color", Kind::Text.optional(), Value::Null, "Color from the color scheme (red, yellow, green, cyan, blue, magenta) or a hex code like `#33aa55`. An empty string removes the color. Omit to pick from a list."),
            |app, event_loop, at, given| {
                let tab = app.tab_meant(at, given)?;
                match given.get("color").and_then(Value::as_str) {
                    Some(said) => app.color_tab(event_loop, tab, said)?,
                    None => app.ask_for_color(at, tab)?,
                }
                Ok(Outcome::DONE)
            },
        ),
        act("tab.menu", "Open tab menu", "Tabs", Effect::Arranges, tab(), |app, _, at, given| {
            app.open_tab_menu(at, app.tab_meant(at, given)?)?;
            Ok(Outcome::DONE)
        }),
        duplicate::acts::command(),
    ]
}

impl App {
    fn color_tab(&mut self, event_loop: &ActiveEventLoop, tab: TabId, said: &str) -> Result<()> {
        let color = match said.trim() {
            "" => None,
            said => match tab_color(said) {
                None => bail!("Unknown tab color \"{said}\". Use red, yellow, green, cyan, blue, magenta, or a hex code such as #33aa55."),
                color => color,
            },
        };
        if self.session.tab(tab).context(ori_mux::Refusal::NoSuchPart)?.color() != color.as_deref() {
            self.session.color_tab(tab, color)?;
            self.settle(event_loop);
        }
        Ok(())
    }

    fn ask_for_color(&mut self, at: usize, tab: TabId) -> Result<()> {
        let now = self.session.tab(tab).context(ori_mux::Refusal::NoSuchPart)?.color().unwrap_or_default().to_string();
        let item = |(name, title): (&str, &str)| {
            let given = Values::from_iter([("tab".to_string(), json!(tab.0)), ("color".to_string(), json!(name))]);
            Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice: Choice::Sure("tab.color".into(), given) }
        };
        let mut picker = Picker::new("Choose a tab color", TAB_COLORS.iter().map(|c| c.0).zip(TITLES).chain([("", "Remove color")]).map(item).collect());
        // The row that counts now is the one that Enter leaves as it is.
        picker.point_at(|choice| matches!(choice, Choice::Sure(_, given) if !now.is_empty() && given["color"] == json!(now)));
        self.open_overlay(at, Open::list(picker), None);
        Ok(())
    }

    /// Opens the menu of a tab at the pointer if that is on it, else at the tab.
    fn open_tab_menu(&mut self, at: usize, tab: TabId) -> Result<()> {
        self.session.tab(tab).context(ori_mux::Refusal::NoSuchPart)?;
        let window = &self.windows[at];
        let place = match window.under {
            Under::Area(Area::Tab(id) | Area::CloseTab(id)) if id == tab => window.pointer,
            _ => window.area(Area::Tab(tab)).map_or((0.0, 0.0), |r| (r.x.into(), (r.y + r.height).into())),
        };
        let given = Values::from_iter([("tab".to_string(), json!(tab.0))]);
        let item = |id: &str| {
            let title = self.registry.command(id)?.title.clone();
            let keys = self.keys_of(id, &Values::new()).split("  ").next().unwrap_or_default().to_string();
            anyhow::Ok(Item { title, detail: String::new(), keys, also: String::new(), choice: Choice::Command(id.into(), given.clone()) })
        };
        let items = ["tab.rename", "tab.color", "tab.duplicate", "tab.close"].into_iter().map(item).collect::<Result<_>>()?;
        self.open_overlay(at, Open::list(Picker::menu(place, items)), None);
        Ok(())
    }
}
