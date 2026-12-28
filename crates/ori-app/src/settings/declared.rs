//! What there is to set, as data, and the pages it is on.

use super::now::{Ask, At, Bar, Bell, Blinks, Bold, Columns, Edge, Full, Half, Keypad, LEAST_LIST, MOST_LIST, Motion, NewStart, Numbers, OnClose, Restore, Shape, Stays, Where, Whose};
use crate::clipboard::reading::Leave;
use crate::features;
use crate::find::Case;
use crate::manifest;
use crate::notices::When;
use crate::opening::Click;
use crate::outside;
use crate::system;
use crate::theme;
use crate::wishes::Allowed;
use ori_core::{Kind, Later, Meaning, Setting, SettingScope, System};
use serde_json::{Value, json};

/// The text sizes there are, in logical pixels.
pub const SIZES: std::ops::RangeInclusive<f32> = 5.0..=200.0;

/// A page of the settings, with the heading that it stands under at the side and
/// the headings on it. Settings name the ids, so that all that is read
/// can be worded anew. A heading may be there for plugins alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    pub id: &'static str,
    pub name: &'static str,
    pub under: &'static str,
    pub groups: &'static [(&'static str, &'static str)],
}

/// In the order they are listed. A page that is not here is a plugin's, and follows.
pub const PAGES: &[Page] = &[
    page("colors", "Colors", "Appearance", &[("scheme", "Scheme"), ("reading", "Readability")]),
    page("text", "Text", "Appearance", &[("font", "Font"), ("letters", "Style"), ("cursor", "Cursor")]),
    page("background", "Background", "Appearance", &[("opacity", "Opacity"), ("picture", "Image"), ("effects", "Shaders")]),
    page("window", "Window", "Appearance", &[("frame", "Interface"), ("opening", "Starting size"), ("dropdown", "Quick terminal"), ("status", "Status bar")]),
    page("tabs", "Tabs & panes", "Appearance", &[("bar", "Tab bar"), ("panes", "Panes"), ("floating", "Floating panes")]),
    page("shell", "Shell", "Behavior", &[("program", "Setup"), ("places", "Starting folder"), ("profiles", "Profiles"), ("machines", "Remote hosts")]),
    page("start", "Startup", "Behavior", &[("start", "Restore & recovery"), ("close", "Closing"), ("updates", "Updates")]),
    page("scrolling", "Scrolling", "Behavior", &[("history", "Scrollback"), ("wheel", "Mouse & touchpad"), ("scrollbar", "Scrollbar"), ("search", "Search")]),
    page("bell", "Alerts", "Behavior", &[("bell", "Bell"), ("notifications", "Desktop")]),
    page("keys", "Shortcuts", "Input", &[("defaults", "Defaults"), ("more", "Advanced"), ("own", "Actions")]),
    page("mouse", "Mouse", "Input", &[("pointer", "Pointer"), ("right-button", "Right click")]),
    page("copying", "Clipboard", "Input", &[("copy", "Selection"), ("paste", "Paste")]),
    page("links", "Links", "Input", &[("links", "General"), ("openers", "Open with"), ("picking", "Jump labels")]),
    page("permissions", "Permissions", "Security", &[("clipboard", "Clipboard"), ("files", "File transfer"), ("outside", "External control")]),
    page("plugins", "Plugins", "Security", &[("plugins", "Installed")]),
];

const fn page(id: &'static str, name: &'static str, under: &'static str, groups: &'static [(&'static str, &'static str)]) -> Page {
    Page { id, name, under, groups }
}

/// A setting on a page, which all that there is more to say of it is added to.
struct Row(Setting);

impl Row {
    fn unit(mut self, unit: &str) -> Self {
        self.0.unit = unit.into();
        self
    }

    /// The name of each choice, and what it does.
    fn means(mut self, options: &[(&str, &str, &str)]) -> Self {
        self.0.options = options.iter().map(|(word, title, help)| Meaning { word: (*word).into(), title: (*title).into(), help: (*help).into(), docs: String::new(), earlier: None }).collect();
        self
    }

    /// What it is for and what its choices do at length, which the settings screen leaves out.
    /// `{app}` stands for what is typed to run the app.
    fn docs(mut self, docs: &str, options: &[(&str, &str)]) -> Self {
        let named = |text: &str| text.replace("{app}", "ori-term");
        self.0.docs = named(docs);
        for (word, docs) in options {
            self.0.options.iter_mut().find(|o| o.word == *word).expect("a choice it has").docs = named(docs);
        }
        self
    }

    /// The systems on which it does something, if not on all.
    fn on(mut self, systems: &[System]) -> Self {
        self.0.systems = systems.into();
        self
    }

    /// What has to be new to go by it, if nothing that is open does.
    fn later(mut self, what: Later) -> Self {
        self.0.later = Some(what);
        self
    }

    fn also(mut self, words: &str) -> Self {
        self.0.also = words.into();
        self
    }

    /// It is given to the person's programs, or typed by a key, maybe where a password is asked for.
    fn secret(mut self) -> Self {
        self.0.secret = true;
        self
    }

    /// The word that one of its choices had before.
    fn earlier(mut self, word: &str, earlier: &str) -> Self {
        self.0.options.iter_mut().find(|o| o.word == word).expect("a choice it has").earlier = Some(earlier.into());
        self
    }
}

/// Those that differ between profiles are said to.
fn row(id: &str, title: &str, help: &str, kind: Kind, default: Value) -> Row {
    Row(Setting { id: id.into(), title: title.into(), help: help.into(), docs: String::new(), page: String::new(), scope: SettingScope::Global, kind, default, unit: String::new(), options: Vec::new(), also: String::new(), systems: Vec::new(), later: None, secret: false })
}

fn own(id: &str, title: &str, help: &str, kind: Kind, default: Value) -> Row {
    let mut row = row(id, title, help, kind, default);
    row.0.scope = SettingScope::Profile;
    row
}

/// One of the colours that tabs have by name.
fn of_tabs(id: &str, title: &str) -> Row {
    let named = [("none", "None", ""), ("red", "Red", ""), ("yellow", "Yellow", ""), ("green", "Green", ""), ("cyan", "Cyan", ""), ("blue", "Blue", ""), ("magenta", "Magenta", "")];
    own(id, title, "", choice(&named.map(|n| n.0)), json!("none")).means(&named)
}

fn number(min: f64, max: f64) -> Kind {
    Kind::Number { min, max }
}

fn whole(min: i64, max: i64) -> Kind {
    Kind::Integer { min, max }
}

fn map(of: Kind) -> Kind {
    Kind::Map { of: Box::new(of) }
}

fn choice(of: &[&str]) -> Kind {
    Kind::Choice { options: of.iter().map(|o| o.to_string()).collect() }
}

pub fn declared() -> Vec<Setting> {
    let on = |page: &'static str| move |(group, rows): (&'static str, Vec<Row>)| rows.into_iter().map(move |Row(s)| Setting { page: format!("{page}/{group}"), ..s });
    let pages = [
        ("colors", colors()),
        ("text", text()),
        ("background", background()),
        ("window", window()),
        ("tabs", tabs()),
        ("shell", shell()),
        ("start", start()),
        ("scrolling", scrolling()),
        ("bell", bell()),
        ("keys", keys()),
        ("mouse", mouse()),
        ("copying", copying()),
        ("links", links()),
        ("permissions", permissions()),
        ("plugins", plugins()),
    ];
    pages.into_iter().flat_map(|(page, groups)| groups.into_iter().flat_map(on(page))).collect()
}

/// The groups of a page, by their ids.
type Groups = Vec<(&'static str, Vec<Row>)>;

fn colors() -> Groups {
    vec![
        ("scheme", vec![
            own("colors.scheme", "Main", "", Kind::Text, json!(theme::BUILT_IN_NAME)).also("theme color palette dark").docs("Sets the color scheme for dark mode. Light mode uses `colors.light_scheme`. If that setting is empty, light mode picks the light version of this color scheme if one exists. Otherwise it uses this color scheme. Clicking opens a list with a preview. Put color scheme files in the `themes` folder next to the settings file to add more.", &[]),
            row("colors.mode", "Appearance", "", choice(Half::WORDS), json!("system")).also("theme color day night appearance follow desktop").means(&[
                ("system", "System", ""),
                ("dark", "Dark", ""),
                ("light", "Light", ""),
            ]).docs("Sets which of your two color schemes is used: the main one (usually dark) or the one for light mode.", &[("system", "Switches with the desktop; uses dark if the desktop does not specify."), ("dark", "Always uses the main color scheme."), ("light", "Always uses the light color scheme.")]),
            own("colors.light_scheme", "Light", "Uses the main scheme's light version when empty", Kind::Text.optional(), Value::Null).also("theme color day").docs("Used in light mode. When empty, uses the light version of the main color scheme if available, or keeps the main one.", &[]),
        ]),
        ("reading", vec![
            row("colors.contrast", "Minimum contrast", "1 for no change, 21 for black and white only", number(1.0, 21.0), json!(1)).unit(": 1").also("color readable accessibility wcag minimum least").docs("Strengthens faint text against its background. 1 changes nothing, 4.5 is readable for most people, and 21 allows only black and white.", &[]),
            row("colors.bold", "Bold text brightness", "Affects only the eight basic colors, such as red and blue", choice(Bold::WORDS), json!("same")).also("color intense brighten bright ansi palette").means(&[("same", "Normal", ""), ("bright", "Bright", "")]).docs("Older programs expect bold text to look brighter. When set to Bright, bold text in one of the eight basic colors uses its bright version from the color scheme and stays bold. All other colors and text without a color stay as they are.", &[("same", "Bold text keeps the exact color a program sets and is only drawn thicker. This is the default."), ("bright", "Bold text in one of the eight basic colors uses the lighter version of that color and stays bold.")]),
            row("colors.bold_text", "Bold text color", "Leave empty to use the regular text color", Kind::Color.optional(), Value::Null).also("color intense bright foreground").docs("Sets the color for bold text with no color of its own. Bold text colored by a program is not changed. Applies to every color scheme, including light ones. A bold color set by a program for its pane takes priority. Empty by default, so bold text uses the regular text color.", &[]),
            row("text.highlights", "Word coloring", "Example: `errors = { pattern = 'error', text = \"red\" }`", map(Kind::Any), json!({})).also("color highlight triggers regex output rules").docs("Sets rules to color matching text in any program's output. Each rule has a name you pick, a regular expression in `pattern`, and one or both colors: `back` for the background and `text` for the letters. Both take a name from the color scheme, such as `red` or `bright red`, or a hex code such as `#1e2030`. Lowercase patterns match capital letters too. Rules do not apply in full-screen programs. Example: `errors = { pattern = 'error', text = \"red\" }`.", &[]),
        ]),
    ]
}

fn text() -> Groups {
    let (least, most) = (*SIZES.start() as f64, *SIZES.end() as f64);
    vec![
        ("font", vec![
            row("text.family", "Family", "System fixed-width font when empty", Kind::Text.list(), json!([])).also("typeface face fallback nerd desktop").docs("Uses the first installed font in the list. The rest are fallbacks. Empty by default, using the system fixed-width font.", &[]),
            row("text.size", "Size", "", number(least, most), json!(15)).unit("px").also("zoom bigger larger").docs("In pixels at 100% display scaling; scales with the screen.", &[]),
            row("text.line_height", "Line spacing", "", number(0.5, 3.0), json!(1)).unit("×").also("spacing leading").docs("1 is the font's natural spacing; 1.2 adds 20%.", &[]),
            row("text.letter_spacing", "Letter spacing", "Ligatures stay off above 1×, even if turned on", number(0.5, 2.0), json!(1)).unit("×").also("spacing tracking width narrow wide tight cell column").docs("Scales the space per character from 0.5 to 2. At 1, it matches the font; 0.9 is 10% tighter and 1.2 is 20% wider. Letters keep their size and stay centered. Line and box characters still join. Higher values fit fewer columns in the same window. Above 1, ligatures are off even if Ligatures is on, so they don't split. Applies to panes only.", &[]),
            row("text.underline_thickness", "Underline thickness", "", number(0.5, 5.0), json!(1)).unit("×").also("thick thin line width links undercurl curly wavy").docs("Scales how thick underlines are: 1 matches the font; 2 is twice as thick. Affects links and single, double, wavy, dotted, and dashed underlines. Lines grow downward, not up into letters, and stop at the bottom of the row. Tails of letters like g and y still cross them. Small font sizes may leave only 2 or 3 pixels, less for double lines. Higher line spacing adds room. Box lines and crossed-out text do not change.", &[]),
        ]),
        ("letters", vec![
            row("text.weight", "Weight", "400 for regular, 300 for thinner", whole(1, 1000), json!(400)).also("thin thick light").docs("400 is normal, 300 light, 500 medium. Applies only if the font comes in that thickness.", &[]),
            row("text.bold_weight", "Bold weight", "", whole(1, 1000), json!(700)).also("thick").docs("700 is usual bold, 600 slightly thinner. Applies only if the font comes in that thickness.", &[]),
            row("text.bold_family", "Bold fonts", "Leave empty to use the main font's bold style.", Kind::Text.list(), json!([])).also("typeface face").docs("Panes use the first installed font in this list for bold text. If the list is empty or has no installed fonts, the main font's bold style is used. The bold weight setting still applies, even if that makes bold text no thicker than regular text.", &[]),
            row("text.italic", "Allow italics", "", Kind::Bool, json!(true)).also("slanted oblique cursive").docs("On by default. When off, text that programs print in italics appears upright with its colors unchanged, and the Italic fonts list is not used.", &[]),
            row("text.italic_family", "Italic fonts", "Leave empty to use the main font's italic style.", Kind::Text.list(), json!([])).also("typeface face slanted oblique cursive").docs("Panes use the first installed font in this list for italic and bold italic text. If the list is empty or has no installed fonts, the main font's italic style is used. In that case, if a bold font is set, bold italic text uses that font, slanted.", &[]),
            row("text.ranges", "Per-character fonts", "Write each entry like `U+E0A0-U+E0D4 = \"Hack\"`.", map(Kind::Text), json!({})).also("typeface face unicode code points symbols icons nerd powerline emoji chinese japanese korean cjk").docs("Draws chosen characters in another font, even if the main font has them. Pair characters before `=` with a font name after (`U+E0A0-U+E0D4 = \"Hack\"`). Use hex code points, hyphenated ranges, or single characters, comma-separated (`U+E0A0-U+E0D4, U+2665`), up to 256 parts total. If entries overlap, the narrower one wins. Characters the font lacks are drawn as usual; width in columns stays the same. Applies only to pane text, not the tab bar or status bar.", &[]),
            row("text.ligatures", "Ligatures", "Example: `->` drawn as a single arrow", Kind::Bool, json!(true)).docs("Joins characters such as `->` and `!=` into one shape if the font includes them.", &[]),
            row("text.features", "OpenType features", "Example: `ss01 = 1`", map(whole(0, 65_535)), json!({})).also("opentype stylistic zero").docs("Use a four-character code and number, such as `ss01 = 1` (on) or `ss01 = 0` (off). The font's maker lists the codes.", &[]),
            row("text.ambiguous_width", "Ambiguous width", "Use 2 only if programs do, or cursor and text misalign", choice(Columns::WORDS), json!("one")).also("ambiguous width unicode cjk east asian double").means(&[("one", "1 column", ""), ("two", "2 columns", "")]).docs("Characters like Greek and Cyrillic letters and symbols have no fixed Unicode width; old Chinese, Japanese, and Korean fonts drew them twice as wide. They take one column by default, or two. If programs count differently, the cursor and text will not line up.", &[("one", "Characters with no fixed Unicode width take one column, matching how most modern programs count them. This is the default."), ("two", "Characters with no fixed width take two columns, matching programs set up for languages that use wide characters.")]),
        ]),
        ("cursor", vec![
            row("cursor.shape", "Shape", "", choice(Shape::WORDS), json!("block")).also("caret style beam").means(&[("block", "Block", ""), ("bar", "Bar", ""), ("underline", "Underline", "")]).docs("Editors and some shells may change it temporarily while they run.", &[]),
            row("cursor.blink", "Blink", "", choice(Blinks::WORDS), json!("program")).also("caret flash blinking").means(&[
                ("program", "Follow program", ""),
                ("always", "On", ""),
                ("never", "Off", ""),
            ]).docs("Follow program: blinking pauses to save power after 15 idle seconds, until the next key or click. On: it never pauses in the active window.",&[("program", "Stays steady unless a program asks it to blink."), ("always", "Keeps blinking even when you are not typing, unless a program sets a steady cursor."), ("never", "Stays steady, even when a program asks it to blink.")]),
            row("cursor.blink_time", "Blink interval", "", whole(100, 5_000), json!(530)).unit("ms").also("caret speed rate").docs("Milliseconds it stays visible, then the same time hidden. 1000 is one second.", &[]),
            row("cursor.thickness", "Line thickness", "0 scales with font size", number(0.0, 50.0), json!(0)).unit("px").also("caret width").docs("Applies to vertical bar and underline, in pixels at 100% display scaling. At 0, it adjusts to the font size.", &[]),
            row("cursor.hollow", "Outline when inactive", "", Kind::Bool, json!(true)).also("caret unfocused hollow without keyboard").docs("Makes it clear which pane you are typing in.", &[]),
        ]),
    ]
}

fn background() -> Groups {
    vec![
        ("opacity", vec![
            row("window.opacity", "Level", "", whole(0, 100), json!(100)).unit("%").also("transparency transparent translucent alpha acrylic").docs("Sets empty pane background opacity from 0 to 100%; lower values show more of the desktop. Text, tabs, and the app's bars stay solid, and a program's background changes only when Program backgrounds is on. On X11, windows opened at 100% must be reopened for lower values to apply.", &[]),
            row("window.opacity_colors", "Program backgrounds", "Apply opacity to programs such as nvim and tmux", Kind::Bool, json!(false)).also("transparency transparent translucent alpha nvim vim tmux theme colors").docs("When on, backgrounds set by programs such as nvim's color scheme or tmux bars use the pane's opacity, while text, selection, search matches, and the cursor stay solid. It is off by default and has no effect at 100% opacity.", &[]),
            row("window.blur", "Blur", "Needs opacity <100%; macOS, Windows 11, KDE or some Wayland", Kind::Bool, json!(false)).also("transparency acrylic mica frosted").docs("Makes text easier to read. Works only below 100% opacity, on macOS, Windows 11, KDE and some other Wayland desktops.", &[]),
        ]),
        ("picture", vec![
            row("window.picture", "File", "", Kind::Path.optional(), Value::Null).also("background image wallpaper behind text").docs("Supports PNG, JPEG, BMP, and the first frame of a GIF. One image spans all panes and uses about 4 bytes of memory per window pixel.", &[]),
            row("window.picture_fit", "Fit", "", choice(crate::backdrop::Fit::WORDS), json!("cover")).also("background image stretch mode shape").means(&[
                ("cover", "Fill", ""),
                ("contain", "Fit", ""),
                ("stretch", "Stretch", ""),
                ("center", "Center", ""),
                ("tile", "Tile", ""),
            ]).earlier("center", "centre").docs("Sets how the background image fits the window when its size or shape does not match.", &[("cover", "Fills the window with no empty space; edges may be cut off."), ("contain", "Shows the whole image with nothing cut off; empty bands may appear at the sides."), ("stretch", "Fills the window with nothing cut off, but the image may look distorted."), ("center", "Shows the image at its original size without resizing."), ("tile", "Repeats the image at its original size side by side to fill the window.")]),
            row("window.picture_dim", "Fade", "Hides the image completely at 100%", whole(0, 100), json!(75)).unit("%").also("background image opacity").docs("Higher values blend the image into the background color, making text easier to read. 0% is full strength; 100% hides it.", &[]),
        ]),
        ("effects", vec![
            row("window.effects", "Files", "Paths to GLSL shaders for the window", Kind::Path.list(), json!([])).also("shader glsl crt custom gpu").docs("Use GLSL shader files in Shadertoy or Ghostty format. They are applied in order, each on top of the previous one. Shaders run on the GPU. Without a GPU, they run more slowly on the CPU if a graphics driver supports it. If not, the window shows without them.", &[]),
            row("window.effects_move", "Animation", "", choice(crate::effects::Move::WORDS), json!("changes")).also("shader animation battery moving pane").means(&[
                ("changes", "On change", ""),
                ("focused", "Active window", "Drains battery: draws nonstop while the window is in use"),
                ("always", "Always", "Highest battery drain: draws nonstop in inactive windows too"),
            ]).docs("Sets how often animated shaders are redrawn, which affects battery life and GPU use.", &[("changes", "Redraws on text or cursor changes, plus one second for cursor trails. Saves battery."), ("focused", "Redraws continuously while this window is in use. Uses GPU and battery."), ("always", "Redraws continuously, even in windows not in use. Uses the most battery.")]),
        ]),
    ]
}

fn window() -> Groups {
    vec![
        ("frame", vec![
            row("window.interface_font", "Interface font", "System font when empty", Kind::Text.list(), json!([])).also("ui typeface family tabs menus desktop").docs("For tabs, menus, bars, and the settings screen, not pane text. Uses the first installed font; others fill in. Empty by default: system font.", &[]),
            row("window.interface_size", "Scale", "", whole(80, 200), json!(100)).unit("%").also("ui scale zoom interface font bigger").docs("Makes tabs, menus, bars, and the settings screen smaller or larger, from 80% to 200%. Pane text has its own font size setting.", &[]),
            row("window.frame", "Title bar", "", choice(Edge::WORDS), json!("ours")).on(system::FRAME).also("decorations titlebar title bar border desktop").means(&[
                ("ours", "With tabs", ""),
                ("system", "System", ""),
                ("none", "None", "Cannot move or close the window with the mouse"),
            ]).docs("Linux and Windows only. Choose whether tabs and the title bar share one row, the system draws its usual title bar, or the window has none.", &[("ours", "Shows tabs and the window buttons in one bar, saving a row."), ("system", "Shows the usual system title bar above the tab bar."), ("none", "Shows no title bar or buttons, for window managers that move and close windows with keys.")]),
            row("window.buttons", "Title bar buttons", "", choice(Whose::WORDS), json!("system")).on(system::FRAME).also("close minimize maximize decorations style desktop").means(&[
                ("system", "System", ""),
                ("ours", "Plain", ""),
            ]).docs("Linux and Windows only. Choose whether the window's close, minimize, and maximize buttons match the system style or look plain. This has an effect only when tabs and the title bar share one row.", &[("system", "Matches the buttons and side of other windows, and their look on GNOME, KDE and Windows."), ("ours", "Uses simple line symbols, always on the right.")]),
            row("window.status_bar", "Status bar", "", Kind::Bool, json!(true)).also("statusline hide").docs("Shows the folder, pane size, and messages. When off, it still appears for errors, an active key mode, or a link under the pointer.", &[]),
            row("window.full_screen_bars", "Full-screen bars", "Applies only to the tab bar and status bar", choice(Full::WORDS), json!("same")).also("fullscreen zen hide autohide tab bar status bar hover").means(&[
                ("same", "Show", ""),
                ("hidden", "Hide", ""),
                ("edge", "Auto-hide", ""),
            ]).docs("Choose whether the tab bar and status bar stay visible in full screen. Even when hidden, the status bar appears when there is an error, a key mode is active, or the pointer is over a link.", &[("same", "The tab bar and status bar stay visible in full screen, just as in a normal window."), ("hidden", "The tab bar and status bar are hidden in full screen, giving panes all the space. Tab shortcuts still work."), ("edge", "Move the pointer to the screen edge where a bar sits to reveal it. The bar stays visible until the pointer leaves it.")]),
        ]),
        ("opening", vec![
            row("window.columns", "Width", "In characters", whole(20, 1000), json!(100)).later(Later::Windows).also("launch size width initial").docs("In characters, 20 to 1000. Open windows keep their size.", &[]),
            row("window.rows", "Height", "In lines", whole(5, 1000), json!(34)).later(Later::Windows).also("launch size height lines initial").docs("In lines, 5 to 1000. Open windows keep their size.", &[]),
            row("window.start", "New window state", "", choice(crate::window::Start::WORDS), json!("normal")).later(Later::Windows).also("launch maximize fullscreen initial size opening").means(&[
                ("normal", "Normal", ""),
                ("maximized", "Maximized", ""),
                ("full_screen", "Full screen", ""),
            ]).docs("Windows reopened with their tabs keep their previous state instead. The quick terminal does not use this setting.", &[]),
            row("window.place", "First window position", "Use `center` or x,y (`100,50`). Empty lets the desktop pick.", Kind::Text, json!("")).later(Later::Start).also("launch place location center monitor initial opening").docs("Use `center` or pixels from the left and top (`100,50`). Empty leaves it to the desktop. Only the first window uses this. The desktop places others. On Wayland it does nothing, as the desktop places windows. Positions outside all monitors are moved into view.", &[]),
            row("window.remember", "Remember last window", "", Kind::Bool, json!(false)).later(Later::Windows).also("launch restore last place maximized initial opening").docs("When on, new windows open with the size, state (maximized or full screen), and position of the last closed window. The other opening settings are not used. On Wayland, only size and state can be restored, not position.", &[]),
        ]),
        ("dropdown", vec![
            row("dropdown.key", "Shortcut", "Works in every program; written like `ctrl+alt+j`", Kind::Text.optional(), Value::Null).also("quake global hotkey summon dropdown show").docs("Shows and hides the quick terminal from any program while the app is running. Use a format like `ctrl+alt+j`. F12 alone cannot be used on Windows, which reserves it for debuggers. Run `{app} --dropdown --hidden` at login so the quick terminal is ready.", &[]),
            row("dropdown.edge", "Position", "On Wayland, works only in KDE", choice(crate::dropdown::Edge::WORDS), json!("top")).also("quake position dropdown side middle hang").means(&[("top", "Top", ""), ("bottom", "Bottom", ""), ("left", "Left", ""), ("right", "Right", ""), ("middle", "Center", "")]).docs("On Wayland, only KDE supports this; other desktops place the quick terminal themselves.", &[("middle", "Opens in the center of the monitor.")]),
            row("dropdown.width", "Width", "", whole(10, 100), json!(100)).unit("%").also("quake size dropdown").docs("Share of the monitor's width. Dragging to resize is remembered per monitor; changing this clears the saved size.", &[]),
            row("dropdown.height", "Height", "", whole(10, 100), json!(50)).unit("%").also("quake size dropdown").docs("50 covers half the monitor's height. Dragging to resize overrides this, as with width.", &[]),
            row("dropdown.screen", "Monitor", "`pointer`, `first`, or a monitor name", Kind::Text, json!("pointer")).also("quake monitor display dropdown").docs("Use `pointer` for the monitor with the mouse, `first` for the main one, or a monitor name such as `HDMI-A-1`.", &[]),
            row("dropdown.leaves", "Hide when inactive", "", Kind::Bool, json!(false)).also("quake autohide focus dropdown clicking another used").docs("When off, only the quick terminal shortcut hides it.", &[]),
        ]),
    ]
}

fn tabs() -> Groups {
    vec![
        ("bar", vec![
            row("tabs.side", "Position", "", choice(At::WORDS), json!("top")).also("vertical sidebar position").means(&[("top", "Top", ""), ("bottom", "Bottom", ""), ("left", "Left", ""), ("right", "Right", "")]).docs("On the left or right, tabs appear as a vertical list. Drag the divider to resize it.", &[]),
            row("tabs.bar", "Show", "", choice(Bar::WORDS), json!("always")).also("hide visibility hidden several").means(&[("always", "Always", ""), ("several", "Multiple tabs", ""), ("never", "Never", "")]).docs("When hidden, switch tabs with shortcuts or the command palette. Always shown on macOS, where the tab bar holds the window buttons.", &[("several", "Hides the tab bar while the window has a single tab.")]),
            row("tabs.width", "Width when vertical", "", whole(LEAST_LIST as i64, MOST_LIST as i64), json!(200)).unit("px").also("vertical sidebar list").docs("80 to 600 pixels at 100% display scaling. Applies only when the tab bar is on the left or right.", &[]),
            row("tabs.preview", "Hover preview", "", Kind::Bool, json!(true)).also("hover preview thumbnail picture").docs("Resting the pointer on another tab shows a small live preview of its panes.", &[]),
            own("tabs.title", "Tab title format", "Example: `%d : %n`.", Kind::Text, json!("")).also("name label placeholder folder program konsole profile").docs("Sets the title format for tabs on this computer. Use `%d` for the current folder, `%n` for the running program, `%w` for the program's title, and `%#` for the tab number. Run the Set tab title format action to see every placeholder. The default is empty, which keeps the usual tab titles. A renamed tab comes first, then a tab's own format, then this setting. Empty placeholders drop the punctuation and spaces around them. Each profile can set its own.", &[]),
            own("tabs.title_remote", "SSH title format", "Example: `(%u) %H` (empty uses Tab title format)", Kind::Text, json!("")).also("name label placeholder remote host user konsole profile").docs("Sets the title format while ssh runs in a tab, or while the shell reports a remote host. Use `%u` for the user, `%h` for the short host name, and `%H` for the full host name with its port. The default is empty, which uses Tab title format instead. Each profile can set its own. Warning: `%c` shows the command typed after the host address. Anyone who sees the screen can read passwords or keys in it.", &[]),
            of_tabs("tabs.color", "Default tab color").also("colour stripe profile tell apart").docs("Adds a colored stripe to each tab. Set this in a profile so its tabs are easy to find. Colors come from the color scheme and change with it. A color set by a program overrides this, and the Set tab color action overrides both. Changes apply to open tabs right away.", &[]),
            of_tabs("tabs.background", "Tab background color").also("colour fill bg profile tell apart").docs("Colors the whole tab, not just the stripe. The current tab shows the full color. Other tabs are fainter so the current one stands out. Colors come from the color scheme and update with it. Text and icons lighten or darken to stay readable. A color set for one tab takes priority. Changes apply to open tabs right away.", &[]),
            of_tabs("tabs.text", "Tab text color").also("colour title name foreground fg profile").docs("Colors the text on each tab. The color comes from the color scheme and updates with it. The text lightens or darkens to stay readable against the tab background. A color set for one tab takes priority. Changes apply to open tabs right away.", &[]),
            row("tabs.progress", "Progress", "", Kind::Bool, json!(true)).also("percent osc 9").docs("Shows reported progress beside the tab name, in percent or as three dots if a program does not say how much is left. Errors appear in the danger color. Programs that report nothing show nothing.", &[]),
            row("tabs.numbers", "Shortcut numbers", "", choice(Numbers::WORDS), json!("never")).also("digit index badge keys position").means(&[("never", "Never", ""), ("always", "Always", "")]).docs("Tabs 1 to 8 show their shortcut number; with nine or more, the last shows 9. Tabs in between have no shortcut. Narrow tabs show no number.", &[]),
            row("tabs.new_tab_in_group", "Inherit tab group", "", Kind::Bool, json!(false)).also("join current plus button").docs("When on, a new tab joins the current tab's tab group as its last tab. When off, it opens at the end of the tab bar, outside all tab groups. The same happens if the current tab is not in a tab group. You can still open tabs in a tab group from its header menu.", &[]),
            row("tabs.tear_off", "Drag to detach", "", Kind::Bool, json!(true)).also("detach drag window").docs("When off, dragging only reorders tabs.", &[]),
        ]),
        ("panes", vec![
            row("window.padding", "Padding", "", number(0.0, 100.0), json!(8)).unit("px").also("margin space border").docs("Space around the text, in pixels at 100% display scaling. The scrollbar sits in this space on the right.", &[]),
            row("text.centered", "Center pane text", "", Kind::Bool, json!(false)).also("centre middle balance margin gap leftover").docs("Panes rarely fit an exact number of characters and lines. Leftover space sits at the right and bottom. When on, it is shared evenly left and right, and top and bottom. Character and line counts stay the same. Lines of text are not centered.", &[]),
            row("panes.arrangement", "Layout", "", choice(crate::layouts::Standing::WORDS), json!("free")).also("layout split tiling free large stacked").means(&[
                ("free", "Manual", ""),
                ("columns", "Columns", ""),
                ("rows", "Rows", ""),
                ("main-left", "Main left", ""),
                ("main-right", "Main right", ""),
                ("main-top", "Main top", ""),
                ("main-bottom", "Main bottom", ""),
                ("grid", "Grid", ""),
            ]).docs("Applies whenever a pane is added or closed. Use an action to apply a layout once.", &[("free", "Leaves other panes in place when a pane is added or closed."), ("columns", "Places all panes side by side with equal width."), ("rows", "Stacks all panes from top to bottom with equal height."), ("main-left", "Keeps the left pane at the size you set and stacks the rest to its right."), ("main-right", "Keeps the right pane at the size you set and stacks the rest to its left."), ("main-top", "Keeps the top pane at the size you set and places the rest in a row below."), ("main-bottom", "Keeps the bottom pane at the size you set and places the rest in a row above."), ("grid", "Places all panes in equal rows and columns.")]),
            row("panes.ended", "Keep exited panes", "Read the last output or run the program again.", choice(Stays::WORDS), json!("failed")).also("hold open exit code finished close process status restart rerun").means(&[
                ("failed", "On failure", ""),
                ("always", "Always", ""),
                ("never", "Never", ""),
            ]).docs("Sets what happens to a pane when its program ends. A kept pane shows the last output, the exit code, and two keys. Enter runs the program again. Ctrl+D closes the pane. A failure is an exit code other than 0. \"On failure\" works only if you typed nothing in the pane. Once you type, it closes even on failure. That applies to any program, not just a shell.", &[("failed", "The pane stays open if its program exits with a code other than 0 and you typed nothing. Otherwise it closes."), ("always", "The pane stays open every time the program exits."), ("never", "The pane closes every time the program exits.")]),
            row("panes.fade", "Inactive pane dimming", "Fades panes you are not typing in, up to 60%", whole(0, 60), json!(0)).unit("%").also("dim fade pale unfocused split opacity brightness focus").docs("Fades text and images in inactive panes toward the background color by this amount. 0 turns it off. Fading stops at 3:1 contrast for regular text, or Minimum contrast in Colors if higher. Colored text and programs with their own background can go lower. Higher values may do no more, soonest on low-contrast color schemes. The pane last typed in and panes in input broadcast never fade, even if another app is in front.", &[]),
            row("panes.grips", "Drag grip", "", Kind::Bool, json!(true)).also("drag handle dots move marks pull").docs("Shows dots at the top of split panes to drag one beside another, onto the tab bar, or out as a window. When off, drag with Ctrl+Alt.", &[]),
            row("panes.status_line", "Program bottom line", "", Kind::Bool, json!(true)).also("decssdt decsasd status display host writable bottom").docs("By default, a program can draw one line of its own at the bottom of the pane, such as its state, that does not scroll with the rest of the text. This is not the app's status bar, which is set elsewhere. Turning it off hides that line.", &[]),
        ]),
        ("floating", vec![
            row("panes.float_width", "Width", "", whole(10, 100), json!(80)).unit("%").also("popup floating size").docs("Percent of the tab for new floating panes. They open centered; drag the top edge to move one, or the other edges to resize it.", &[]),
            row("panes.float_height", "Height", "", whole(10, 100), json!(80)).unit("%").also("popup floating size").docs("Percent of the tab for new floating panes. At 100, they are as high as the whole tab.", &[]),
        ]),
    ]
}

fn shell() -> Groups {
    vec![
        ("program", vec![
            own("shell.command", "Program", "Program, then arguments, one per row; empty uses default", Kind::Text.list(), json!([])).later(Later::Shells).also("command line program bash zsh fish powershell cmd wsl").docs("List the program and each argument separately, like `[\"bash\", \"-l\"]`. Leave empty for the system default shell. Profiles can set their own.", &[]),
            own("shell.directory", "Starting folder", "Empty uses your home folder", Kind::Path.optional(), Value::Null).later(Later::Shells).also("folder cwd working home").docs("Leave empty to use your home folder.", &[]),
            own("shell.environment", "Environment variables", "Example: `EDITOR = vim`", map(Kind::Text), json!({})).secret().later(Later::Shells).also("env variables path").docs("In the settings file, write entries like `EDITOR = \"vim\"`. Quotes around the value are required. Changes apply only to new panes.", &[]),
            own("shell.marks", "Integration", "Jump between prompts and get notified when commands finish", Kind::Bool, json!(true)).later(Later::Shells).also("shell integration osc 133").docs("Lets you jump between prompts, get notified when a command ends, and copy or collapse its output. Works with bash, fish, zsh, cmd and PowerShell. On macOS, bash 3.2 is too old, so it starts without these features. A newer bash works if it comes first in `PATH`. In sh, dash, ash, ksh and mksh, only prompts are tracked, not command starts, so running commands are not restored on restart. Your files are not changed.", &[]),
            row("shell.console", "Windows console", "Images, tmux, and faster output; applies to new shells", choice(system::Console::WORDS), json!("newer")).also("conpty openconsole conhost terminal sixel").on(system::CONSOLES).means(&[
                ("newer", "Bundled (default)", ""),
                ("system", "System", ""),
            ]).docs("The included console has faster output, images, and tmux control mode. If it cannot start, the Windows console is used. Affects new shells.", &[("newer", "Images, tmux, faster output, and no lines lost on resize."), ("system", "No images, lines may be lost on resize; fallback if needed.")]),
            row("shell.own_scope", "Isolate panes", "Keeps other tabs open if memory runs out", Kind::Bool, json!(true)).later(Later::Shells).also("oom out of memory systemd scope cgroup crash").on(system::SCOPES).docs("When memory runs out, Linux stops only the program using too much, not the whole app. Applies to new panes on a desktop started by systemd.", &[]),
        ]),
        ("places", vec![
            row("shell.new_tab", "New tab", "", choice(Where::WORDS), json!("here")).also("cwd directory folder").means(&[("here", "Current folder", ""), ("start", "Starting folder", "")]).docs("Sets which folder the shell starts in when you open a new tab.", &[("here", "Opens in the same folder as the current pane."), ("start", "Always opens in the starting folder from settings.")]),
            row("shell.new_split", "New split", "", choice(Where::WORDS), json!("here")).also("cwd directory folder pane").means(&[("here", "Current folder", ""), ("start", "Starting folder", "")]).docs("Sets which folder the shell starts in when you split a pane.", &[("here", "Opens in the same folder as the pane you split."), ("start", "Always opens in the starting folder from settings.")]),
            row("shell.new_window", "New window", "", choice(Where::WORDS), json!("here")).also("cwd directory folder").means(&[("here", "Current folder", ""), ("start", "Starting folder", "")]).docs("Sets which folder the shell starts in when you open a new window.", &[("here", "Opens in the same folder as the current pane."), ("start", "Always opens in the starting folder from settings.")]),
        ]),
        ("profiles", vec![
            row("app.profile", "Default", "", Kind::Text, json!("")).later(Later::Shells).also("default").docs("Used for new tabs and windows unless you pick another. Leave empty to use the general settings without a profile.", &[]),
            row("shell.hidden", "Hidden", "Shell name as shown in the new tab menu", Kind::Text.list(), json!([])).also("hide profiles dropdown menu leave out").docs("Hides shells from the plus button's right-click menu. They stay installed and can still be run. Match the menu names, like Command Prompt.", &[]),
        ]),
        ("machines", vec![
            own("shell.host", "Default remote host", "Name you use with `ssh`", Kind::Text.optional(), Value::Null).later(Later::Shells).also("remote ssh server host machine default").docs("Remote host for `ssh`, or empty for this computer. Install this app there, or let it copy itself if OS and CPU match. Useful in a profile.", &[]),
            row("app.ssh", "SSH program", "Program, then first arguments, one per row", Kind::Text.list(), json!(["ssh"])).also("remote server machines").docs("Program, then arguments that go first. Uses your ssh keys and settings. Reaches macOS and Linux remote hosts. On Windows, Git's ssh works.", &[]),
        ]),
    ]
}

fn start() -> Groups {
    vec![
        ("start", vec![
            row("app.restore", "Reopen", "", choice(Restore::WORDS), json!("layout")).also("session restore resume startup launch tabs text fresh sessions closing").means(&[
                ("layout", "Windows", ""),
                ("text", "With output", "Writes pane output to disk, including sensitive text"),
                ("nothing", "Nothing", ""),
            ]).docs("Applies when opened without a command or folder.", &[("layout", "Keeps folders and names. Any running command is typed at the prompt; press Enter to run."), ("text", "Also saves up to 2,000 lines per pane in files only you can read."), ("nothing", "Opens a single empty window.")]),
            row("app.default_terminal", "Default terminal", "Opens .command and .tool files, and ssh links", Kind::Bool, json!(false)).on(system::HANDS).also("default terminal macos command tool ssh link double click handler").docs("macOS only. When on, the system opens .command files, .tool files, and ssh: links in this app. When turned off again, each returns to the app that opened it before, except where you have since chosen another app.", &[]),
            row("app.new_start", "When already running", "", choice(NewStart::WORDS), json!("window")).also("instance single one reuse launch open tab window startup").means(&[
                ("window", "New window", ""),
                ("tab", "New tab", "Any program under your account can run commands in new tabs"),
            ]).docs("Applies only if the app is already running when started. Using `--new-window` opens a new window for that start, no matter what is set.", &[("window", "Opens a separate window. The running app is not involved."), ("tab", "Opens a tab in the last-used window and brings it to the front. The tab gets the starting folder, command, and environment variables. Starting with a command waits until that command ends and returns its exit code. Git editors need this. Starting as administrator or with different permissions still opens a new window. While this is chosen, any program under the same user account can open tabs and run commands.")]),
            row("app.outlive", "Shells survive crashes", "", Kind::Bool, json!(true)).later(Later::Start).also("daemon background persistent session keep running startup sessions restore closing").docs("A helper process holds shells and programs until you reopen the app. Closing a pane still stops them. Takes effect after a restart.", &[]),
        ]),
        ("close", vec![
            row("app.ask_before_closing", "Confirm", "", choice(Ask::WORDS), json!("running")).also("confirm quit exit warning window tab pane running program startup sessions restore closing").means(&[
                ("running", "When busy", ""),
                ("always", "Always", ""),
                ("never", "Never", ""),
            ]).docs("Controls when to ask before closing a window, tab, or pane, and before quitting the app.", &[("running", "An idle shell at its prompt closes without asking."), ("always", "Asks before closing or quitting, even when nothing is running."), ("never", "Does not ask before closing or quitting, even though busy programs may be stopped.")]),
            row("app.on_close", "Running programs", "", choice(OnClose::WORDS), json!("end")).also("detach background quit exit closed end startup sessions restore closing").means(&[
                ("end", "Stop", ""),
                ("leave", "Keep running", ""),
            ]).docs("Applies only when closing a whole window or quitting the app. Closing a tab or pane never keeps programs running in a background session.", &[("end", "Stops programs at once when quitting or closing the last window, or after the reopen time (10 seconds by default) if another window is open."), ("leave", "Programs keep running; open the app or command palette to show them. Idle shells close.")]),
            row("tabs.keep_closed", "Tab reopen time", "Programs stopped permanently afterward", whole(0, 600), json!(10)).unit("s").also("undo reopen seconds startup sessions restore closing").docs("Keeps programs running in closed tabs, panes and windows. Reopen in time to resume; later, they start fresh. At 0, they stop at once.", &[]),
        ]),
        ("updates", vec![
            row("app.updates", "Automatic", "", choice(crate::updates::Wish::WORDS), json!("ask")).also("update upgrade version release startup").means(&[
                ("ask", "Not set", "Does not check until you choose"),
                ("on", "On", "Checks at most once a day"),
                ("off", "Off", ""),
            ]).docs("Checks at most once a day. Updates apply on the next start, and open shells keep running until then. Does not check until turned on.", &[]),
        ]),
    ]
}

fn scrolling() -> Groups {
    vec![
        ("history", vec![
            own("scrollback.lines", "Lines", "More memory per pane at higher values", whole(0, 10_000_000), json!(ori_daemon::LINES)).unit("lines").also("scrollback history buffer scrolling search").docs("Each pane can keep from 0 to 10 million lines of scrollback. Memory is used only as lines arrive. A background session keeps at most 256 MB of its newest lines when opened again. Higher numbers do not raise this limit. A million colorful lines take about half that space.", &[]),
            row("panes.picture_memory", "Image memory limit", "Per pane. At 0, programs cannot show images", whole(0, 4096), json!(ori_vt::graphics::MOST_HELD >> 20)).unit("MB").also("pictures sixel kitty graphics storage ram").docs("Each pane can use 0 to 4096 MB (default 160), taking memory only when it has images. Older images are removed to make room, off-screen first, and an image over the limit is not shown. A lower limit applies to open panes at once; GPU memory and window backgrounds are unaffected.", &[]),
        ]),
        ("wheel", vec![
            row("mouse.scroll_lines", "Wheel lines", "", number(0.1, 100.0), json!(3)).unit("lines").also("wheel speed scroll multiplier notch scrolling search").docs("Applies per click and allows fractions such as 0.5. Does not affect touchpads.", &[]),
            row("mouse.smooth", "Smooth touchpad scroll", "", Kind::Bool, json!(true)).also("smooth pixel scroll touchpad trackpad fingers scrolling search").docs("Touchpads and wheels without clicks scroll by pixels. Ordinary wheels always move line by line.", &[]),
            row("mouse.motion", "Scroll animation", "Momentum on Linux only; built into macOS", choice(Motion::WORDS), json!("nothing")).also("smooth inertia momentum kinetic animation touchpad wheel").means(&[
                ("nothing", "Off", ""),
                ("wheel", "Wheel only", ""),
                ("everything", "With momentum", ""),
            ]).docs("Choose whether scrolling glides smoothly to the new position or jumps at once. Extra drawing happens only while the text is moving.", &[("nothing", "Text jumps to the new position at once. On macOS, the system still lets it coast after your fingers leave the touchpad."), ("wheel", "Each mouse wheel step glides smoothly instead of jumping by whole lines."), ("everything", "Each mouse wheel step glides smoothly, and on Linux, text also coasts briefly after your fingers leave the touchpad.")]),
        ]),
        ("scrollbar", vec![
            row("panes.scrollbar", "Show", "", choice(crate::scrollbar::Shows::WORDS), json!("scrolling")).also("hide visibility hidden visible scrolling search").means(&[
                ("scrolling", "When needed", ""),
                ("always", "Always", ""),
                ("never", "Never", ""),
            ]).docs("Shows marks for each command (red if it failed) and for search matches. Click a mark to jump there.", &[("scrolling", "Appears while scrolled up, while searching, or when the pointer is at the right edge.")]),
            row("panes.scrollbar_width", "Width", "", number(4.0, 40.0), json!(6)).unit("px").also("scrolling search").docs("4 to 40 pixels at 100% display scaling. If wider than the space around the text, panes fit fewer columns.", &[]),
        ]),
        ("search", vec![row("find.case", "Match case", "", choice(Case::WORDS), json!("smart")).also("find case sensitive matching uppercase scrolling search").means(&[
            ("smart", "Smart", "Only when you type a capital letter"),
            ("always", "Always", ""),
            ("never", "Never", ""),
        ]).docs("A button in the search bar changes this for one search.", &[("smart", "Searching for `error` matches any case, while `Error` matches exact case."), ("always", "Finds only the exact capital and small letters you typed."), ("never", "Treats capital and small letters the same.")])]),
    ]
}

fn bell() -> Groups {
    vec![
        ("bell", vec![
            row("bell.sound", "Sound", "", choice(Bell::WORDS), json!("none")).also("bell audio beep mute silent notifications attention alerts").means(&[
                ("none", "None", ""),
                ("desktop", "System", ""),
                ("file", "Custom", ""),
            ]).docs("Sound for a program's bell, like when a job ends. Its tab is always marked. Short melodies from programs play with any non-silent choice.", &[("none", "Plays no sound, but still marks the tab."), ("desktop", "Plays the sound chosen in desktop settings."), ("file", "Plays the audio from the bell sound file setting.")]),
            row("bell.file", "Sound file", "WAV works on all systems", Kind::Path.optional(), Value::Null).also("bell audio wav notifications attention alerts").docs("Sound file path, used only when `bell.sound` is `file`. WAV works everywhere; only WAV works on Windows. Leave empty for the system sound.", &[]),
            row("bell.flash", "Flash pane", "", Kind::Bool, json!(false)).also("bell visual flash light rings notifications attention alerts").docs("Shows one soft flash, at most twice a second.", &[]),
        ]),
        ("notifications", vec![
            row("notices.show", "Program messages", "", choice(When::WORDS), json!("unseen")).also("desktop alert toast osc 9 777 out of sight bell notifications attention alerts").means(&[
                ("unseen", "Inactive tabs", ""),
                ("always", "Always", ""),
                ("never", "Never", ""),
            ]).docs("Clicking a notification brings up its pane.", &[("unseen", "No notifications appear for any pane in the current tab while its window is active.")]),
            row("commands.announce", "Long-running commands", "Requires shell integration", Kind::Bool, json!(true)).also("notify finished done alert ended bell notifications attention alerts").docs("Marks the tab, in red on failure, and sends a notification unless it is the current tab of the active window. Needs shell integration.", &[]),
            row("commands.long", "Minimum command time", "", whole(0, 86_400), json!(10)).unit("s").also("notify seconds command duration bell notifications attention alerts").docs("Shorter commands do not mark the tab or notify.", &[]),
        ]),
    ]
}

fn keys() -> Groups {
    vec![
        ("defaults", vec![
            row("input.default_keys", "Enabled", "", Kind::Bool, json!(true)).also("shortcuts hotkeys keybindings built-in").docs("Turn off to use only custom shortcuts.", &[]),
            row("input.unbound", "Disabled", "Action IDs, such as `tab.new`", Kind::Text.list(), json!([])).also("shortcuts unbind disable keybindings built-in commands without").docs("List action IDs like `tab.new`. Their keys go to the program in the pane.", &[]),
        ]),
        ("more", vec![
            row("input.modes", "Key modes", "Easier to edit in the settings file", map(Kind::Any), json!({})).secret().also("shortcuts prefix leader table vim custom").docs("Best edited in the settings file. Switch one on with `keys.enter`; Escape leaves. `once` ends after one key, and `timeout` is in seconds.", &[]),
            row("input.option", "Option as Alt", "", choice(crate::keys::OptionKeys::WORDS), json!("layout")).on(system::OPTION).also("alt meta mac macos esc").means(&[
                ("layout", "Automatic", ""),
                ("none", "Neither", ""),
                ("left", "Left", ""),
                ("right", "Right", ""),
                ("both", "Both", "Blocks Option characters like @"),
            ]).docs("Programs in panes use Alt, while many keyboard layouts need Option for @, |, [ ], and { }. App shortcuts with Option always work.", &[("layout", "Both send Alt on US-style keyboards; on others like German, both type special characters."), ("none", "Both keys type special characters, such as @ or accented letters."), ("left", "The left key is for program shortcuts, and the right key types special characters."), ("right", "The right key is for program shortcuts, and the left key types special characters."), ("both", "Both Option keys send Alt to programs. Option cannot type special characters or accents.")]),
            row("input.ctrl_alt_is_altgr", "Ctrl+Alt as AltGr", "For example, typing @ with Q on a German keyboard", Kind::Bool, json!(false)).on(system::CTRL_ALT).also("windows alt graph").docs("Type AltGr characters, such as @ with Q on a German keyboard, instead of sending Ctrl+Alt to programs. The AltGr key always types them.", &[]),
            row("input.secure", "Secure keyboard entry", "Blocks text snippet and shortcut tools while on", choice(crate::keys::Private::WORDS), json!("passwords")).on(system::SECRETS).also("password secret private input mac macos").means(&[
                ("passwords", "For passwords", ""),
                ("off", "Never", ""),
                ("always", "Always", ""),
            ]).docs("While active, shortcut and text snippet tools do not work. After logging in to a remote host, sudo and other passwords are not detected.", &[("passwords", "On while a program in the pane hides what you type, then off right after."), ("off", "Other apps you have allowed can read what you type, including passwords."), ("always", "On while a window has focus. Apps started from a shell, as with `open`, appear behind it.")]),
            row("input.keypad", "Numeric keypad", "", choice(Keypad::WORDS), json!("characters")).also("numpad numeric number pad digits").means(&[
                ("characters", "As printed", ""),
                ("application", "Special codes", ""),
            ]).docs("Applies only while a program asks for the numeric keypad codes used by old hardware terminals. Other programs are not affected.", &[("characters", "Works with shells and editors."), ("application", "For games and older software made for hardware terminals.")]),
        ]),
        // Every command stands beneath it, so that nobody would see what came after.
        ("own", vec![row("input.keys", "Custom keys", "", map(Kind::Any), json!({})).secret().also("shortcuts hotkeys keybindings bindings actions keymap").docs("Your shortcuts override the defaults. In the settings file, each is on its own line, keys first and action second: `\"ctrl+shift+d\" = \"tab.close\"`. A shortcut can be a two-step key sequence, written with a space between steps, such as `ctrl+a c`. Setting a default shortcut to `false` removes it, so the program in the pane gets the key.", &[])]),
    ]
}

fn mouse() -> Groups {
    vec![
        ("pointer", vec![
            row("mouse.click", "Click moves cursor", "Requires shell integration", Kind::Bool, json!(true)).also("prompt position").docs("Jump within the command you are typing without arrow keys. Requires shell integration.", &[]),
            row("mouse.focus", "Focus on hover", "", Kind::Bool, json!(false)).also("focus follows mouse hover keyboard pane").docs("Sends keyboard input to a pane when you move the pointer over it, without clicking. A pane does not take input if it ends up under a pointer that is not moving, for example when the layout changes. Off by default.", &[]),
            row("mouse.hide_while_typing", "Hide while typing", "", Kind::Bool, json!(false)).also("cursor").docs("Moving the mouse shows it again.", &[]),
        ]),
        ("right-button", vec![row("mouse.menu", "Menu items", "Action IDs, such as `edit.copy`", Kind::Text.list(), json!(["edit.copy", "edit.paste", "select.all", "find.open", "pane.split right", "pane.split down", "pane.zoom", "pane.close", "palette.open"])).also("context menu click button").docs("List action IDs in menu order (`edit.copy`, or with a direction, `pane.split right`). Use Shift+right-click when a program uses the mouse.", &[])]),
    ]
}

fn copying() -> Groups {
    vec![
        ("copy", vec![
            row("mouse.select_copies", "Copy automatically", "", Kind::Bool, json!(false)).also("clipboard select copy on").docs("Sends text to the clipboard when you release the mouse button. On Linux, middle-click pastes selected text even when off.", &[]),
            row("mouse.word_signs", "Word characters", "", Kind::Text, json!(crate::select::SIGNS)).also("word delimiters separators double click characters").docs("Letters and digits always count. The default has `/` and `.`, so double-clicking selects a whole path. Remove `/` to select only one part.", &[]),
        ]),
        ("paste", vec![row("app.ask_before_pasting", "Confirm multiple lines", "", Kind::Bool, json!(true)).also("clipboard multiline warning").docs("Warns only where pasted lines would run right away. Most shells wait for Enter, so nothing is asked.", &[])]),
    ]
}

fn links() -> Groups {
    vec![
        ("links", vec![
            row("links.click", "Open on", "", choice(Click::WORDS), json!("key")).also("url hyperlink ctrl").means(&[
                ("key", "Ctrl/Cmd+click", ""),
                ("plain", "Click", ""),
            ]).docs("Sets which click opens a link in a pane, with or without holding a key. That key is Ctrl (Command on macOS); hold it and right-click to copy the address. When a program takes over the mouse, file links also need Shift.", &[("key", "A plain click still selects text inside a link."), ("plain", "No key is needed to open a link.")]),
            row("links.kinds", "Allowed protocols", "Example: `https`; some other links can start programs", Kind::Text.list(), json!(["http", "https", "mailto"])).also("url hyperlink scheme types address").docs("Enter how links begin, like https or mailto. Others never open because some start programs. File links are set separately.", &[]),
            row("links.files", "Clickable files", "", Kind::Bool, json!(true)).also("path hyperlink output").docs("Click existing file names to open them. When a line number follows, as compilers print it, the file opens at that line.", &[]),
        ]),
        ("openers", vec![
            row("links.opener", "Browser", "Program, then arguments; empty uses the system browser", Kind::Text.list(), json!([])).also("url open web").docs("Program and arguments; the link is added at the end. Leave empty to use the system default.", &[]),
            row("links.editor", "Editor", "Program and arguments using `{file}` and `{line}`", Kind::Text.list(), json!([])).also("open file vscode vim text").docs("List the program and each argument separately. {file}, {line}, {column} are filled in. Leave empty for `$VISUAL` or `$EDITOR` in a new tab.", &[]),
        ]),
        ("picking", vec![
            row("pick.letters", "Letters", "", Kind::Text, json!("asdfqwerzxcvjklmiuopghtybn")).also("hints alphabet quick select").docs("These appear over text so you can pick it without the mouse. Put the quickest ones to type first.", &[]),
            row("pick.patterns", "Extra patterns", "Example: `ticket = #[0-9]+`", map(Kind::Text), json!({})).also("hints regex quick select letters").docs("Links, email and IP addresses, file paths, colors (`#a0b0c0`), commits, and 4+ digit numbers always get jump labels; plain words do not. Add named regular expressions, single-quoted in the settings file: `ticket = '#[0-9]+'`. Parentheses pick only the group.", &[]),
        ]),
    ]
}

fn permissions() -> Groups {
    vec![
        ("clipboard", vec![
            row("clipboard.read", "Read", "", choice(Leave::WORDS), json!("ask")).also("osc 52 paste security reading always never").means(&[("ask", "Ask", ""), ("always", "Allow", "Any program can see copied passwords"), ("never", "Deny", "")]).docs("Editors on remote hosts need this to paste. Any output can request it, and the clipboard may hold a password.", &[("ask", "A request appears in the status bar. Click it to answer."), ("never", "Programs cannot read the clipboard, and no request is shown.")]),
            row("clipboard.write", "Write", "", choice(Leave::WORDS), json!("always")).also("osc 52 copy security writing always never replace").means(&[("ask", "Ask", ""), ("always", "Allow", "Any program can replace what you copied"), ("never", "Deny", "")]).docs("Editors on remote hosts need this to copy. What was in the clipboard is replaced and cannot be recovered.", &[("ask", "A request appears in the status bar. Click it to answer."), ("never", "Programs cannot change the clipboard, and no request is shown. Copying text yourself still works.")]),
        ]),
        ("files", vec![
            row("transfer.receive", "Incoming", "", choice(Leave::WORDS), json!("ask")).also("download security programs send computer always never").means(&[("ask", "Ask", ""), ("always", "Allow", "Any program can save files on this computer without asking"), ("never", "Deny", "")]).docs("Lets tools like `kitten transfer` save files, including from a remote host, only in the chosen folder. On Windows, kitty protocol files arrive with the app's newer default console. If it cannot start or `shell.console` is `system`, the system console loses them. The iTerm2 protocol works with both.", &[("ask", "A request appears in the status bar. Click it to answer."), ("always", "Risky: any output can save files in the received files folder."), ("never", "Programs cannot save files on this computer through file transfer, and no request is shown.")]),
            row("transfer.send", "Outgoing", "", choice(Leave::WORDS), json!("ask")).also("upload security computer always never").means(&[("ask", "Ask", ""), ("always", "Allow", "Programs on any computer can take your files without asking"), ("never", "Deny", "")]).docs("Lets tools like `kitten transfer` copy files from this computer to a remote host. On Windows, sending over the kitty protocol works with the app's newer default console. If it cannot start or `shell.console` is `system`, the system console is used and sending does not work.", &[("ask", "A request appears in the status bar. Click it to answer."), ("always", "Risky: any program, even on remote hosts, can read any file you can open."), ("never", "Programs cannot read files from this computer through file transfer, and no request is shown.")]),
            row("transfer.folder", "Save folder", "Uses Downloads when empty", Kind::Path.optional(), Value::Null).also("download directory received").docs("Leave empty to use the Downloads folder. Programs cannot save files outside this folder.", &[]),
            row("transfer.same_name", "Existing files", "", choice(crate::transfer::rules::Same::WORDS), json!("number")).also("download overwrite received replace taken already").means(&[("number", "Keep both", ""), ("replace", "Overwrite", "Old file is lost and cannot be recovered")]).docs("Sets what happens when a program sends a file and the folder for received files already has one with that name.", &[("number", "Saves the new file with a number, such as `photo (2).png`, so both stay."), ("replace", "Overwrites the existing file and deletes its old content. This cannot be undone.")]),
        ]),
        ("outside", vec![{
            let mut row = row(outside::SETTING, "Access", "Resets to none when you quit", choice(&outside::LEVELS), json!("nothing")).also("api automation remote control mcp ai agent security outside everything").means(&[
                ("nothing", "None", ""),
                ("reading", "Read only", ""),
                ("arranging", "Rearrange", ""),
                ("everything", "Full", "Scripts can run commands as you"),
            ]).docs("Lets scripts, test tools, and AI assistants use the app. The window shows when it is in use. Resets on quit and must be set here by hand.", &[("nothing", "Refuses all access from outside tools."), ("reading", "Programs can only see window text, screenshots, tabs, panes, recent commands, and settings, not files, environment variables, or shortcuts."), ("arranging", "Programs can also move, resize, and switch tabs and panes. They see the same things and cannot type, open, close, start, or add anything."), ("everything", "Programs can also type, run commands and read files as if they were you.")]);
            row.0.scope = SettingScope::Hand;
            row
        },
            row("window.control", "Window control", "", choice(Allowed::WORDS), json!("size")).also("resize move minimize maximize position geometry xtwinops").means(&[("nothing", "None", ""), ("size", "Size only", ""), ("everything", "Full", "")]).docs("Controls which window changes are allowed when programs in a pane send escape sequences. Size, position, and full screen change only if the window has a single pane. Programs can never bring the window to the front.", &[("nothing", "All window requests from programs are ignored."), ("size", "Programs can only change how many rows and columns the window has."), ("everything", "Programs can also move, minimize, and maximize the window, switch it to full screen, and mark it as needing attention.")]),
            row("input.key_overrides", "Function key overrides", "Can type unexpected text when pressed, such as a command", Kind::Bool, json!(false)).also("decudk udk function keys programmable fkeys").docs("When on, programs can assign text to function keys so pressing one types that text into the terminal. It is off by default because a program could make a key type a command you did not choose. Only some older programs need it.", &[]),
            row("panes.checksums", "Screen checksums", "Can expose output from other programs", Kind::Bool, json!(false)).also("checksum decrqcra vttest esctest screen testing").docs("When on, programs can request a checksum of what is on the screen, which terminal test tools need. It is off by default because a checksum can reveal what other programs printed there. Turn it on only while testing.", &[]),
        ]),
    ]
}

fn plugins() -> Groups {
    vec![("plugins", vec![
        row("plugins.enabled", "Enabled", "To enable: `notes = [\"files\"]` (plugin name, permissions)", map(manifest::rights()), json!({})).also("extensions addons run").docs("Plugins go in the `plugins` folder next to the settings file. Allow permissions like `notes = [\"files\"]`. A plugin needing more stays off.", &[]),
        row("plugins.features", "Built-in", "", choice(&features::NAMES).list(), json!(features::USUAL)).also("extensions hints projects segments git clock lua").docs("Turn on extra features that come with the app. If you install a plugin with the same name, yours is used instead.", &[]),
    ])]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_is_on_a_page_that_is_listed_and_every_choice_is_told() {
        let all = declared();
        for s in &all {
            let (page, group) = s.page.split_once('/').unwrap();
            assert!(PAGES.iter().any(|p| p.id == page && p.groups.iter().any(|g| g.0 == group)), "{}", s.id);
            if let Kind::Choice { options } = &s.kind {
                assert_eq!(s.options.iter().map(|o| &o.word).collect::<Vec<_>>(), options.iter().collect::<Vec<_>>(), "{}", s.id);
                assert!(s.options.iter().all(|o| o.title.chars().count() <= 20), "{}: a name is too long for its button", s.id);
            }
            assert!(!s.about().is_empty(), "{} is not explained", s.id);
            // People look for one row among many, and do not read.
            let under = s.help.chars().count() + s.options.iter().map(|o| o.help.chars().count()).max().unwrap_or(0);
            assert!(under <= 60, "{}: {under} characters stand under its title", s.id);
            assert!(s.title.chars().count() <= 24, "{}: its title is too long", s.id);
        }
        assert!(PAGES.iter().all(|p| all.iter().any(|s| s.page.split('/').next() == Some(p.id))));
    }

    /// The surface has every text of the settings, the actions and the events.
    #[test]
    fn no_text_has_a_name_in_braces_that_was_to_be_filled_in() {
        let braced = regex::Regex::new(r"\{[a-z_]+\}").unwrap();
        // The person writes these themselves, and they are filled in as a file is opened.
        let theirs = ["{file}", "{line}", "{column}"];
        let shown = include_str!("../surface.json");
        let left: Vec<_> = braced.find_iter(shown).map(|m| m.as_str()).filter(|name| !theirs.contains(name)).collect();
        assert!(left.is_empty(), "{left:?}");
        assert!(braced.is_match(shown), "it looks for nothing");
    }

    /// People look for one row among many, and do not read. The plugins that come with the app
    /// or are kept beside it stand on the same pages.
    #[test]
    fn what_the_settings_are_called_is_a_few_words() {
        let mut wrong = Vec::new();
        let mut look = |place: &str, text: &str, words: Option<usize>, characters: usize| {
            // A sign between two words is read with them.
            let many = text.split_whitespace().filter(|w| w.contains(char::is_alphanumeric)).count();
            if let Some(words) = words.filter(|w| many > *w) {
                wrong.push(format!("{place}: {text:?} has more than {words} words"));
            }
            if text.chars().count() > characters {
                wrong.push(format!("{place}: {text:?} has more than {characters} characters"));
            }
        };
        for page in PAGES {
            look(&format!("the page {}", page.id), page.name, Some(2), 18);
            look(&format!("what the page {} stands under", page.id), page.under, Some(2), 18);
            page.groups.iter().for_each(|(id, name)| look(&format!("the heading {}/{id}", page.id), name, Some(2), 20));
        }
        let mut all = declared();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for folder in ["assets/plugins", "extensions"] {
            let plugins: Vec<_> = std::fs::read_dir(root.join(folder)).unwrap().map(|e| e.unwrap().path()).filter(|p| p.join(manifest::FILE).exists()).collect();
            assert!(!plugins.is_empty(), "no plugin is in {folder}");
            all.extend(plugins.iter().flat_map(|p| manifest::Manifest::read(p).unwrap().settings));
        }
        for s in &all {
            look(&format!("the title of {}", s.id), &s.title, Some(3), 24);
            look(&format!("the help of {}", s.id), &s.help, None, 60);
            for o in &s.options {
                look(&format!("the choice {} of {}", o.word, s.id), &o.title, Some(2), 20);
                look(&format!("the help of the choice {} of {}", o.word, s.id), &o.help, None, 60);
            }
        }
        assert!(wrong.is_empty(), "too long for the settings:\n{}", wrong.join("\n"));
    }

    #[test]
    fn a_setting_that_a_system_has_no_use_for_says_so() {
        let all = declared();
        let named = |systems: &[System]| all.iter().filter(|s| s.systems == systems).map(|s| s.id.as_str()).collect::<Vec<_>>();
        for (systems, ids) in [
            (system::FRAME, &["window.frame", "window.buttons"][..]),
            (system::OPTION, &["app.default_terminal", "input.option", "input.secure"]),
            (system::SCOPES, &["shell.own_scope"]),
            (system::CTRL_ALT, &["shell.console", "input.ctrl_alt_is_altgr"]),
            (system::CONSOLES, &["shell.console", "input.ctrl_alt_is_altgr"]),
        ] {
            assert_eq!(named(systems), ids);
        }
        // Whatever else is only so on some systems has a setting too, or is no such list.
        let lists = include_str!("../system.rs").lines().filter_map(|l| l.strip_prefix("pub const ")?.split_once(": &[System]")).map(|l| l.0);
        let declared = include_str!("declared.rs").split("#[cfg(test)]").next().unwrap();
        let unused: Vec<_> = lists.filter(|l| !declared.contains(&format!(".on(system::{l})"))).collect();
        assert!(unused.is_empty(), "no setting is declared with {unused:?}");
    }
}
