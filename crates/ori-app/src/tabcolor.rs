//! Colours that the person gives to tabs, and the menu of a tab. The stripe is what programs can
//! ask for too. The ground and the text are the person's alone.

use crate::app::App;
use crate::choosing::{self, naming, naming_tabs};
use crate::chrome::Area;
use crate::commands::{Declared, Outcome, act};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::restore::duplicate;
use crate::theme::{TAB_COLORS, given_color};
use crate::window::Under;
use anyhow::{Context, Result};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::{TabColors, TabId};
use serde_json::{Value, json};
use winit::event_loop::ActiveEventLoop;

/// The rows of the list, for `theme::TAB_COLORS`.
pub const TITLES: [&str; TAB_COLORS.len()] = ["Red", "Yellow", "Green", "Cyan", "Blue", "Magenta"];

/// What of a tab has a colour of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Stripe,
    Back,
    Text,
}

impl Part {
    const ALL: [Self; 3] = [Self::Stripe, Self::Back, Self::Text];
    const WORDS: [&str; 3] = ["stripe", "background", "text"];
    const TITLES: [&str; 3] = ["Set tab stripe color", "Set tab background color", "Set tab text color"];
    const HINTS: [&str; 3] = ["Choose a tab color", "Search tab background colors", "Search tab text colors"];

    fn given(given: &Values) -> Self {
        let said = given.get("part").and_then(Value::as_str);
        Self::ALL.into_iter().find(|p| Some(Self::WORDS[*p as usize]) == said).unwrap_or(Self::Stripe)
    }

    fn of(self, colors: &mut TabColors) -> &mut Option<String> {
        match self {
            Self::Stripe => &mut colors.stripe,
            Self::Back => &mut colors.back,
            Self::Text => &mut colors.text,
        }
    }
}

pub fn commands() -> Vec<Declared> {
    let tab = || Schema::default().with_default("tab", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the tab to act on. Defaults to the current tab.");
    vec![
        act(
            "tab.color",
            "Set tab color",
            "Tabs",
            Effect::Arranges,
            naming_tabs(tab()).with_default("color", Kind::Text.optional(), Value::Null, "Color from the color scheme (red, yellow, green, cyan, blue, magenta) or a hex code like `#33aa55`. An empty string removes the color. Omit to pick from a list.")
                .with_default("part", Kind::choice(&Part::WORDS), Part::WORDS[0], "Which part of the tab to color: `stripe`, `background`, or `text`. Defaults to `stripe`.")
                .called(&Part::TITLES),
            |app, event_loop, at, given| {
                let (tabs, part) = (app.tabs_meant(at, given)?, Part::given(given));
                match given.get("color").and_then(Value::as_str) {
                    Some(said) => app.color_tabs(event_loop, &tabs, part, said)?,
                    None => app.ask_for_color(at, &tabs, part)?,
                }
                Ok(Outcome::DONE)
            },
        ),
        act("tab.menu", "Open tab menu", "Tabs", Effect::Arranges, tab(), |app, _, at, given| {
            app.open_tab_menu(at, app.tab_meant(at, given)?)?;
            Ok(Outcome::DONE)
        }),
        duplicate::acts::command(),
        choosing::acts::command(),
    ]
}

impl App {
    fn color_tabs(&mut self, event_loop: &ActiveEventLoop, tabs: &[TabId], part: Part, said: &str) -> Result<()> {
        let color = given_color(said)?;
        let mut changes = false;
        for tab in tabs {
            let mut colors = self.session.tab(*tab).context(ori_mux::Refusal::NoSuchPart)?.colors().clone();
            if *part.of(&mut colors) != color {
                part.of(&mut colors).clone_from(&color);
                self.session.dress_tab(*tab, colors)?;
                changes = true;
            }
        }
        if changes {
            self.settle(event_loop);
        }
        Ok(())
    }

    /// Lists the colours for one part of a tab, or of several, and below them the ways to its
    /// other parts.
    fn ask_for_color(&mut self, at: usize, tabs: &[TabId], part: Part) -> Result<()> {
        let color = |tab: &TabId| Ok(part.of(&mut self.session.tab(*tab).context(ori_mux::Refusal::NoSuchPart)?.colors().clone()).take().unwrap_or_default());
        let mut colors = tabs.iter().map(color).collect::<Result<Vec<_>>>()?;
        colors.dedup();
        // Of several only one that they all have counts now.
        let now = if colors.len() == 1 { colors.remove(0) } else { String::new() };
        let item = |part: Part, color: Option<&str>, title: &str| {
            let mut given = Values::from_iter([naming(tabs), ("part".to_string(), json!(Part::WORDS[part as usize]))]);
            given.extend(color.map(|c| ("color".to_string(), json!(c))));
            Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice: Choice::Sure("tab.color".into(), given) }
        };
        let named = TAB_COLORS.iter().map(|c| c.0).zip(TITLES).chain([("", "Remove color")]).map(|(name, title)| item(part, Some(name), title));
        let others = Part::ALL.into_iter().filter(|p| *p != part).map(|p| item(p, None, Part::TITLES[p as usize]));
        let mut picker = Picker::new(Part::HINTS[part as usize], named.chain(others).collect());
        // The row that counts now is the one that Enter leaves as it is.
        picker.point_at(|choice| matches!(choice, Choice::Sure(_, given) if !now.is_empty() && given.get("color") == Some(&json!(now))));
        self.open_overlay(at, Open::list(picker), None);
        Ok(())
    }

    fn open_tab_menu(&mut self, at: usize, tab: TabId) -> Result<()> {
        let held = self.session.held_with(tab);
        if held.len() > 1 {
            return self.open_menu_of_several(at, tab, &held);
        }
        let own = self.session.tab(tab).context(ori_mux::Refusal::NoSuchPart)?.group();
        let others = self.session.windows().iter().flat_map(|w| w.groups()).any(|g| Some(g.id()) != own);
        let rows = [("tab.rename", true), ("tab.format", true), ("tab.color", true), ("tab.duplicate", true), ("group.new", true), ("group.add", others), ("group.remove", own.is_some()), ("tab.close", true)];
        self.open_menu_of(at, Area::Tab(tab), ("tab", tab.0), &rows)
    }

    /// Opens a menu of commands for one part of the bar. Only what would do something is in it.
    pub fn open_menu_of(&mut self, at: usize, part: Area, (name, id): (&str, u64), rows: &[(&str, bool)]) -> Result<()> {
        let given = Values::from_iter([(name.to_string(), json!(id))]);
        let item = |id: &str| anyhow::Ok(self.menu_item(id, self.registry.command(id)?.title.clone(), &given));
        let items = rows.iter().filter(|(_, does)| *does).map(|(id, _)| item(id)).collect::<Result<_>>()?;
        self.open_menu_at(at, part, items);
        Ok(())
    }

    /// A row of a menu, with the key that does the same to what is current.
    pub fn menu_item(&self, id: &str, title: String, given: &Values) -> Item {
        let keys = self.keys_of(id, &Values::new()).split("  ").next().unwrap_or_default().to_string();
        Item { title, detail: String::new(), keys, also: String::new(), choice: Choice::Command(id.into(), given.clone()) }
    }

    /// Opens a menu at the pointer if that is on the part it is for, else at the part.
    pub fn open_menu_at(&mut self, at: usize, part: Area, items: Vec<Item>) {
        let window = &self.windows[at];
        let on = match window.under {
            Under::Area(Area::CloseTab(id)) => Area::Tab(id) == part,
            Under::Area(area) => area == part,
            _ => false,
        };
        let place = if on { window.pointer } else { window.area(part).map_or((0.0, 0.0), |r| (r.x.into(), (r.y + r.height).into())) };
        self.open_overlay(at, Open::list(Picker::menu(place, items)), None);
    }
}
