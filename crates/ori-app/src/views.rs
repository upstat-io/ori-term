//! What plugins and callers from outside show around the panes: words in the status
//! line and the bar, and panels beside the panes. They hand over a small tree as data,
//! which is kept and drawn until they hand over another. So drawing never waits for
//! them, and a tree that says the same again costs nothing.

use crate::app::App;
use crate::chrome::Area;
use crate::commands::{act, Declared, Outcome};
use crate::outside::Maker;
use crate::theme::Chrome;
use anyhow::{Context, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_render::quad::Rgba;
use ori_ui::{Border, Length, View};
use serde::Deserialize;
use serde_json::{Value, json};
use winit::event_loop::ActiveEventLoop;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    StatusStart,
    StatusEnd,
    Bar,
    Left,
    Right,
    /// Over the panes, in the middle. It takes no room from them, and no keys.
    Over,
}

const PLACES: [&str; 6] = ["status_start", "status_end", "bar", "left", "right", "over"];

/// More than anyone can look at, and few enough to draw in a moment.
const MOST_PIECES: usize = 2000;
const DEEPEST: usize = 16;
const LONGEST: usize = 2000;

/// A command with what it is told, as in the settings for keys.
#[derive(Debug, Clone, PartialEq)]
struct Action {
    command: String,
    arguments: Values,
}

#[derive(Debug, Clone, PartialEq)]
enum Body {
    Text(String),
    Row(Vec<Piece>),
    Column(Vec<Piece>),
}

#[derive(Debug, Clone, PartialEq)]
struct Piece {
    body: Body,
    color: Option<Color>,
    fill: Option<Color>,
    size: Option<f64>,
    bold: bool,
    gap: f64,
    padding: f64,
    length: Option<f64>,
    grow: Option<f64>,
    /// Its place among all that can be clicked.
    click: Option<(usize, Action)>,
}

/// One of the theme's, so that it fits in light and dark, or one that is meant exactly.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Color {
    Named(usize),
    Exact(Rgba),
}

type Named = (&'static str, fn(&Chrome) -> Rgba);
const COLORS: [Named; 10] = [
    ("text", |c| c.text),
    ("muted", |c| c.text_muted),
    ("bright", |c| c.text_bright),
    ("accent", |c| c.accent),
    ("danger", |c| c.danger),
    ("base", |c| c.base),
    ("surface", |c| c.surface),
    ("hover", |c| c.hover),
    ("border", |c| c.border),
    ("border_strong", |c| c.border_strong),
];

impl Color {
    fn read(name: &str) -> Result<Self, String> {
        if let Some(at) = COLORS.iter().position(|c| c.0 == name) {
            return Ok(Self::Named(at));
        }
        let digits = name.strip_prefix('#').filter(|d| d.len() == 6 && d.is_ascii());
        let part = |at: usize| digits.and_then(|d| u8::from_str_radix(&d[at..at + 2], 16).ok());
        match (part(0), part(2), part(4)) {
            (Some(r), Some(g), Some(b)) => Ok(Self::Exact([r, g, b, 255])),
            _ => Err(format!("Unknown color {name}. Use a hex code like `#rrggbb` or one of these: {}", COLORS.map(|c| c.0).join(", "))),
        }
    }

    fn of(self, c: &Chrome) -> Rgba {
        match self {
            Self::Named(at) => COLORS[at].1(c),
            Self::Exact(color) => color,
        }
    }
}

/// What one piece may say, as it comes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Given {
    text: Option<Value>,
    row: Option<Value>,
    column: Option<Value>,
    color: Option<String>,
    fill: Option<String>,
    size: Option<f64>,
    #[serde(default)]
    bold: bool,
    #[serde(default)]
    gap: f64,
    #[serde(default)]
    padding: f64,
    length: Option<f64>,
    grow: Option<f64>,
    click: Option<Value>,
}

#[derive(Default)]
struct Reader {
    pieces: usize,
    clicks: usize,
}

impl Reader {
    fn all(&mut self, value: &Value, depth: usize) -> Result<Vec<Piece>, String> {
        match value {
            Value::Array(all) => all.iter().map(|v| self.piece(v, depth)).collect(),
            // An empty table of Lua's is either.
            Value::Object(none) if none.is_empty() => Ok(Vec::new()),
            _ => Err("The `row` and `column` entries must be lists. Provide a list value.".into()),
        }
    }

    fn piece(&mut self, value: &Value, depth: usize) -> Result<Piece, String> {
        self.pieces += 1;
        if self.pieces > MOST_PIECES || depth > DEEPEST {
            return Err(format!("The view is over the limit of {MOST_PIECES} parts or {DEEPEST} levels. Simplify it to stay within these limits."));
        }
        let words = |v: &Value| match v {
            Value::String(text) => Ok(text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(LONGEST).collect()),
            Value::Number(n) => Ok(n.to_string()),
            _ => Err(format!("{v} is not text. Use text here instead.")),
        };
        if !value.is_object() {
            let body = Body::Text(words(value)?);
            return Ok(Piece { body, color: None, fill: None, size: None, bold: false, gap: 0.0, padding: 0.0, length: None, grow: None, click: None });
        }
        let given = Given::deserialize(value).map_err(|e| e.to_string())?;
        let body = match (&given.text, &given.row, &given.column) {
            (Some(text), None, None) => Body::Text(words(text)?),
            (None, Some(row), None) => Body::Row(self.all(row, depth + 1)?),
            (None, None, Some(column)) => Body::Column(self.all(column, depth + 1)?),
            _ => return Err("Each view part must have exactly one of `row`, `column`, or `text`. Add one or remove extras.".into()),
        };
        let color = |name: &Option<String>| name.as_deref().map(Color::read).transpose();
        let click = given.click.as_ref().map(action).transpose()?.map(|action| {
            self.clicks += 1;
            (self.clicks - 1, action)
        });
        let length = |v: f64| v.clamp(0.0, 10_000.0);
        Ok(Piece {
            body,
            color: color(&given.color)?,
            fill: color(&given.fill)?,
            size: given.size.map(|s| s.clamp(6.0, 72.0)),
            bold: given.bold,
            gap: length(given.gap),
            padding: length(given.padding),
            length: given.length.map(length),
            grow: given.grow.map(|g| g.clamp(0.0, 1000.0)),
            click,
        })
    }
}

fn action(value: &Value) -> Result<Action, String> {
    match value {
        Value::String(command) => Ok(Action { command: command.clone(), arguments: Values::new() }),
        Value::Object(given) => {
            let mut arguments = given.clone();
            let command = arguments.remove("run").and_then(|c| c.as_str().map(String::from)).ok_or("A `click` table is missing `run`. Add `run` with the action ID.")?;
            Ok(Action { command, arguments })
        }
        _ => Err("`click` must be an action ID or a table with `run` and the action's arguments".into()),
    }
}

impl Piece {
    /// `fixed` has its texts in the terminal's font.
    fn view(&self, number: u32, c: &Chrome, hover: Option<Area>, size: f64, fixed: bool) -> View<Area> {
        let size = self.size.unwrap_or(size);
        let area = self.click.as_ref().map(|(at, _)| Area::Piece(number, *at as u32));
        let hovered = area.is_some() && area == hover;
        let children = |all: &[Self]| all.iter().map(|p| p.view(number, c, hover, size, fixed)).collect();
        let mut view = match &self.body {
            Body::Text(text) => {
                let color = self.color.map_or(if hovered { c.text_bright } else { c.text_muted }, |color| color.of(c));
                let view = View::text(text.clone(), size, color);
                let view = if fixed { view.fixed() } else { view };
                if self.bold { view.bold() } else { view }
            }
            Body::Row(all) => View::row(children(all)),
            Body::Column(all) => View::column(children(all)),
        };
        view = view.gap(self.gap).padding([self.padding; 4]);
        if let Some(fill) = self.fill.map(|f| f.of(c)).or(hovered.then_some(c.hover)) {
            view = view.fill(fill);
        }
        if let Some(area) = area {
            view = view.id(area);
        }
        view.length(self.length.map(Length::Fixed).or(self.grow.map(Length::Share)).unwrap_or_default())
    }

    fn find(&self, at: usize) -> Option<&Self> {
        if self.click.as_ref().is_some_and(|c| c.0 == at) {
            return Some(self);
        }
        match &self.body {
            Body::Text(_) => None,
            Body::Row(all) | Body::Column(all) => all.iter().find_map(|p| p.find(at)),
        }
    }

    fn words(&self) -> String {
        match &self.body {
            Body::Text(text) => text.trim().into(),
            Body::Row(all) | Body::Column(all) => all.iter().map(Self::words).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub id: String,
    /// Names it in areas. It stays when the content changes.
    pub number: u32,
    pub place: Place,
    order: i64,
    /// Of a panel, in logical pixels.
    pub width: f64,
    /// Only there, or in every window.
    window: Option<u64>,
    piece: Piece,
    /// Whose it is. A click does no more than that one may.
    maker: Maker,
}

impl Shown {
    fn read(given: &Values, maker: Maker) -> Result<Self, String> {
        let number = |name: &str| given.get(name).and_then(Value::as_f64).unwrap_or_default();
        let id = given.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        if id.is_empty() || id.len() > 100 {
            return Err("The view name is missing or too long. Give the view a short name.".into());
        }
        let place = Place::deserialize(given.get("place").unwrap_or(&Value::Null)).map_err(|e| e.to_string())?;
        let mut reader = Reader::default();
        let piece = reader.piece(given.get("view").unwrap_or(&Value::Null), 0)?;
        Ok(Self { id, number: 0, place, order: number("order") as i64, width: number("width"), window: given.get("window").and_then(Value::as_u64), piece, maker })
    }

    pub fn view(&self, c: &Chrome, hover: Option<Area>) -> View<Area> {
        let size = if self.is_panel() { 12.0 } else { 11.0 };
        self.piece.view(self.number, c, hover, size, false)
    }

    /// A panel as it stands beside the panes, scrolled so far.
    pub fn panel(&self, c: &Chrome, hover: Option<Area>, offset: f64, first: bool) -> View<Area> {
        let line = |there: bool| there.then_some(Border { width: crate::chrome::LINE, color: c.border });
        let sides = match self.place {
            Place::Over => [Some(Border { width: 2.0, color: c.border_strong }); 4],
            _ => [line(!first), line(self.place == Place::Left), None, line(self.place == Place::Right)],
        };
        View { id: Some(Area::Side(self.number)), ..View::column(vec![View::scroll(self.view(c, hover), offset, None).length(Length::Share(1.0))]) }.fill(c.surface).borders(sides).length(Length::Share(1.0))
    }

    fn is_panel(&self) -> bool {
        matches!(self.place, Place::Left | Place::Right | Place::Over)
    }

    pub fn is_in(&self, window: u64) -> bool {
        self.window.is_none_or(|w| w == window)
    }

    /// All its words, and those of what can be clicked, for those who do not see it.
    pub fn told(&self) -> (String, Vec<(u32, String)>) {
        let clicks = (0..).map_while(|at| Some((at as u32, self.piece.find(at)?.words())));
        (self.piece.words(), clicks.collect())
    }
}

#[derive(Debug, Default)]
pub struct Views {
    shown: Vec<Shown>,
    next: u32,
}

impl Views {
    /// Those at a place in a window, in their order.
    pub fn at(&self, place: Place, window: u64) -> impl Iterator<Item = &Shown> {
        self.shown.iter().filter(move |s| s.place == place && s.is_in(window))
    }

    pub fn all(&self, window: u64) -> impl Iterator<Item = &Shown> {
        self.shown.iter().filter(move |s| s.is_in(window))
    }

    /// How wide the panels on both sides are.
    pub fn sides(&self, window: u64) -> [f64; 2] {
        [Place::Left, Place::Right].map(|place| self.at(place, window).map(|s| s.width).fold(0.0, f64::max))
    }

    /// False if it is shown just like that already.
    fn show(&mut self, mut new: Shown) -> bool {
        if let Some(old) = self.shown.iter_mut().find(|s| s.id == new.id) {
            new.number = old.number;
            if *old == new {
                return false;
            }
            *old = new;
        } else {
            self.next += 1;
            new.number = self.next;
            self.shown.push(new);
        }
        self.shown.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
        true
    }

    fn hide(&mut self, which: impl Fn(&Shown) -> bool) -> bool {
        let before = self.shown.len();
        self.shown.retain(|s| !which(s));
        self.shown.len() != before
    }

    fn action(&self, number: u32, at: u32) -> Option<(&Shown, &Action)> {
        let shown = self.shown.iter().find(|s| s.number == number)?;
        Some((shown, &shown.piece.find(at as usize)?.click.as_ref()?.1))
    }
}

/// What stands beside a list to show more of the selected row.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview(Piece);

impl Preview {
    pub fn read(value: &Value) -> Result<Self, String> {
        let mut reader = Reader::default();
        let piece = reader.piece(value, 0)?;
        if reader.clicks > 0 { Err("The preview next to a list cannot contain clickable items. Remove them from the preview.".into()) } else { Ok(Self(piece)) }
    }

    pub fn view(&self, c: &Chrome) -> View<Area> {
        // Mostly what a program printed, or a file.
        self.0.view(0, c, None, 12.0, true)
    }

    pub fn words(&self) -> String {
        self.0.words()
    }
}

/// Whether an id belongs to a plugin.
fn is_of(id: &str, plugin: &str) -> bool {
    id.strip_prefix(plugin).is_some_and(|rest| rest.starts_with('.'))
}

/// Whether what a plugin wants to show may be shown.
pub fn check(plugin: &str, given: &Values, field: &str) -> Result<(), String> {
    let id = given.get(field).and_then(Value::as_str).unwrap_or_default();
    if is_of(id, plugin) { Ok(()) } else { Err(format!("Plugin {plugin} used an ID without its own name in front. Start its IDs with `{plugin}.`.")) }
}

pub fn own_view(plugin: &str, given: &Values) -> Result<(), String> {
    check(plugin, given, "id")
}

impl App {
    fn show_view(&mut self, given: &Values) -> anyhow::Result<()> {
        let new = Shown::read(given, self.outside.maker()).map_err(anyhow::Error::msg)?;
        if self.views.show(new) {
            self.views_changed();
        }
        Ok(())
    }

    /// Shows these in the place of all that a plugin showed.
    fn change_views(&mut self, plugin: &str, shows: &[Values]) {
        let maker = Maker::Plugin(plugin.into());
        let mut changed = self.views.hide(|s| s.maker == maker && !shows.iter().any(|g| g.get("id").is_some_and(|id| *id == s.id)));
        for given in shows {
            let mut given = given.clone();
            let read = self.registry.prepare("view.show", &mut given).map_err(|e| e.to_string()).and_then(|_| Shown::read(&given, maker.clone()));
            match read {
                Ok(new) => changed |= self.views.show(new),
                Err(problem) => eprintln!("ori-term: {plugin}: {problem}"),
            }
        }
        if changed {
            self.views_changed();
        }
    }

    fn views_changed(&mut self) {
        for at in 0..self.windows.len() {
            self.windows[at].look_if_hidden();
            let sides = self.views.sides(self.windows[at].id.0);
            if self.windows[at].sides != sides {
                self.windows[at].sides = sides;
                let result = self.arrange(at);
                self.note(result);
            }
            self.windows[at].refresh();
        }
    }

    /// Runs what a click on a piece is for.
    pub fn click_view(&mut self, event_loop: &ActiveEventLoop, at: usize, number: u32, piece: u32) {
        let Some((shown, action)) = self.views.action(number, piece) else { return };
        let (maker, action) = (shown.maker.clone(), action.clone());
        self.command_of(event_loop, at, &maker, action.command, action.arguments);
    }
}

pub fn commands() -> Vec<Declared> {
    let id = |help| Schema::default().required("id", Kind::Text, help);
    let show = id("Name of the text or panel. Replaces any existing one with the same name.")
        .required("place", Kind::choice(&PLACES), "Placement: `status_start` or `status_end` in the status bar, `bar` in the tab bar, `left` or `right` as a side panel, or `over` centered above the panes.")
        .required("view", Kind::Any, "String or table: `text`, `row`, or `column`; styles like `color`, `fill`, `bold`, `size`, `padding`, `gap`, `grow`, `length`; and `click` to run an action.")
        .with_default("order", Kind::Integer { min: -1000, max: 1000 }, 0, "Sort order when several share the same place, lowest first.")
        .with_default("width", Kind::Number { min: 40.0, max: 2000.0 }, 200, "Width of a side panel in pixels.")
        .with_default("window", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the only window to show it in. If omitted, shows it in all windows.");
    vec![
        act("view.show", "Adds plugin text or a panel to the window: in the status bar, tab bar, or beside or over panes", "View", Effect::Risks, show, |app, _, _, given| {
            app.show_view(given)?;
            Ok(Outcome::DONE)
        }).guarded(own_view).comes_with_code(App::change_views),
        act("view.hide", "Removes plugin text or a panel from the window", "View", Effect::Arranges, id("Name of the text or panel to remove. Use the same name it was shown under."), |app, _, _, given| {
            let id = given.get("id").and_then(Value::as_str).context("No view was given. Pass the ID of the view to remove.")?;
            if !app.views.hide(|s| s.id == id) {
                bail!("No view with ID {id} is on screen. Check the ID and try again.");
            }
            app.views_changed();
            Ok(Outcome::DONE)
        }).guarded(own_view),
        act("view.list", "Lists the plugin text and panels in the window", "View", Effect::Reads, Schema::default(), |app, _, _, _| {
            // Another plugin may show there what it read on a screen.
            let texts = app.tells_texts();
            let one = |s: &Shown| {
                let mut told = json!({ "id": s.id, "number": s.number, "place": PLACES[s.place as usize], "window": s.window, "clicks": s.told().1.len() });
                if texts { told["text"] = json!(s.told().0) } else { told["left_out"] = json!(true) }
                told
            };
            Ok(app.views.shown.iter().map(one).collect::<Value>().into())
        }).unlisted(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use ori_render::quad::Rect;
    use ori_render::text::{Text, TextOptions};
    use ori_ui::{Painted, paint};

    fn shown(id: &str, place: &str, view: Value) -> Result<Shown, String> {
        let mut given = Values::from_iter([("id".to_string(), json!(id)), ("place".into(), json!(place)), ("view".into(), view)]);
        commands()[0].command.arguments.check(&mut given).map_err(|e| e.to_string())?;
        Shown::read(&given, Maker::Plugin(id.split('.').next().unwrap().into()))
    }

    #[test]
    fn a_tree_is_read_or_refused_as_a_whole() {
        for good in [json!("12:30"), json!(7), json!({ "text": "x", "color": "accent", "bold": true }), json!({ "row": [] }), json!({ "column": {} }), json!({ "text": "x", "click": { "run": "tab.show", "tab": 3 } })] {
            assert!(shown("a.b", "bar", good.clone()).is_ok(), "{good}");
        }
        let mut deep = json!("x");
        (0..DEEPEST + 1).for_each(|_| deep = json!({ "row": [deep] }));
        for (bad, why) in [
            (json!({ "text": "x", "colour": "red" }), "colour"),
            (json!({ "text": "x", "color": "red" }), "accent"),
            (json!({ "text": "x", "color": "#ééé" }), "Unknown color"),
            (json!({ "text": "x", "row": [] }), "exactly one of"),
            (json!({ "text": "x", "click": {} }), "run"),
            (json!(null), "is not text"),
            (deep, "16 levels"),
            (vec!["x"; 5].into(), "is not text"),
            (json!({ "row": vec!["x"; MOST_PIECES] }), "over the limit"),
        ] {
            let said = shown("a.b", "bar", bad.clone()).unwrap_err();
            assert!(said.contains(why), "{said}");
        }
        assert!(shown("a.b", "top", json!("x")).is_err());
        assert_eq!(shown("a.b", "bar", json!("a\u{1b}[31m\nb")).unwrap().told().0, "a [31m b");
    }

    #[test]
    fn the_same_again_changes_nothing_and_clicks_keep_their_place() {
        let mut views = Views::default();
        let row = |first: &str| json!({ "row": [first, { "text": "one", "click": "tab.new" }, { "column": [{ "text": "two", "click": { "run": "tab.show", "tab": 2 } }] }] });
        assert!(views.show(shown("a.b", "left", row("x")).unwrap()));
        assert!(!views.show(shown("a.b", "left", row("x")).unwrap()));
        assert!(views.show(shown("a.b", "left", row("y")).unwrap()));
        assert!(views.show(shown("a.a", "status_end", json!("z")).unwrap()));
        assert_eq!((views.shown.len(), views.sides(1), views.at(Place::Left, 1).next().unwrap().number), (2, [200.0, 0.0], 1));
        let (_, action) = views.action(1, 1).unwrap();
        assert_eq!((action.command.as_str(), &action.arguments["tab"]), ("tab.show", &json!(2)));
        assert!(views.action(1, 2).is_none() && views.action(2, 0).is_none() && views.action(9, 0).is_none());
        assert_eq!(views.shown[1].told(), ("y one two".into(), vec![(0, "one".into()), (1, "two".into())]));
        assert!(!views.hide(|s| is_of(&s.id, "ab")) && views.hide(|s| is_of(&s.id, "a")));
    }

    #[test]
    fn a_long_panel_scrolls_and_its_parts_can_be_clicked() {
        let rows: Vec<_> = (0..50).map(|n| json!({ "text": format!("row {n}"), "length": 20, "click": { "run": "tab.show", "tab": n } })).collect();
        let panel = Shown { number: 4, ..shown("a.b", "left", json!({ "column": rows })).unwrap() };
        let colors = Theme::built_in().chrome;
        let at = |offset, y| {
            let mut out = Painted::default();
            paint(&panel.panel(&colors, None, offset, true), Rect { x: 0, y: 0, width: 200, height: 100 }, colors.base, 1.0, &mut Text::new(TextOptions::default(), 2048), &mut out);
            (out.at(20, y).copied(), out.offsets)
        };
        assert_eq!(at(0.0, 30), (Some(Area::Piece(4, 1)), vec![0.0]));
        assert_eq!(at(400.0, 30), (Some(Area::Piece(4, 21)), vec![400.0]));
        assert_eq!(at(9000.0, 99), (Some(Area::Piece(4, 49)), vec![900.0]));
    }
}
