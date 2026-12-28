//! What the settings come to: their values as the types the app uses.

use crate::system;
use crate::choice::words;
use crate::clipboard::reading::Leave;
use crate::commands::Handler;
use crate::marks;
use crate::opening;
use crate::wishes::Allowed;
use ori_config::Settings;
use ori_core::{Registry, Right};
use ori_mux::Side;
use ori_render::ori_font::Range;
use ori_render::text::TextOptions;
use ori_vt::terminal::{CursorShape, UsualCursor};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// What the whole app goes by.
#[derive(Debug, Clone, PartialEq)]
pub struct Now {
    pub text: TextOptions,
    pub text_size: f32,
    pub style: Style,
    /// What lies behind the panes.
    pub paper: Option<crate::backdrop::Paper>,
    pub effects: crate::effects::Wanted,
    /// Columns and rows of a new window.
    pub opening: (u16, u16),
    /// How a new window comes up, unless it had a look before.
    pub start: crate::window::Start,
    /// Where the first one does. Nothing if what is written there is no place.
    pub place: Option<crate::window::Spot>,
    /// Whether a new one looks like the one that closed last instead.
    pub remember: bool,
    /// The width and height of a floating pane, in percent of its tab.
    pub float: (u16, u16),
    /// What the panes of a tab keep to when one comes or goes.
    pub standing: crate::layouts::Standing,
    pub dropdown: crate::dropdown::Wanted,
    pub preview: bool,
    /// Whether tabs show how far programs are.
    pub progress: bool,
    pub numbers: Numbers,
    pub tear_off: bool,
    /// Whether a new tab joins the group of the current one.
    pub new_in_group: bool,
    pub ask: Ask,
    pub restore: Restore,
    pub new_start: NewStart,
    /// Whether the system opens files and links of a terminal with the app.
    pub default_terminal: bool,
    pub outlive: bool,
    /// Whether each program has a group of its own.
    pub own_scope: bool,
    /// Whether new shells run in the console of the system where the app has a newer one.
    pub systems_console: bool,
    pub on_close: OnClose,
    pub stays: Stays,
    pub updates: crate::updates::Wish,
    /// How other machines are reached: the program and its first arguments.
    pub ssh: Vec<String>,
    pub ask_paste: bool,
    /// What programs may do to the window.
    pub window_changes: Allowed,
    /// What programs may do with the clipboard.
    pub may_read: Leave,
    pub may_write: Leave,
    pub files: crate::transfer::rules::Rules,
    pub keypad: Keypad,
    pub option: crate::keys::OptionKeys,
    pub ctrl_alt_is_altgr: bool,
    pub private: crate::keys::Private,
    pub keep_closed: std::time::Duration,
    pub follows: Follows,
    /// Lines for each notch of the wheel.
    pub notch: f64,
    /// Whether a click moves the cursor of a line being typed.
    pub click: bool,
    /// The commands in the menu of a pane.
    pub menu: Vec<String>,
    /// Whether what the pointer selects goes to the clipboard.
    pub select_copies: bool,
    /// The signs that belong to a word.
    pub word_signs: std::sync::Arc<str>,
    /// Whether the pane that the pointer goes into gets the keyboard.
    pub keyboard_follows: bool,
    /// Whether text follows the fingers on a touch pad.
    pub smooth: bool,
    /// What moves on by itself.
    pub motion: Motion,
    /// Whether the pointer is out of sight while the person types.
    pub pointer_hides: bool,
    pub cursor: UsualCursor,
    pub cursor_hollow: bool,
    /// Whether a search tells capital letters from small ones.
    pub case: crate::find::Case,
    pub links: opening::Rules,
    pub announce: marks::Announce,
    pub bell: Bell,
    /// Instead of the desktop's, if it is to be a file.
    pub bell_file: Option<std::path::PathBuf>,
    /// Whether the pane that rings lights up.
    pub bell_flash: bool,
    pub notices: crate::notices::When,
    pub profile: Option<String>,
    /// The colours of the tabs of each profile that has one, and of those without a profile.
    pub tab_colors: crate::theme::ProfileColors,
    /// How the titles of their tabs are put together, in the same way.
    pub tab_formats: crate::titles::ProfileFormats,
    /// The plugins that run, and what each may do.
    pub plugins: BTreeMap<String, BTreeSet<Right>>,
    /// Those of ours that are written in Lua.
    pub features: Vec<String>,
}

/// How a window lays out what is in its panes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// Logical pixels.
    pub padding: f64,
    /// Whether what is left over beside the text is shared out to all sides.
    pub centered: bool,
    pub line_height: f32,
    /// How much closer to their ground panes without the focus are, of 255.
    pub fade: u8,
    /// How large everything around the panes is; 1 is as designed.
    pub interface: f64,
    pub frame: Edge,
    /// Whose look and order its buttons have.
    pub buttons: Whose,
    pub status: bool,
    pub bar: Bar,
    pub full: Full,
    /// Where the tabs are, and how wide a list of them is.
    pub side: Side,
    pub list: f64,
    /// The least contrast of text.
    pub contrast: f64,
    /// How long the cursor shows and is gone while it blinks.
    pub blink: std::time::Duration,
    /// Whether it goes on blinking however long nobody does anything.
    pub blinks_on: bool,
    /// How thick it is in logical pixels, unless 0.
    pub cursor_thickness: f64,
    /// Whether panes have a mark to be pulled by.
    pub grips: bool,
    /// When they have a scrollbar, and how wide that is in logical pixels.
    pub scrollbar: crate::scrollbar::Shows,
    pub scrollbar_width: f64,
    /// How much the ground of panes covers of what is behind the window, of 255.
    pub opacity: u8,
    /// Whether that goes for grounds that programs colour as well.
    pub through: bool,
    /// Whether the desktop blurs that.
    pub blur: bool,
}

words! {
    /// The cursor while no program chooses one.
    pub enum Shape {
        Block = "block",
        Bar = "bar",
        Underline = "underline",
    }
}

impl From<Shape> for CursorShape {
    fn from(shape: Shape) -> Self {
        match shape {
            Shape::Block => Self::Block,
            Shape::Bar => Self::Bar,
            Shape::Underline => Self::Underline,
        }
    }
}

words! {
    /// Whether that one blinks.
    pub enum Blinks {
        Program = "program",
        Always = "always",
        Never = "never",
    }
}

words! {
    /// Which colour bold text has that a program gives one of the first eight.
    pub enum Bold {
        Same = "same",
        Bright = "bright",
    }
}

words! {
    /// How many columns there are for letters that Unicode leaves the width of open.
    pub enum Columns {
        One = "one",
        Two = "two",
    }
}

words! {
    /// What goes on by itself when the hand has done its part.
    pub enum Motion {
        Nothing = "nothing",
        Wheel = "wheel",
        Everything = "everything",
    }
}

words! {
    /// Whose sound the bell has.
    pub enum Bell {
        None = "none",
        Desktop = "desktop",
        File = "file",
    }
}

words! {
    /// What the number pad sends to programs that ask for its codes.
    pub enum Keypad {
        Characters = "characters",
        Application = "application",
    }
}

words! {
    /// Who gives a window its edge and its buttons.
    pub enum Edge {
        Ours = "ours",
        System = "system",
        None = "none",
    }
}

words! {
    /// Whose the buttons of a window are.
    pub enum Whose {
        System = "system",
        Ours = "ours",
    }
}

words! {
    /// Whether closing asks first.
    pub enum Ask {
        Running = "running",
        Always = "always",
        Never = "never",
    }
}

words! {
    /// Which panes stay when their program has ended.
    pub enum Stays {
        Failed = "failed",
        Always = "always",
        Never = "never",
    }
}

words! {
    /// What becomes of programs whose window is closed.
    pub enum OnClose {
        End = "end",
        Leave = "leave",
    }
}

words! {
    /// Where the terminal of a new start opens while the app runs already.
    pub enum NewStart {
        Window = "window",
        Tab = "tab",
    }
}

words! {
    /// What comes back at a start.
    pub enum Restore {
        Layout = "layout",
        Text = "text",
        Nothing = "nothing",
    }
}

/// A list of tabs is no narrower and no wider, before the screen's scale.
pub const LEAST_LIST: f64 = 80.0;
pub const MOST_LIST: f64 = 600.0;

words! {
    /// A side as it stands in the file.
    pub enum At {
        Top = "top",
        Bottom = "bottom",
        Left = "left",
        Right = "right",
    }
}

words! {
    /// Which half of a theme counts.
    pub enum Half {
        System = "system",
        Dark = "dark",
        Light = "light",
    }
}

words! {
    /// Where something new starts.
    pub enum Where {
        Here = "here",
        Start = "start",
    }
}

impl From<At> for Side {
    fn from(at: At) -> Self {
        match at {
            At::Top => Self::Top,
            At::Bottom => Self::Bottom,
            At::Left => Self::Left,
            At::Right => Self::Right,
        }
    }
}

impl Style {
    /// Whether a window has a bar at its top, for its buttons and its name if the tabs
    /// are elsewhere.
    pub fn title(&self) -> bool {
        !system::OWN_FRAME || self.side == Side::Top && self.bar == Bar::Always || self.side != Side::Top && self.frame == Edge::Ours && self.bar != Bar::Never
    }
}

words! {
    /// What the bars do in full screen.
    pub enum Full {
        Same = "same",
        Hidden = "hidden",
        Edge = "edge",
    }
}

words! {
    /// When the tabs show.
    pub enum Bar {
        Always = "always",
        Several = "several",
        Never = "never",
    }
}

words! {
    /// When tabs show the digits of the keys that lead to them.
    pub enum Numbers {
        Never = "never",
        Always = "always",
    }
}

/// What a new pane may start beside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Follows {
    pub tab: bool,
    pub split: bool,
    pub window: bool,
}

/// What a pane goes by, which may differ between profiles.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub scrollback: usize,
    pub command: Vec<String>,
    pub directory: Option<PathBuf>,
    pub environment: BTreeMap<String, String>,
    /// Whether its shell is asked to mark its prompts.
    pub marks: bool,
    /// The machine all this is on, unless it is this one.
    pub host: Option<String>,
}

/// A setting's value as the type it is used as. The registry has checked it, so
/// failing here would be a mistake in the declaration, which a test looks for.
pub fn value<T: for<'a> Deserialize<'a>>(registry: &Registry<Handler>, file: &Settings, id: &str, profile: Option<&str>) -> T {
    let setting = registry.setting(id).expect("the app reads only settings it declares");
    T::deserialize(file.get(setting, profile)).expect("the kind of a setting fits the type it is read as")
}

pub fn feature(name: &str) -> Option<[u8; 4]> {
    <[u8; 4]>::try_from(name.as_bytes()).ok().filter(|n| n.iter().all(u8::is_ascii_alphanumeric))
}

/// The most ranges of characters that have a font of their own.
pub const MOST_RANGES: usize = 256;

/// The characters that an entry for them names: `U+E0A0-U+E0D4`, `U+2665`, a character itself,
/// or several of these with commas.
pub fn characters(entry: &str) -> Option<Vec<(char, char)>> {
    fn one(text: &str) -> Option<char> {
        let mut letters = text.chars();
        match (letters.next(), letters.next()) {
            (Some(letter), None) => Some(letter),
            _ => {
                let digits = text.strip_prefix("U+").or_else(|| text.strip_prefix("u+"))?;
                let plain = (1..=6).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_hexdigit());
                u32::from_str_radix(digits, 16).ok().filter(|_| plain).and_then(char::from_u32)
            }
        }
    }
    // Both signs may be meant themselves.
    if let Some(letter) = one(entry) {
        return Some(vec![(letter, letter)]);
    }
    let part = |text: &str| {
        let (from, to) = text.split_once('-').map_or((text, text), |(from, to)| (from.trim(), to.trim()));
        Some((one(from)?, one(to)?)).filter(|(from, to)| from <= to)
    };
    entry.split(',').map(|text| part(text.trim())).collect()
}

/// As so many of 255.
fn percent(value: f64) -> u8 {
    (value * 2.55).round() as u8
}

pub fn resolve(registry: &Registry<Handler>, file: &Settings) -> Now {
    fn get<T: for<'a> Deserialize<'a>>(registry: &Registry<Handler>, file: &Settings, id: &str) -> T {
        value(registry, file, id, None)
    }
    let mut text = TextOptions::default();
    let mut families: Vec<String> = get(registry, file, "text.family");
    // What the app comes with is the last resort in any case.
    families.append(&mut text.font.families);
    let features: BTreeMap<String, u32> = get(registry, file, "text.features");
    text.font.families = families;
    let mut families: Vec<String> = get(registry, file, "window.interface_font");
    families.append(&mut text.interface.families);
    text.interface.families = families;
    text.font.weight = get(registry, file, "text.weight");
    text.font.bold_weight = get(registry, file, "text.bold_weight");
    text.font.bold.families = get(registry, file, "text.bold_family");
    text.font.slanted.families = get(registry, file, "text.italic_family");
    text.font.slants = get(registry, file, "text.italic");
    text.letter_spacing = get(registry, file, "text.letter_spacing");
    text.underline = get(registry, file, "text.underline_thickness");
    // Many fonts make up a joined sign from pieces, one for each column, which come apart with
    // more room. Arabic is joined by other features and stays whole.
    text.font.ligatures = get::<bool>(registry, file, "text.ligatures") && text.letter_spacing <= 1.0;
    text.font.features = features.iter().filter_map(|(name, value)| Some((feature(name)?, *value))).collect();
    let ranges: BTreeMap<String, String> = get(registry, file, "text.ranges");
    let named = ranges.iter().filter(|(_, family)| !family.trim().is_empty());
    let named = named.flat_map(|(entry, family)| characters(entry).unwrap_or_default().into_iter().map(move |(from, to)| Range { from, to, family: family.trim().into() }));
    text.font.ranges = named.take(MOST_RANGES).collect();
    let profile: String = get(registry, file, "app.profile");
    let here = |id| get::<Where>(registry, file, id) == Where::Here;
    Now {
        text,
        text_size: get(registry, file, "text.size"),
        style: Style {
            padding: get(registry, file, "window.padding"),
            centered: get(registry, file, "text.centered"),
            line_height: get(registry, file, "text.line_height"),
            fade: (get::<f64>(registry, file, "panes.fade") / 100.0 * 255.0).round() as u8,
            interface: get::<f64>(registry, file, "window.interface_size") / 100.0,
            frame: get(registry, file, "window.frame"),
            buttons: get(registry, file, "window.buttons"),
            status: get(registry, file, "window.status_bar"),
            bar: get(registry, file, "tabs.bar"),
            full: get(registry, file, "window.full_screen_bars"),
            side: get::<At>(registry, file, "tabs.side").into(),
            list: get(registry, file, "tabs.width"),
            contrast: get(registry, file, "colors.contrast"),
            blink: std::time::Duration::from_millis(get(registry, file, "cursor.blink_time")),
            blinks_on: matches!(get(registry, file, "cursor.blink"), Blinks::Always),
            cursor_thickness: get(registry, file, "cursor.thickness"),
            grips: get(registry, file, "panes.grips"),
            scrollbar: get(registry, file, "panes.scrollbar"),
            scrollbar_width: get(registry, file, "panes.scrollbar_width"),
            opacity: percent(get(registry, file, "window.opacity")),
            through: get(registry, file, "window.opacity_colors"),
            blur: get(registry, file, "window.blur"),
        },
        paper: get::<Option<String>>(registry, file, "window.picture").filter(|p| !p.is_empty()).map(|path| crate::backdrop::Paper {
            file: super::expanded(&path),
            fit: get(registry, file, "window.picture_fit"),
            dim: percent(get(registry, file, "window.picture_dim")),
        }),
        effects: crate::effects::Wanted {
            files: get::<Vec<String>>(registry, file, "window.effects").iter().map(|path| super::expanded(path)).collect(),
            moves: get(registry, file, "window.effects_move"),
        },
        follows: Follows { tab: here("shell.new_tab"), split: here("shell.new_split"), window: here("shell.new_window") },
        opening: (get(registry, file, "window.columns"), get(registry, file, "window.rows")),
        start: get(registry, file, "window.start"),
        place: crate::window::Spot::read(&get::<String>(registry, file, "window.place")),
        remember: get(registry, file, "window.remember"),
        float: (get(registry, file, "panes.float_width"), get(registry, file, "panes.float_height")),
        standing: get(registry, file, "panes.arrangement"),
        dropdown: crate::dropdown::Wanted {
            key: get(registry, file, "dropdown.key"),
            screen: get(registry, file, "dropdown.screen"),
            edge: get(registry, file, "dropdown.edge"),
            size: (get(registry, file, "dropdown.width"), get(registry, file, "dropdown.height")),
            leaves: get(registry, file, "dropdown.leaves"),
        },
        preview: get(registry, file, "tabs.preview"),
        progress: get(registry, file, "tabs.progress"),
        numbers: get(registry, file, "tabs.numbers"),
        tear_off: get(registry, file, "tabs.tear_off"),
        new_in_group: get(registry, file, "tabs.new_tab_in_group"),
        ask: get(registry, file, "app.ask_before_closing"),
        restore: get(registry, file, "app.restore"),
        new_start: get(registry, file, "app.new_start"),
        default_terminal: get(registry, file, "app.default_terminal"),
        outlive: get(registry, file, "app.outlive"),
        own_scope: get(registry, file, "shell.own_scope"),
        systems_console: cfg!(windows) && get::<system::Console>(registry, file, "shell.console") == system::Console::System,
        ssh: get(registry, file, "app.ssh"),
        on_close: get(registry, file, "app.on_close"),
        stays: get(registry, file, "panes.ended"),
        updates: get(registry, file, crate::updates::SETTING),
        keypad: get(registry, file, "input.keypad"),
        option: get(registry, file, "input.option"),
        ctrl_alt_is_altgr: get(registry, file, "input.ctrl_alt_is_altgr"),
        private: get(registry, file, "input.secure"),
        window_changes: get(registry, file, "window.control"),
        ask_paste: get(registry, file, "app.ask_before_pasting"),
        may_read: get(registry, file, "clipboard.read"),
        may_write: get(registry, file, "clipboard.write"),
        files: crate::transfer::rules::Rules {
            folder: get::<Option<String>>(registry, file, "transfer.folder").filter(|p| !p.is_empty()).map(|path| super::expanded(&path)),
            receive: get(registry, file, "transfer.receive"),
            send: get(registry, file, "transfer.send"),
            same: get(registry, file, "transfer.same_name"),
        },
        keep_closed: std::time::Duration::from_secs(get(registry, file, "tabs.keep_closed")),
        notch: get(registry, file, "mouse.scroll_lines"),
        click: get(registry, file, "mouse.click"),
        menu: get(registry, file, "mouse.menu"),
        select_copies: get(registry, file, "mouse.select_copies"),
        word_signs: get::<String>(registry, file, "mouse.word_signs").into(),
        keyboard_follows: get(registry, file, "mouse.focus"),
        smooth: get(registry, file, "mouse.smooth"),
        motion: get(registry, file, "mouse.motion"),
        pointer_hides: get(registry, file, "mouse.hide_while_typing"),
        cursor: UsualCursor {
            shape: get::<Shape>(registry, file, "cursor.shape").into(),
            blinks: match get(registry, file, "cursor.blink") {
                Blinks::Program => None,
                Blinks::Always => Some(true),
                Blinks::Never => Some(false),
            },
        },
        cursor_hollow: get(registry, file, "cursor.hollow"),
        case: get(registry, file, "find.case"),
        notices: get(registry, file, "notices.show"),
        bell: get(registry, file, "bell.sound"),
        bell_file: get::<Option<String>>(registry, file, "bell.file").filter(|p| !p.is_empty()).map(|path| super::expanded(&path)),
        bell_flash: get(registry, file, "bell.flash"),
        announce: marks::Announce { on: get(registry, file, "commands.announce"), after: std::time::Duration::from_secs(get(registry, file, "commands.long")) },
        links: opening::Rules {
            click: get(registry, file, "links.click"),
            kinds: get(registry, file, "links.kinds"),
            files: get(registry, file, "links.files"),
            letters: get(registry, file, "pick.letters"),
            patterns: get(registry, file, "pick.patterns"),
            editor: get(registry, file, "links.editor"),
            opener: get(registry, file, "links.opener"),
        },
        profile: Some(profile).filter(|p| !p.is_empty()),
        tab_colors: std::iter::once(None).chain(file.profiles().map(Some)).filter_map(|name| {
            let color = |id| Some(value::<String>(registry, file, id, name)).filter(|c| c != "none");
            let colors = ori_mux::TabColors { stripe: color("tabs.color"), back: color("tabs.background"), text: color("tabs.text") };
            (colors != ori_mux::TabColors::default()).then(|| (name.map(String::from), colors))
        }).collect(),
        tab_formats: std::iter::once(None).chain(file.profiles().map(Some)).filter_map(|name| {
            let format = |id| ori_mux::title::Format::read(&value::<String>(registry, file, id, name));
            let formats = ori_mux::title::Formats { local: format("tabs.title"), remote: format("tabs.title_remote") };
            (!formats.is_empty()).then(|| (name.map(String::from), formats))
        }).collect(),
        plugins: get(registry, file, "plugins.enabled"),
        features: get(registry, file, "plugins.features"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_are_named_by_their_numbers_or_by_themselves() {
        let one = |c| Some(vec![(c, c)]);
        for (entry, wanted) in [
            ("U+E0A0-U+E0D4", Some(vec![('\u{e0a0}', '\u{e0d4}')])),
            ("u+e0a0 - U+e0d4,U+2665 , é", Some(vec![('\u{e0a0}', '\u{e0d4}'), ('♥', '♥'), ('é', 'é')])),
            ("가-힣", Some(vec![('가', '힣')])),
            ("U+10FFFF", one(char::MAX)),
            ("-", one('-')),
            (",", one(',')),
        ] {
            assert_eq!(characters(entry), wanted, "{entry}");
        }
        for entry in ["", "U+", "U+D800", "U+110000", "U+0000041", "U++41", "b-a", "ab", "a-", "a-b-c", "a,,b", "E0A0"] {
            assert_eq!(characters(entry), None, "{entry}");
        }
    }

    #[test]
    fn signs_are_not_joined_where_letters_have_more_room_than_the_font_gives_them() {
        let registry = crate::commands::registry();
        let of = |text: &str| {
            let now = resolve(&registry, &ori_config::read(text, &registry, &[]).unwrap().0);
            (now.text.letter_spacing, now.text.font.ligatures)
        };
        assert_eq!(of(""), (1.0, true));
        assert_eq!(of("[text]\nletter_spacing = 0.9\n"), (0.9, true));
        assert_eq!(of("[text]\nletter_spacing = 1.2\n"), (1.2, false));
        assert_eq!(of("[text]\nligatures = false\n"), (1.0, false));
    }

    #[test]
    fn a_share_in_percent_is_one_of_255() {
        let registry = crate::commands::registry();
        let of = |text: &str| resolve(&registry, &ori_config::read(text, &registry, &[]).unwrap().0);
        assert_eq!((of("").style.fade, of("").text.underline), (0, 1.0));
        assert_eq!(of("[panes]\nfade = 60\n").style.fade, 153);
        assert_eq!(of("[panes]\nfade = 1\n").style.fade, 3);
        assert_eq!(of("[text]\nunderline_thickness = 2.5\n").text.underline, 2.5);
    }

    #[test]
    fn tabs_have_the_colour_of_their_profile_or_the_one_for_all() {
        let registry = crate::commands::registry();
        let of = |text: &str| resolve(&registry, &ori_config::read(text, &registry, &[]).unwrap().0).tab_colors;
        assert!(of("").is_empty());
        let all = of("[tabs]\ncolor = 'blue'\n[profiles.work.tabs]\ncolor = 'red'\n[profiles.plain.tabs]\ncolor = 'none'\n[profiles.other.shell]\nmarks = false\n");
        let named = |name: Option<&str>| all.get(&name.map(String::from)).and_then(|c| c.stripe.as_deref());
        assert_eq!([named(None), named(Some("work")), named(Some("plain")), named(Some("other"))], [Some("blue"), Some("red"), None, Some("blue")]);
        let theme = crate::theme::Theme::built_in();
        for id in ["tabs.color", "tabs.background", "tabs.text"] {
            let ori_core::Kind::Choice { options } = &registry.setting(id).unwrap().kind else { panic!("{id} is a choice") };
            assert!(options.iter().filter(|o| *o != "none").all(|o| theme.of_tab(o).is_some()), "{id}");
            assert_eq!(options.len(), crate::theme::TAB_COLORS.len() + 1, "{id}");
        }
    }

    #[test]
    fn tabs_have_the_title_format_of_their_profile_or_the_one_for_all() {
        let registry = crate::commands::registry();
        let of = |text: &str| resolve(&registry, &ori_config::read(text, &registry, &[]).unwrap().0).tab_formats;
        assert!(of("").is_empty());
        let all = of("[tabs]\ntitle = '%d'\ntitle_remote = '%H'\n[profiles.work.tabs]\ntitle = '%n'\n[profiles.plain.tabs]\ntitle = ''\ntitle_remote = ''\n");
        let texts = |name: Option<&str>| all.get(&name.map(String::from)).map(|f| (f.local.text(), f.remote.text()));
        assert_eq!([texts(None), texts(Some("work")), texts(Some("plain"))], [Some(("%d", "%H")), Some(("%n", "%H")), None]);
    }

    #[test]
    fn a_profile_changes_one_colour_of_its_tabs_and_keeps_the_others() {
        let registry = crate::commands::registry();
        let of = |text: &str| resolve(&registry, &ori_config::read(text, &registry, &[]).unwrap().0).tab_colors;
        let all = of("[tabs]\nbackground = 'blue'\ntext = 'yellow'\n[profiles.work.tabs]\nbackground = 'red'\n[profiles.plain.tabs]\nbackground = 'none'\ntext = 'none'\n");
        let colors = |back: &str| ori_mux::TabColors { stripe: None, back: Some(back.into()), text: Some("yellow".into()) };
        assert_eq!(all.get(&None), Some(&colors("blue")));
        assert_eq!(all.get(&Some("work".into())), Some(&colors("red")));
        assert_eq!(all.get(&Some("plain".into())), None);
    }
}
