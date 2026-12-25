//! One made-up scheme written in every format, and what is special about some.

use ori_theme::{Format, Rgb, Scheme, Shade, export, import, import_as};
use std::collections::BTreeMap;

const FOREGROUND: Rgb = [0xc8, 0xd0, 0xe0];
const BACKGROUND: Rgb = [0x10, 0x18, 0x20];
const CURSOR: Rgb = [0xf0, 0xa0, 0x30];
const CURSOR_TEXT: Rgb = [0x08, 0x10, 0x19];
const SELECTION: Rgb = [0x30, 0x40, 0x51];
const SELECTED_TEXT: Rgb = [0xf8, 0xf9, 0xf0];
const PALETTE: [Rgb; 16] = [
    [0x21, 0x22, 0x23], [0xd1, 0x42, 0x43], [0x44, 0xb5, 0x46], [0xc7, 0xb8, 0x49], [0x4a, 0x6b, 0xdc], [0xbd, 0x5e, 0xbf], [0x40, 0xb1, 0xc2], [0xb3, 0xb4, 0xb5],
    [0x66, 0x67, 0x68], [0xf9, 0x6a, 0x6b], [0x6c, 0xed, 0x6e], [0xff, 0xe0, 0x71], [0x72, 0x93, 0xf4], [0xe5, 0x86, 0xe7], [0x68, 0xe9, 0xea], [0xfb, 0xfc, 0xfd],
];
const NAMES: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];

/// The marks in them are filled in by `sample`: a line that starts with `0-7|` stands
/// for eight, in which `{c}` is the colour, `{i}` its number, `{j}` that below eight
/// and `{n}` its name.
pub const SAMPLES: &[(Format, &str)] = &[
    (Format::OriTerm, r##"{ "name": "Made Up", "terminal": { "foreground": "#{fg}", "background": "#{bg}", "cursor": "#{cu}", "cursor_text": "#{ct}",
  "selection_background": "#{sb}", "selection_foreground": "#{sf}", "palette": [{all}] } }"##),
    (Format::Kitty, "## name: Made Up\nforeground #{fg}\nbackground\t#{bg}\ncursor #{cu}\ncursor_text_color #{ct}\nselection_background #{sb}\nselection_foreground #{sf}\n0-15|color{i} #{c}\n"),
    (Format::Ghostty, "0-15|palette = {i}=#{c}\nbackground = {bg}\nforeground = #{fg}\ncursor-color = #{cu}\ncursor-text = #{ct}\nselection-background = #{sb}\nselection-foreground = #{sf}\n"),
    (Format::Alacritty, "# Name: Made Up\n[colors.primary]\nforeground = '#{fg}'\nbackground = '0x{bg}'\n[colors.cursor]\ncursor = '#{cu}'\ntext = '#{ct}'\n[colors.selection]\nbackground = '#{sb}'\ntext = '#{sf}'\n[colors.normal]\n0-7|{n} = '#{c}'\n[colors.bright]\n8-15|{n} = '#{c}'\n"),
    (Format::Alacritty, "schemes:\n  made: &made\n    primary: {foreground: '0x{fg}', background: '0x{bg}'}\n    cursor:\n      cursor: '0x{cu}'\n      text: '0x{ct}'\n    selection: { background: '0x{sb}', text: '0x{sf}' }\n    normal:\n0-7|      {n}: '0x{c}'\n    bright:\n8-15|      {n}: 0x{c}\ncolors: *made\n"),
    (Format::Foot, "[main]\nfont=mono\n[colors-dark]\nforeground={fg}\nbackground={bg}\ncursor={ct} {cu}\nselection-background={sb}\nselection-foreground={sf}\n0-7|regular{j}={c}\n8-15|bright{j}={c}\n"),
    (Format::WezTerm, "[metadata]\nname = 'Made Up'\n[colors]\nforeground = '#{fg}'\nbackground = '#{bg}'\ncursor_bg = '#{cu}'\ncursor_fg = '#{ct}'\nselection_bg = '#{sb}'\nselection_fg = '#{sf}'\nansi = [{normal}]\nbrights = [{light}]\n"),
    (Format::WezTerm, "local wezterm = require 'wezterm'\nlocal config = wezterm.config_builder()\nlocal text = '#{fg}'\nconfig.font = wezterm.font('mono', { weight = 'Bold' })\nconfig.color_schemes = { ['Made Up'] = {\n  foreground = text, background = '#{bg}', cursor_bg = '#{cu}', cursor_fg = '#{ct}', selection_bg = '#{sb}', selection_fg = '#{sf}',\n  ansi = { {normal} }, brights = { {light} } } }\nconfig.color_scheme = 'Made Up'\nreturn config\n"),
    (Format::WindowsTerminal, "// settings\n{ \"profiles\": { \"list\": [] }, \"schemes\": [ {\n  \"name\": \"Made Up\", /* mine */\n  \"foreground\": \"#{fg}\", \"background\": \"#{bg}\", \"cursorColor\": \"#{cu}\", \"cursorAccent\": \"#{ct}\", \"selectionBackground\": \"#{sb}\", \"selectionForeground\": \"#{sf}\",\n0-7|  \"{p}\": \"#{c}\",\n8-15|  \"bright{P}\": \"#{c}\",\n}, ], }"),
    (Format::ITerm2, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n<key>Foreground Color</key>{fgx}\n<key>Background Color</key>{bgx}\n<key>Cursor Color</key>{cux}\n<key>Cursor Text Color</key>{ctx}\n<key>Selection Color</key>{sbx}\n<key>Selected Text Color</key>{sfx}\n0-15|<key>Ansi {i} Color</key>{x}\n</dict>\n</plist>\n"),
    (Format::AppleTerminal, "<?xml version=\"1.0\"?>\n<plist version=\"1.0\"><dict>\n<key>name</key><string>Made Up</string>\n<key>TextColor</key>{fga}\n<key>BackgroundColor</key>{bga}\n<key>CursorColor</key>{cua}\n<key>CursorTextColor</key>{cta}\n<key>SelectionColor</key>{sba}\n0-7|<key>ANSI{N}Color</key>{a}\n8-15|<key>ANSIBright{N}Color</key>{a}\n</dict></plist>\n"),
    (Format::Warp, "name: Made Up\naccent: '#112233'\nbackground: '#{bg}'\nforeground: '#{fg}'\ncursor: '#{cu}'\ndetails: darker\nterminal_colors:\n  normal:\n0-7|    {n}: '#{c}'\n  bright:\n8-15|    {n}: '#{c}'\n"),
    (Format::Konsole, "[Background]\nColor={bgd}\n\n[Foreground]\nColor={fgd}\n\n0-7|[Color{j}]\\nColor={d}\n8-15|[Color{j}Intense]\\nColor={d}\n[General]\nDescription=Made Up\nOpacity=0.9\n"),
    (Format::Ptyxis, "[Palette]\nName=Made Up\n\n[Dark]\nForeground=#{fg}\nBackground=#{bg}\nCursor=#{cu}\n0-15|Color{i}=#{c}\n"),
    (Format::Terminator, "[global_config]\n[profiles]\n  [[Made Up]]\n    palette = \"{colons}\"\n    background_color = \"#{bg}\"\n    foreground_color = \"#{fg}\"\n    cursor_color = \"#{cu}\"\n"),
    (Format::GnomeTerminal, "[/]\ndefault='b1dcc9dd'\n\n[:b1dcc9dd]\nvisible-name='Made Up'\nforeground-color='rgb({fgd})'\nbackground-color='#{bg}'\ncursor-colors-set=true\ncursor-background-color='#{cu}'\ncursor-foreground-color='#{ct}'\nhighlight-background-color='#{sb}'\nhighlight-foreground-color='#{sf}'\nuse-theme-colors=false\npalette=[{rgbs}]\n"),
    (Format::Tilix, "{ \"name\": \"Made Up\", \"use-theme-colors\": false, \"foreground-color\": \"#{fg}\", \"background-color\": \"#{bg}\", \"cursor-background-color\": \"#{cu}\", \"cursor-foreground-color\": \"#{ct}\", \"highlight-background-color\": \"#{sb}\", \"highlight-foreground-color\": \"#{sf}\", \"palette\": [{all}] }"),
    (Format::Xfce, "[Scheme]\nName=Made Up\nColorForeground=#{fgw}\nColorBackground=rgb({bgd})\nColorCursor=#{cu}\nColorCursorForeground=#{ct}\nColorSelectionBackground=#{sb}\nColorSelection=#{sf}\nColorPalette={semicolons}\n"),
    (Format::Rio, "[colors]\nforeground = '#{fg}'\nbackground = '#{bg}'\ncursor = '#{cu}'\nselection-background = '#{sb}'\nselection-foreground = '#{sf}'\n0-7|{n} = '#{c}'\n8-15|light-{n} = '#{c}'\n"),
    (Format::Tabby, "terminal:\n  colorScheme:\n    name: Made Up\n    foreground: '#{fg}'\n    background: '#{bg}'\n    cursor: '#{cu}'\n    colors:\n0-15|      - '#{c}'\n"),
    (Format::Hyper, "// theme\nconst text = '#{fg}'\nconst colors = {\n0-7|  {n}: '#{c}',\n8-15|  light{N}: `#{c}`,\n}\nexports.decorateConfig = (config) => {\n  return Object.assign({}, config, { foregroundColor: config.text || text, backgroundColor: '#{bg}', cursorColor: '#{cu}', cursorAccentColor: '#{ct}', selectionColor: '#{sb}', colors, css: `a { b: ${text}; }` })\n}\n"),
    (Format::Mintty, "ForegroundColour={fgd}\nBackgroundColour={bgd}\nCursorColour=#{cu}\nHighlightBackgroundColour={sbd}\nHighlightForegroundColour={sfd}\n0-7|{N}={d}\n8-15|Bold{N}={d}\n"),
    (Format::MobaXterm, ";Theme: Made Up\n[Colors]\nForegroundColour={fgd}\nBackgroundColour={bgd}\nCursorColour={cud}\n0-7|{N}={d}\n8-15|Bold{N}={d}\n"),
    (Format::Putty, "Windows Registry Editor Version 5.00\n\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Made%20Up]\n\"Colour0\"=\"{fgd}\"\n\"Colour1\"=\"{fgd}\"\n\"Colour2\"=\"{bgd}\"\n\"Colour3\"=\"{bgd}\"\n\"Colour4\"=\"{ctd}\"\n\"Colour5\"=\"{cud}\"\n0-7|\"Colour{e}\"=\"{d}\"\n8-15|\"Colour{e}\"=\"{d}\"\n"),
    (Format::Putty, "PortNumber\\22\\\nColour0\\{fgd}\\\nColour2\\{bgd}\\\nColour4\\{ctd}\\\nColour5\\{cud}\\\n0-15|Colour{e}\\{d}\\\n"),
    (Format::WindowsConsole, "Windows Registry Editor Version 5.00\n\n[HKEY_CURRENT_USER\\Console\\Made Up]\n\"DefaultForeground\"=dword:00{fgb}\n\"DefaultBackground\"=dword:00{bgb}\n\"CursorColor\"=dword:00{cub}\n0-15|\"ColorTable{t}\"=dword:00{b}\n"),
    (Format::Termux, "# Name: Made Up\nforeground=#{fg}\nbackground: #{bg}\ncursor=#{cu}\n0-15|color{i}=#{c}\n"),
    (Format::Remmina, "[ssh_colors]\nbackground = #{bg}\ncursor = #{cu}\ncursor_foreground = #{ct}\nforeground = #{fg}\nhighlight = #{sb}\nhighlight_foreground = #{sf}\n0-15|color{i} = #{c}\ncolorIT =\n"),
    (Format::LxTerminal, "[general]\nfontname=mono 10\nbgcolor=rgba({bgd},1)\nfgcolor=rgb({fgd})\n0-15|palette_color_{i}=rgb({d})\ncolor_preset=Made Up\n"),
    (Format::Tilda, "palette = {{wide}}\ntext_red = 51400\ntext_green = 53456\ntext_blue = 57568\nback_red = 4112\nback_green = 6168\nback_blue = 8224\ncursor_red = 61680\ncursor_green = 41120\ncursor_blue = 12336\n"),
    (Format::Xresources, "! Name: Made Up\n#define text #{fg}\n#define fore text\n*.foreground: fore\nURxvt*background:\t[90]#{bg}\n*cursorColor: rgb:{cus}\n*cursorColor2: #{ct}\n*highlightColor: #{sb}\n*highlightTextColor: #{sf}\n0-15|*color{i}: #{c}\n"),
    (Format::VsCode, "{ \"$schema\": \"vscode://schemas/color-theme\", \"name\": \"Made Up\", \"type\": \"dark\", \"colors\": {\n \"terminal.foreground\": \"#{fg}\", \"editor.background\": \"#{bg}\", \"terminalCursor.foreground\": \"#{cu}\", \"terminalCursor.background\": \"#{ct}\", \"terminal.selectionBackground\": \"#{sb}\", \"terminal.selectionForeground\": \"#{sf}\",\n0-7| \"terminal.ansi{N}\": \"#{c}\",\n8-15| \"terminal.ansiBright{N}\": \"#{c}\",\n } }"),
    (Format::Gogh, "---\nname: 'Made Up'\nvariant: 'dark'\n0-15|color_{k}: '#{c}'   # comment\nbackground: '#{bg}'\nforeground: '#{fg}'\ncursor: '#{cu}'\n"),
    (Format::CosmicTerm, "(\n name: \"Made Up\", foreground: \"#{fg}\", background: \"#{bg}\", cursor: \"#{cu}\",\n normal: (\n0-7|  {n}: \"#{c}\",\n ),\n bright: (\n8-15|  {n}: \"#{c}\",\n ),\n)"),
    (Format::Contour, "color_schemes:\n  Made Up:\n    default: { foreground: '#{fg}', background: '#{bg}' }\n    cursor: { default: '#{cu}', text: '#{ct}' }\n    selection: { background: '#{sb}', foreground: '#{sf}' }\n    normal:\n0-7|      {n}: '#{c}'\n    bright:\n8-15|      {n}: '#{c}'\n"),
    (Format::Pywal, "{ \"special\": { \"background\": \"#{bg}\", \"foreground\": \"#{fg}\", \"cursor\": \"#{cu}\" }, \"colors\": {\n0-15| \"color{i}\": \"#{c}\",\n } }"),
    (Format::RoyalTs, "{ \"terminal\": true, \"colors\": [\n {\"name\": \"a\", \"color\": \"#{fg}\", \"terminalMapping\": \"foreground\"}, {\"color\": \"#{bg}\", \"terminalMapping\": \"background\"}, {\"color\": \"#{cu}\", \"terminalMapping\": \"cursorBackground\"},\n0-7| {\"color\": \"#{c}\", \"terminalMapping\": \"ansi{N}\"},\n8-15| {\"color\": \"#{c}\", \"terminalMapping\": \"ansiBright{N}\"},\n ] }"),
    (Format::Electerm, "themeName=Made Up\nmain=#111111\nterminal:foreground=#{fg}\nterminal:background=#{bg}\nterminal:cursor=#{cu}\nterminal:cursorAccent=#{ct}\nterminal:selection=#{sb}\n0-7|terminal:{n}=#{c}\n8-15|terminal:bright{N}=#{c}\n"),
    (Format::Otty, "[meta]\nname = \"Made Up\"\nmode = \"dark\"\n[terminal]\nforeground = \"#{fg}\"\nbackground = \"#{bg}\"\npalette = [{all}]\ncursor = \"#{cu}\"\ncursor-text = \"#{ct}\"\nselection-background = \"#{sb}\"\nselection-foreground = \"#{sf}\"\n"),
    (Format::Termframe, "[theme.colors]\nbackground = \"#{bg}\"\nforeground = \"#{fg}\"\n[theme.colors.palette]\n0-15|{i} = \"#{c}\"\n"),
    (Format::Zed, "{ \"name\": \"Family\", \"themes\": [ { \"name\": \"Made Up\", \"appearance\": \"dark\", \"style\": { \"terminal.foreground\": \"#{fg}\", \"terminal.background\": \"#{bg}ff\",\n0-7| \"terminal.ansi.{n}\": \"#{c}ff\",\n8-15| \"terminal.ansi.bright_{n}\": \"#{c}ff\",\n \"players\": [ { \"cursor\": \"#{cu}ff\", \"selection\": \"#{sb}ff\" } ] } } ] }"),
    (Format::FreeBsdConsole, "0-15|kern.vt.color.{i}.rgb=\"#{c}\"\n"),
    (Format::Sequences, "#!/bin/sh\n0-15|printf \"\\033]4;{i};#{c}\\007\"\nprintf \"\\033]10;#{fg};#{bg};#{cu}\\007\"\nprintf \"\\033]17;#{sb}\\007\"\nprintf \"\\033]19;#{sf}\\007\"\n"),
    (Format::Sequences, "0-15|\u{1b}]P{h}{c}\u{1b}\\\n\u{1b}]Pg{fg}\u{1b}\\\u{1b}]Ph{bg}\u{1b}\\\u{1b}]Pl{cu}\u{1b}\\\u{1b}]Pm{ct}\u{1b}\\\n"),
];

fn hex([r, g, b]: Rgb) -> String {
    format!("{r:02x}{g:02x}{b:02x}")
}

fn joined(colors: &[Rgb], mark: &str, one: impl Fn(Rgb) -> String) -> String {
    colors.iter().map(|c| one(*c)).collect::<Vec<_>>().join(mark)
}

/// A sample with its colours in it.
pub fn sample(_: Format, text: &str) -> Vec<u8> {
    let decimal = |[r, g, b]: Rgb| format!("{r},{g},{b}");
    let quoted = |c| format!("\"#{}\"", hex(c));
    let parts = |c: Rgb| {
        let [r, g, b] = c.map(|v| v as f64 / 255.0);
        format!("<dict><key>Color Space</key><string>sRGB</string><key>Red Component</key><real>{r}</real><key>Green Component</key><real>{g}</real><key>Blue Component</key><real>{b}</real></dict>")
    };
    let archived = |c: Rgb| format!("<data>\n{}\n</data>", base64(&archive(c, 2)));
    let reversed = |[r, g, b]: Rgb| hex([b, g, r]);
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let range = line.split_once('|').and_then(|(range, rest)| Some((range.split_once('-')?, rest)));
        let numbers = range.and_then(|((a, b), rest)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?, rest)));
        let Some((first, last, line)) = numbers else {
            out += line;
            continue;
        };
        for i in first..=last {
            let (c, name) = (PALETTE[i], NAMES[i % 8]);
            let capital = |n: &str| n[..1].to_uppercase() + &n[1..];
            let purple = if name == "magenta" { "purple" } else { name };
            // PuTTY has each colour before its bright one; Windows swaps red and blue.
            let table = [0, 4, 2, 6, 1, 5, 3, 7][i % 8] + i / 8 * 8;
            let filled = [
                ("{c}", hex(c)), ("{i}", i.to_string()), ("{j}", (i % 8).to_string()), ("{k}", format!("{:02}", i + 1)), ("{h}", format!("{i:x}")), ("{e}", (6 + i % 8 * 2 + i / 8).to_string()),
                ("{t}", format!("{table:02}")), ("{n}", name.into()), ("{N}", capital(name)), ("{p}", purple.into()), ("{P}", capital(purple)), ("{d}", decimal(c)), ("{b}", reversed(c)), ("{x}", parts(c)), ("{a}", archived(c)),
                ("\\n", if line.contains("[Color") { "\n".into() } else { "\\n".into() }),
            ];
            out += &filled.iter().fold(line.to_string(), |line, (mark, value)| line.replace(mark, value));
        }
    }
    for (name, c) in [("fg", FOREGROUND), ("bg", BACKGROUND), ("cu", CURSOR), ("ct", CURSOR_TEXT), ("sb", SELECTION), ("sf", SELECTED_TEXT)] {
        let [r, g, b] = c;
        out = out.replace(&format!("{{{name}}}"), &hex(c)).replace(&format!("{{{name}d}}"), &decimal(c)).replace(&format!("{{{name}x}}"), &parts(c));
        out = out.replace(&format!("{{{name}a}}"), &archived(c)).replace(&format!("{{{name}b}}"), &reversed(c));
        out = out.replace(&format!("{{{name}s}}"), &format!("{r:02x}/{g:02x}/{b:02x}")).replace(&format!("{{{name}w}}"), &format!("{r:02x}{r:02x}{g:02x}{g:02x}{b:02x}{b:02x}"));
    }
    let lists = [
        ("{all}", joined(&PALETTE, ", ", quoted)),
        ("{normal}", joined(&PALETTE[..8], ", ", quoted)),
        ("{light}", joined(&PALETTE[8..], ", ", quoted)),
        ("{colons}", joined(&PALETTE, ":", |c| format!("#{}", hex(c)))),
        ("{semicolons}", joined(&PALETTE, ";", |c| format!("#{}", hex(c)))),
        ("{rgbs}", joined(&PALETTE, ", ", |c| format!("'rgb({})'", decimal(c)))),
        ("{wide}", joined(&PALETTE, ", ", |c| joined(&[c], "", |c| c.map(|v| (v as u32 * 257).to_string()).join(", ")))),
    ];
    lists.iter().fold(out, |out, (mark, value)| out.replace(mark, value)).into_bytes()
}

/// A binary property list of objects that are already encoded. The first is its top.
pub fn binary_list(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"bplist00".to_vec();
    let mut places = Vec::new();
    for object in objects {
        places.extend((out.len() as u16).to_be_bytes());
        out.extend(object);
    }
    let table = out.len() as u64;
    out.extend(places);
    out.extend([0, 0, 0, 0, 0, 0, 2, 1]);
    for number in [objects.len() as u64, 0, table] {
        out.extend(number.to_be_bytes());
    }
    out
}

/// An `NSColor` as a Mac stores it, in the colour space of that number.
fn archive(color: Rgb, space: u8) -> Vec<u8> {
    let text = |t: &str| [vec![0x5f, 0x10, t.len() as u8], t.as_bytes().to_vec()].concat();
    let numbers = color.map(|c| (c as f64 / 255.0).to_string()).join(" ") + "\0";
    binary_list(&[
        vec![0xd1, 1, 2],
        text("$objects"),
        vec![0xa2, 3, 4],
        text("$null"),
        vec![0xd2, 5, 7, 6, 8],
        text("NSRGB"),
        [vec![0x4f, 0x10, numbers.len() as u8], numbers.into_bytes()].concat(),
        text("NSColorSpace"),
        vec![0x10, space],
    ])
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            out.push(if i <= chunk.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn noted(scheme: &Scheme, words: &str) -> bool {
    scheme.notes.iter().any(|n| n.contains(words))
}

#[test]
fn one_scheme_in_every_format() {
    for (format, text) in SAMPLES {
        let bytes = sample(*format, text);
        let label = format.label();
        // Content alone decides, whatever the file is called.
        for name in [None, Some("themes/Made Up.txt")] {
            let schemes = import(name, &bytes).unwrap_or_else(|e| panic!("{label}: {e}\n{}", String::from_utf8_lossy(&bytes)));
            let s = &schemes[0];
            assert_eq!(s.format, *format);
            assert_eq!(s.palette, PALETTE, "{label}");
            if *format == Format::FreeBsdConsole {
                assert_eq!((s.foreground, s.background), (PALETTE[7], PALETTE[0]));
                continue;
            }
            assert_eq!((s.foreground, s.background), (FOREGROUND, BACKGROUND), "{label}");
            assert_eq!(s.shade, Shade::Dark, "{label}");
            // What a format cannot say is guessed, and that is told.
            assert!(s.cursor == CURSOR || s.cursor == FOREGROUND && noted(s, "no cursor color"), "{label}: {s:?}");
            assert!(s.cursor_text.is_none_or(|c| c == CURSOR_TEXT), "{label}");
            assert!(s.selection_background == SELECTION || noted(s, "no selection color"), "{label}: {s:?}");
            assert!(s.selection_foreground.is_none_or(|c| c == SELECTED_TEXT), "{label}");
            let has = |mark: &str| text.contains(mark);
            assert_eq!(s.cursor == CURSOR, has("{cu") || has("cursor_red"), "{label}");
            assert_eq!(s.cursor_text.is_some(), has("{ct"), "{label}");
            assert_eq!(s.selection_foreground.is_some(), has("{sf"), "{label}");
            if name.is_some() {
                assert!(matches!(s.name.as_str(), "Made Up" | "made") || s.format == Format::Alacritty, "{label}: {}", s.name);
            }
        }
        assert!(import_as(*format, None, &bytes).is_ok(), "{label}");
    }
    let shown: Vec<Format> = SAMPLES.iter().map(|s| s.0).collect();
    let missing: Vec<Format> = Format::all().filter(|f| !shown.contains(f) && !matches!(f, Format::Base16 | Format::Base24)).collect();
    assert_eq!(missing, []);
}

#[test]
fn text_in_utf_16() {
    let text = String::from_utf8(sample(Format::Putty, SAMPLES.iter().find(|s| s.0 == Format::Putty).unwrap().1)).unwrap();
    let wide: Vec<u8> = [0xfeff].into_iter().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    assert_eq!(import(None, &wide).unwrap()[0].palette, PALETTE);
}

const BASE16: &str = "base00: '101820'\nbase01: 010101\nbase02: 020202\nbase03: 030303\nbase04: 040404\nbase05: c8d0e0\nbase06: 060606\nbase07: 070707\nbase08: 080808\nbase09: 090300\nbase0A: 0a0a0a\nbase0B: 0b0b0b\nbase0C: 0c0c0c\nbase0D: 0d0d0d\nbase0E: 0e0e0e\nbase0F: 0f0f0f\n";

#[test]
fn base16_old_and_new() {
    let old = format!("scheme: \"Made Up\"\nauthor: \"Nobody\"\n{BASE16}");
    let new = format!("system: \"base16\"\nname: \"Made Up\"\nauthor: \"Nobody\"\nvariant: \"dark\"\npalette:\n{}", BASE16.lines().map(|l| format!("  {l}\n")).collect::<String>());
    for text in [old, new] {
        let s = &import(None, text.as_bytes()).unwrap()[0];
        assert_eq!((s.format, s.name.as_str(), s.author.as_deref()), (Format::Base16, "Made Up", Some("Nobody")));
        assert_eq!((s.background, s.foreground, s.cursor, s.selection_background), (BACKGROUND, FOREGROUND, FOREGROUND, [2; 3]));
        assert_eq!(s.palette.map(|c| c[2]), [0x20, 8, 0x0b, 0x0a, 0x0d, 0x0e, 0x0c, 0xe0, 3, 8, 0x0b, 0x0a, 0x0d, 0x0e, 0x0c, 7]);
        // Digits alone are a colour too, though YAML takes them for a number.
        assert_eq!(s.indexed, BTreeMap::from([(16, [9, 3, 0]), (17, [0x0f; 3]), (18, [1; 3]), (19, [2; 3]), (20, [4; 3]), (21, [6; 3])]));
    }
}

#[test]
fn base24_has_bright_colours_of_its_own() {
    let more: String = (0..8).map(|i| format!("base1{i}: '1{i}1{i}1{i}'\n")).collect();
    let s = &import(None, format!("{BASE16}{more}").as_bytes()).unwrap()[0];
    assert_eq!(s.format, Format::Base24);
    assert_eq!(s.palette[8..].iter().map(|c| c[0]).collect::<Vec<_>>(), [3, 0x12, 0x14, 0x13, 0x16, 0x17, 0x15, 7]);
}

#[test]
fn light_and_dark_in_one_file() {
    let foot = "[colors-dark]\nbackground=000000\nforeground=ffffff\nregular0=111111\nregular1=ff0000\n[colors-light]\nbackground=ffffff\nforeground=000000\nregular0=111111\nregular1=aa0000\n";
    let ptyxis = "[Palette]\nName=Both\n[Light]\nBackground=#ffffff\nForeground=#000000\nColor0=#000000\nColor1=#aa0000\n[Dark]\nBackground=#000000\nForeground=#ffffff\nColor0=#000000\nColor1=#ff0000\n";
    let part = |v: f64| format!("<dict><key>Color Space</key><string>sRGB</string><key>Red Component</key><real>{v}</real><key>Green Component</key><real>0</real><key>Blue Component</key><real>{v}</real></dict>");
    let mut keys = String::new();
    for (name, light, dark) in [("Background", 1.0, 0.0), ("Foreground", 0.0, 1.0), ("Ansi 0", 0.0, 0.1), ("Ansi 1", 0.5, 0.9)] {
        keys += &format!("<key>{name} Color</key>{0}<key>{name} Color (Dark)</key>{0}<key>{name} Color (Light)</key>{1}", part(dark), part(light));
    }
    let wezterm = "local w = require('wezterm')\nlocal light = w.gui.get_appearance():find('Light')\nreturn { colors = { background = light and '#ffffff' or '#000000', foreground = light and '#000000' or '#ffffff', cursor_bg = 'red', ansi = {'black', 'red'} } }";
    for (what, text) in [("foot", foot.to_string()), ("ptyxis", ptyxis.to_string()), ("iterm", format!("<plist><dict>{keys}</dict></plist>")), ("wezterm", wezterm.to_string())] {
        let schemes = import(Some("Both"), text.as_bytes()).unwrap();
        assert_eq!(schemes.len(), 2, "{what}");
        assert_eq!((&schemes[0].name, &schemes[1].name), (&"Both".to_string(), &"Both".to_string()));
        let light = schemes.iter().find(|s| s.shade == Shade::Light).unwrap();
        assert!(light.background[0] == 255 && light.foreground == [0; 3], "{what}");
    }
}

#[test]
fn many_schemes_in_one_file() {
    let one = |name: &str, red: &str| format!("{{\"name\": \"{name}\", \"background\": \"#000\", \"foreground\": \"#fff\", \"red\": \"{red}\", \"blue\": \"#00f\"}}");
    let text = format!("{{\"schemes\": [{}, {}, {{\"name\": \"empty\"}}]}}", one("A", "#f00"), one("B", "#e00"));
    let schemes = import(None, text.as_bytes()).unwrap();
    assert_eq!(schemes.iter().map(|s| (s.name.as_str(), s.palette[1][0])).collect::<Vec<_>>(), [("A", 255), ("B", 0xee)]);
    assert!(noted(&schemes[0], "is missing"));
}

#[test]
fn words_for_colours() {
    let alacritty = "[colors.primary]\nbackground = '#000000'\nforeground = '#eeeeee'\n[colors.cursor]\ncursor = 'CellForeground'\ntext = 'CellBackground'\n[colors.selection]\nbackground = '#333333'\ntext = 'CellForeground'\n[colors.dim]\nred = '#440000'\n[[colors.indexed_colors]]\nindex = 16\ncolor = '#123456'\n[general]\nimport = ['other.toml']\n";
    let s = &import(None, alacritty.as_bytes()).unwrap()[0];
    assert_eq!((s.cursor, s.cursor_text, s.selection_background, s.selection_foreground), ([0xee; 3], None, [0x33; 3], None));
    assert_eq!((s.dim[&1], s.indexed[&16]), ([0x44, 0, 0], [0x12, 0x34, 0x56]));
    assert!(noted(s, "other.toml"));

    let kitty = "background #000\nforeground snow\ncursor none\ncursor_text_color background\nselection_background none\nselection_foreground none\ncolor1 oklch(0.62796 0.25768 29.234)\nactive_tab_background gray50\nbackground_opacity 0.8\ncolor2 nonsense\ncolor3 #333333\n";
    let s = &import(None, kitty.as_bytes()).unwrap()[0];
    assert_eq!((s.foreground, s.cursor, s.cursor_text), ([255, 250, 250], [255, 250, 250], None));
    assert_eq!((s.selection_background, s.selection_foreground), ([255, 250, 250], Some([0; 3])));
    assert_eq!((s.palette[1], s.extras["tab_active_background"], s.opacity), ([255, 0, 0], [127; 3], Some(0.8)));
    assert!(noted(s, "nonsense") && noted(s, "swaps"));
}

#[test]
fn nothing_goes_unsaid() {
    let text = "foreground #ffffff\nbackground #000000\nselection_background #000000\ncolor1 #ff0000\ncolor2 #00ff00\nsome_new_color #123456\ninclude more.conf\n";
    let s = &import(None, text.as_bytes()).unwrap()[0];
    for words in ["somenewcolor", "more.conf", "no cursor color", "bright red", "blue", "nearly the same as the background"] {
        assert!(noted(s, words), "{words}: {:?}", s.notes);
    }
    let salvaged = "[colors.primary]\nbackground = '#000000'\nforeground = '#ffffff'\nforeground = '#eeeeee'\n[colors.normal]\nred = '#ff0000'\nblue = '#0000ff'\n";
    let s = &import(None, salvaged.as_bytes()).unwrap()[0];
    assert!(s.foreground == [0xee; 3] && noted(s, "damaged TOML"), "{:?}", s.notes);
}

#[test]
fn apples_colour_spaces() {
    let file = |space: &str, numbers: &str| {
        let [r, g, b]: [&str; 3] = numbers.split(' ').collect::<Vec<_>>().try_into().unwrap();
        let color = |r: &str, g: &str, b: &str| format!("<dict>{space}<key>Red Component</key><real>{r}</real><key>Green Component</key><real>{g}</real><key>Blue Component</key><real>{b}</real></dict>");
        let text = format!("<plist><dict><key>Background Color</key>{}<key>Foreground Color</key>{}</dict></plist>", color(r, g, b), color("1", "1", "1"));
        import_as(Format::ITerm2, None, text.as_bytes()).unwrap()[0].clone()
    };
    let named = |name: &str| format!("<key>Color Space</key><string>{name}</string>");
    assert_eq!(file(&named("sRGB"), "0.5 0.25 0.125").background, [128, 64, 32]);
    // Without a space the numbers are Apple's generic ones, unless they are exactly
    // those of hexadecimal colours, which only a tool writes.
    let old = file("", "0.1168 0.1212 0.1594");
    assert!(old.background == [0x28, 0x2a, 0x36] && noted(&old, "older Apple color system"), "{old:?}");
    assert_eq!(file(&named("Calibrated"), "0.1168 0.1212 0.1594").background, [0x28, 0x2a, 0x36]);
    assert_eq!(file("", "0.1137254902 0.1215686275 0.1294117647").background, [0x1d, 0x1f, 0x21]);
    assert_eq!(file(&named("P3"), "1 0 0").background, [255, 0, 0]);
    assert_ne!(file(&named("P3"), "0.5 0.25 0.125").background, [128, 64, 32]);

    let terminal = |space| format!("<plist><dict><key>BackgroundColor</key><data>{}</data></dict></plist>", base64(&archive([35, 39, 49], space)));
    let background = |space| import_as(Format::AppleTerminal, None, terminal(space).as_bytes()).unwrap()[0].background;
    assert_eq!((background(2), background(1)), ([35, 39, 49], [0x2f, 0x34, 0x40]));
}

#[test]
fn our_own_format_goes_out_and_in() {
    for (format, text) in SAMPLES {
        for scheme in import(Some("Made Up"), &sample(*format, text)).unwrap() {
            let back = &import(None, export(&scheme).as_bytes()).unwrap()[0];
            let same = Scheme { format: scheme.format, notes: scheme.notes.clone(), chrome: scheme.chrome.clone(), ..back.clone() };
            assert_eq!(ori_theme::derive(back), ori_theme::derive(&scheme));
            assert_eq!(same, scheme, "{}", format.label());
        }
    }
    let ours = include_str!("../../../assets/themes/brutal.json");
    let s = &import(None, ours.as_bytes()).unwrap()[0];
    let edited = ours.replace("\"hover\": \"#24242e\"", "\"hover\": \"#123456\"").replace("\"border\": \"#2a2a36\"", "\"border\": \"blurple\"");
    let edited = &import(None, edited.as_bytes()).unwrap()[0];
    let (before, after) = (ori_theme::derive(s), ori_theme::derive(edited));
    assert_eq!((before.surface, after.hover, after.surface), ([0x16, 0x16, 0x1c], [0x12, 0x34, 0x56], before.surface));
    assert!(after.border != before.border && noted(edited, "blurple"));
    assert_eq!((s.format, s.name.as_str(), s.cursor, s.palette[15]), (Format::OriTerm, "Brutal", [0x6d, 0x9b, 0xe0], [0xee, 0xee, 0xef]));
}

/// The names the app reads, none of which may be missing.
#[test]
fn what_goes_out_has_all_our_format_needs() {
    let scheme = &import(None, &sample(Format::Kitty, SAMPLES[1].1)).unwrap()[0];
    let ours: serde_json::Value = serde_json::from_str(include_str!("../../../assets/themes/brutal.json")).unwrap();
    let out: serde_json::Value = serde_json::from_str(&export(scheme)).unwrap();
    for name in ["base", "surface", "hover", "border", "border_strong", "text", "text_muted", "text_bright", "accent", "danger"] {
        assert!(ours["chrome"][name].is_string() && out["chrome"][name].is_string(), "{name}");
    }
    for name in ours["terminal"].as_object().unwrap().keys() {
        assert!(!out["terminal"][name].is_null(), "{name}");
    }
}

#[test]
fn chrome_can_be_read_whatever_the_scheme() {
    let mut scheme = import(None, &sample(Format::Kitty, SAMPLES[1].1)).unwrap().remove(0);
    let steps = [0u8, 40, 80, 100, 118, 120, 128, 150, 200, 255];
    let colors: Vec<Rgb> = (0..1000).map(|i| [steps[i / 100], steps[i / 10 % 10], steps[i % 10]]).collect();
    for (i, background) in colors.iter().enumerate() {
        for step in [1, 7, 119, 500] {
            scheme.background = *background;
            scheme.foreground = colors[(i + step) % colors.len()];
            scheme.palette[1] = colors[(i * 3 + step) % colors.len()];
            scheme.palette[4] = colors[(i * 7 + step) % colors.len()];
            let before = scheme.clone();
            let c = ori_theme::derive(&scheme);
            for ground in [c.base, c.surface, c.hover] {
                for (what, text) in [("text", c.text), ("muted", c.text_muted), ("bright", c.text_bright), ("accent", c.accent), ("danger", c.danger)] {
                    let contrast = ori_theme::color::contrast(text, ground);
                    assert!(contrast >= 4.5, "{what} {text:?} on {ground:?} of {background:?}: {contrast}");
                }
            }
            assert_eq!(c.base, scheme.background);
            assert_eq!(scheme, before);
        }
    }
}
