//! The formats, each as a table: in which syntaxes it comes, where in the file a
//! scheme can be, and what its names mean. Names are in the form `normal` gives them:
//! small letters, without `-`, `_` and spaces, with a dot between levels.
//!
//! A format that is missing here needs an entry and no code.

use super::Syntax;
use crate::scheme::{Shade, Slot};

pub struct Layout {
    pub format: Format,
    pub label: &'static str,
    /// Words in a file's name or path, or its ending, that speak for this format when
    /// others fit as well.
    pub hints: &'static [&'static str],
    pub syntaxes: &'static [Syntax],
    pub roots: &'static [Root],
    pub rows: &'static [&'static [Row]],
}

/// Where a scheme can be. `*` is any name; one that has no colours is no scheme.
pub struct Root {
    pub path: &'static str,
    /// What ends the names here, when light and dark share one level.
    pub suffix: &'static str,
    pub shade: Option<Shade>,
}

pub enum Row {
    /// A name and what it means. Of several for one meaning the first that is there counts.
    One(&'static str, Slot),
    /// Stands in for something missing, which the person is told.
    Or(&'static str, Slot),
    /// Eight names with one of these words for `{}`, and the number of the first.
    Eight(&'static str, &'static [&'static str; 8], u8, fn(u8) -> Slot),
    /// Names with a number for `{}`, and the number that means colour 0.
    Number(&'static str, u8, fn(u8) -> Slot),
    /// A list, or a text that holds one, and the number of its first colour.
    List(&'static str, u8, fn(u8) -> Slot),
    /// Two colours in one text.
    Pair(&'static str, Slot, Slot),
    /// Red, green and blue under names of their own, of 16 bits each.
    Parts(&'static str, Slot),
    /// Any name below this one.
    Extras(&'static str),
    /// Whether the program shows bold text in the colour that it has for that. The name of its
    /// switch, or none; the state of it in which it does; and whether it does without a word on it.
    Bold(&'static str, bool, bool),
}

use Format as F;
use Row::{Bold, Eight, Extras, List, Number, One, Or, Pair, Parts};
use Slot::*;
use Syntax::{Ini, Json, Lua, Plist, Resources, Sequences, Spaced, Toml, Yaml};

const COLORS: &[&str; 8] = &["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
const PURPLE: &[&str; 8] = &["black", "red", "green", "yellow", "blue", "purple", "cyan", "white"];

const fn at(path: &'static str) -> Root {
    Root { path, suffix: "", shade: None }
}

const fn light(path: &'static str) -> Root {
    Root { path, suffix: "", shade: Some(Shade::Light) }
}

const fn dark(path: &'static str) -> Root {
    Root { path, suffix: "", shade: Some(Shade::Dark) }
}

const fn ending(path: &'static str, suffix: &'static str, shade: Shade) -> Root {
    Root { path, suffix, shade: Some(shade) }
}

/// Names that many formats share.
const PLAIN: &[Row] = &[One("foreground", Foreground), One("background", Background)];
const NAMED: &[Row] = &[One("name", Name), One("author", Author)];
const NORMAL_BRIGHT_DIM: &[Row] =
    &[Eight("normal.{}", COLORS, 0, Indexed), Eight("bright.{}", COLORS, 8, Indexed), Eight("dim.{}", COLORS, 0, Dim)];
const COLOR_N: &[Row] = &[Number("color{}", 0, Indexed)];

const ITERM: &[Row] = &[
    Number("ansi{}color", 0, Indexed),
    One("foregroundcolor", Foreground),
    One("backgroundcolor", Background),
    One("cursorcolor", Cursor),
    One("cursortextcolor", CursorText),
    One("selectioncolor", SelectionBackground),
    One("selectedtextcolor", SelectionForeground),
    One("boldcolor", Extra("bold")),
    One("linkcolor", Extra("link")),
    One("underlinecolor", Extra("underline")),
    One("cursorguidecolor", Extra("cursor_guide")),
    One("badgecolor", Extra("badge")),
    One("tabcolor", Extra("tab_active_background")),
    One("matchbackgroundcolor", Extra("search_background")),
    One("transparency", Transparency),
];

const BASE16: &[Row] = &[
    One("base00", Background),
    One("base05", Foreground),
    One("base05", Cursor),
    One("base02", SelectionBackground),
    One("base00", Indexed(0)),
    One("base08", Indexed(1)),
    One("base0b", Indexed(2)),
    One("base0a", Indexed(3)),
    One("base0d", Indexed(4)),
    One("base0e", Indexed(5)),
    One("base0c", Indexed(6)),
    One("base05", Indexed(7)),
    One("base03", Indexed(8)),
    One("base07", Indexed(15)),
    One("base09", Indexed(16)),
    One("base0f", Indexed(17)),
    One("base01", Indexed(18)),
    One("base02", Indexed(19)),
    One("base04", Indexed(20)),
    One("base06", Indexed(21)),
    One("name", Name),
    One("scheme", Name),
    One("author", Author),
    One("variant", Slot::Shade),
];

const BASE24: &[Row] = &[
    One("base12", Indexed(9)),
    One("base14", Indexed(10)),
    One("base13", Indexed(11)),
    One("base16", Indexed(12)),
    One("base17", Indexed(13)),
    One("base15", Indexed(14)),
    One("base10", Extra("background_darker")),
    One("base11", Extra("background_darkest")),
];

const MINTTY: &[Row] = &[
    One("foregroundcolour", Foreground),
    One("backgroundcolour", Background),
    One("cursorcolour", Cursor),
    One("highlightbackgroundcolour", SelectionBackground),
    One("highlightforegroundcolour", SelectionForeground),
    Eight("{}", COLORS, 0, Indexed),
    Eight("bold{}", COLORS, 8, Indexed),
    One("boldcolour", Extra("bold")),
    One("underlinecolour", Extra("underline")),
    One("hovercolour", Extra("link")),
    One("searchforegroundcolour", Extra("search_foreground")),
    One("searchbackgroundcolour", Extra("search_background")),
    One("themefile", Elsewhere),
    One("themedark", Elsewhere),
];

/// GNOME Terminal, MATE's, and elementary's and Guake with shorter names.
const GNOME: &[Row] = &[
    One("foregroundcolor", Foreground),
    One("backgroundcolor", Background),
    One("foreground", Foreground),
    One("background", Background),
    List("palette", 0, Indexed),
    One("cursorbackgroundcolor", Cursor),
    One("cursorforegroundcolor", CursorText),
    One("cursorcolor", Cursor),
    One("highlightbackgroundcolor", SelectionBackground),
    One("highlightforegroundcolor", SelectionForeground),
    One("boldcolor", Extra("bold")),
    Bold("boldcolorsameasfg", false, false),
    One("backgroundtransparencypercent", Transparency),
    One("visiblename", Name),
    One("name", Name),
];

macro_rules! layouts {
    ($($format:ident $label:literal, [$($hint:literal),*], [$($syntax:expr),*], [$($root:expr),*], [$($rows:expr),* $(,)?];)*) => {
        /// The programs whose themes can be read.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Format { $($format),* }

        /// In this order when nothing else decides.
        pub const LAYOUTS: &[Layout] = &[$(Layout {
            format: F::$format,
            label: $label,
            hints: &[$($hint),*],
            syntaxes: &[$($syntax),*],
            roots: &[$($root),*],
            rows: &[$($rows),*],
        }),*];
    };
}

layouts! {
    OriTerm "Ori Term", ["ori"], [Json], [at("terminal")], [PLAIN, NAMED, &[
        One("cursor", Cursor),
        One("cursortext", CursorText),
        One("selectionbackground", SelectionBackground),
        One("selectionforeground", SelectionForeground),
        List("palette", 0, Indexed),
        Number("indexed.{}", 0, Indexed),
        Number("dim.{}", 0, Dim),
        One("opacity", Opacity),
        One("variant", Slot::Shade),
        Extras("extras"),
    ]];

    Kitty "kitty", ["kitty", ".conf"], [Spaced], [at("")], [PLAIN, COLOR_N, &[
        One("cursor", Cursor),
        One("cursortextcolor", CursorText),
        One("selectionbackground", SelectionBackground),
        One("selectionforeground", SelectionForeground),
        One("activetabforeground", Extra("tab_active_foreground")),
        One("activetabbackground", Extra("tab_active_background")),
        One("inactivetabforeground", Extra("tab_inactive_foreground")),
        One("inactivetabbackground", Extra("tab_inactive_background")),
        One("tabbarbackground", Extra("tab_bar_background")),
        One("tabbarmargincolor", Extra("tab_bar_margin")),
        One("activebordercolor", Extra("border_active")),
        One("inactivebordercolor", Extra("border")),
        One("bellbordercolor", Extra("bell")),
        One("visualbellcolor", Extra("bell")),
        One("urlcolor", Extra("link")),
        One("scrollbarhandlecolor", Extra("scrollbar")),
        One("waylandtitlebarcolor", Extra("titlebar_background")),
        One("macostitlebarcolor", Extra("titlebar_background")),
        One("mark1foreground", Extra("mark1_foreground")),
        One("mark1background", Extra("mark1_background")),
        One("mark2foreground", Extra("mark2_foreground")),
        One("mark2background", Extra("mark2_background")),
        One("mark3foreground", Extra("mark3_foreground")),
        One("mark3background", Extra("mark3_background")),
        One("backgroundopacity", Opacity),
        One("include", Elsewhere),
        One("globinclude", Elsewhere),
        One("envinclude", Elsewhere),
        One("geninclude", Elsewhere),
    ]];

    Ghostty "Ghostty", ["ghostty"], [Ini], [at("")], [PLAIN, &[
        Number("palette.{}", 0, Indexed),
        One("cursorcolor", Cursor),
        One("cursortext", CursorText),
        One("selectionbackground", SelectionBackground),
        One("selectionforeground", SelectionForeground),
        One("boldcolor", Extra("bold")),
        Bold("", true, true),
        One("splitdividercolor", Extra("border")),
        One("unfocusedsplitfill", Extra("split_inactive")),
        One("windowtitlebarbackground", Extra("titlebar_background")),
        One("windowtitlebarforeground", Extra("titlebar_foreground")),
        One("searchforeground", Extra("search_foreground")),
        One("searchbackground", Extra("search_background")),
        One("searchselectedforeground", Extra("search_active_foreground")),
        One("searchselectedbackground", Extra("search_active_background")),
        One("backgroundopacity", Opacity),
        One("theme", Elsewhere),
        One("configfile", Elsewhere),
    ]];

    Alacritty "Alacritty", ["alacritty"], [Toml, Yaml, Ini], [at("colors"), at("schemes.*"), at("colorschemes.*")], [NORMAL_BRIGHT_DIM, &[
        One("primary.foreground", Foreground),
        One("primary.background", Background),
        One("cursor.cursor", Cursor),
        One("cursor.text", CursorText),
        One("selection.background", SelectionBackground),
        One("selection.text", SelectionForeground),
        Number("indexedcolors.{}", 0, Indexed),
        One("primary.brightforeground", Extra("bold")),
        Bold("*drawboldtextwithbrightcolors", true, false),
        One("primary.dimforeground", Extra("dim_foreground")),
        One("vimodecursor.cursor", Extra("copy_mode_cursor")),
        One("vimodecursor.text", Extra("copy_mode_cursor_text")),
        One("search.matches.foreground", Extra("search_foreground")),
        One("search.matches.background", Extra("search_background")),
        One("search.focusedmatch.foreground", Extra("search_active_foreground")),
        One("search.focusedmatch.background", Extra("search_active_background")),
        One("hints.start.foreground", Extra("hint_foreground")),
        One("hints.start.background", Extra("hint_background")),
        One("footerbar.foreground", Extra("status_bar_foreground")),
        One("footerbar.background", Extra("status_bar_background")),
        One("/window.opacity", Opacity),
        One("/backgroundopacity", Opacity),
        One("/import", Elsewhere),
        One("/general.import", Elsewhere),
    ]];

    Foot "foot", ["foot"], [Ini], [dark("colorsdark"), light("colorslight"), at("colors"), at("colors2")], [PLAIN, &[
        Number("regular{}", 0, Indexed),
        // `bright0` is colour 8, and so on.
        Eight("bright{}", &["0", "1", "2", "3", "4", "5", "6", "7"], 8, Indexed),
        Number("dim{}", 0, Dim),
        Number("{}", 0, Indexed),
        Pair("cursor", CursorText, Cursor),
        Pair("/cursor.color", CursorText, Cursor),
        One("selectionbackground", SelectionBackground),
        One("selectionforeground", SelectionForeground),
        One("urls", Extra("link")),
        One("flash", Extra("bell")),
        Pair("jumplabels", Extra("hint_foreground"), Extra("hint_background")),
        Pair("searchboxmatch", Extra("search_foreground"), Extra("search_background")),
        Pair("searchboxnomatch", Extra("search_none_foreground"), Extra("search_none_background")),
        Pair("scrollbackindicator", Extra("status_bar_foreground"), Extra("status_bar_background")),
        One("alpha", Opacity),
        One("/include", Elsewhere),
        One("/main.include", Elsewhere),
    ]];

    WezTerm "WezTerm", ["wezterm"], [Toml, Lua, Ini], [
        at("colors"), dark("dark.colors"), light("light.colors"), at("colorschemes.*"), dark("dark.colorschemes.*"), at(""), dark("dark"), light("light"), at("*")
    ], [PLAIN, NAMED, &[
        List("ansi", 0, Indexed),
        List("brights", 8, Indexed),
        Number("indexed.{}", 0, Indexed),
        One("cursorbg", Cursor),
        One("cursorfg", CursorText),
        One("cursorborder", Extra("cursor_border")),
        One("selectionbg", SelectionBackground),
        One("selectionfg", SelectionForeground),
        One("scrollbarthumb", Extra("scrollbar")),
        One("split", Extra("border")),
        One("visualbell", Extra("bell")),
        One("composecursor", Extra("compose_cursor")),
        One("tabbar.background", Extra("tab_bar_background")),
        One("tabbar.activetab.bgcolor", Extra("tab_active_background")),
        One("tabbar.activetab.fgcolor", Extra("tab_active_foreground")),
        One("tabbar.inactivetab.bgcolor", Extra("tab_inactive_background")),
        One("tabbar.inactivetab.fgcolor", Extra("tab_inactive_foreground")),
        One("tabbar.inactivetabhover.bgcolor", Extra("tab_hover_background")),
        One("tabbar.inactivetabhover.fgcolor", Extra("tab_hover_foreground")),
        One("tabbar.newtab.bgcolor", Extra("tab_new_background")),
        One("tabbar.newtab.fgcolor", Extra("tab_new_foreground")),
        One("tabbar.newtabhover.bgcolor", Extra("tab_new_hover_background")),
        One("tabbar.newtabhover.fgcolor", Extra("tab_new_hover_foreground")),
        One("tabbar.inactivetabedge", Extra("tab_border")),
        One("metadata.name", Name),
        One("metadata.author", Author),
        One("/windowbackgroundopacity", Opacity),
        One("/colorscheme", Elsewhere),
    ]];

    WindowsTerminal "Windows Terminal", ["windowsterminal"], [Json], [at("schemes.*"), at(""), at("*")], [PLAIN, NAMED, &[
        Eight("{}", PURPLE, 0, Indexed),
        Eight("bright{}", PURPLE, 8, Indexed),
        // Tools built on xterm.js use the same shape with these names.
        Eight("{}", COLORS, 0, Indexed),
        Eight("bright{}", COLORS, 8, Indexed),
        One("cursorcolor", Cursor),
        One("cursor", Cursor),
        One("cursoraccent", CursorText),
        One("selectionbackground", SelectionBackground),
        One("selection", SelectionBackground),
        One("selectionforeground", SelectionForeground),
    ]];

    ITerm2 "iTerm2", ["iterm", ".itermcolors"], [Plist, Json], [
        ending("", "(dark)", Shade::Dark), ending("", "(light)", Shade::Light), at(""),
        ending("profiles.*", "(dark)", Shade::Dark), ending("profiles.*", "(light)", Shade::Light), at("profiles.*"),
        ending("newbookmarks.*", "(dark)", Shade::Dark), ending("newbookmarks.*", "(light)", Shade::Light), at("newbookmarks.*"),
        ending("customcolorpresets.*", "(dark)", Shade::Dark), ending("customcolorpresets.*", "(light)", Shade::Light), at("customcolorpresets.*"),
        at("*")
    ], [ITERM, &[One("name", Name), Bold("usebrightbold", true, true)]];

    AppleTerminal "Terminal (macOS)", [".terminal"], [Plist], [at(""), at("windowsettings.*")], [&[
        Eight("ansi{}color", COLORS, 0, Indexed),
        Eight("ansibright{}color", COLORS, 8, Indexed),
        // As a plug-in had it before the program could do it itself.
        Eight("{}colour", COLORS, 0, Indexed),
        Eight("bright{}colour", COLORS, 8, Indexed),
        One("textcolor", Foreground),
        One("backgroundcolor", Background),
        One("cursorcolor", Cursor),
        One("cursortextcolor", CursorText),
        One("selectioncolor", SelectionBackground),
        One("textboldcolor", Extra("bold")),
        Bold("", true, true),
        One("name", Name),
    ]];

    Warp "Warp", ["warp"], [Yaml], [at("")], [PLAIN, NAMED, &[
        Eight("terminalcolors.normal.{}", COLORS, 0, Indexed),
        Eight("terminalcolors.bright.{}", COLORS, 8, Indexed),
        One("cursor", Cursor),
        Or("accent", Cursor),
        Or("background.top", Background),
        Or("background.left", Background),
        One("accent", Extra("accent")),
        Or("accent.left", Extra("accent")),
        Or("accent.top", Extra("accent")),
        One("details", Slot::Shade),
        One("backgroundimage.path", Elsewhere),
    ]];

    Konsole "Konsole", ["konsole", ".colorscheme"], [Ini], [at("")], [&[
        One("foreground.color", Foreground),
        One("background.color", Background),
        Number("color{}.color", 0, Indexed),
        Eight("color{}intense.color", &["0", "1", "2", "3", "4", "5", "6", "7"], 8, Indexed),
        Number("color{}faint.color", 0, Dim),
        One("foregroundintense.color", Extra("bold")),
        Bold("", true, true),
        One("backgroundintense.color", Extra("background_bold")),
        One("foregroundfaint.color", Extra("dim_foreground")),
        One("backgroundfaint.color", Extra("background_dim")),
        One("general.description", Name),
        One("general.opacity", Opacity),
    ]];

    Ptyxis "Ptyxis", ["ptyxis", ".palette"], [Ini], [light("light"), dark("dark"), at("palette")], [PLAIN, COLOR_N, &[
        One("cursor", Cursor),
        One("cursorbackground", Cursor),
        One("cursorforeground", CursorText),
        One("titlebarforeground", Extra("titlebar_foreground")),
        One("titlebarbackground", Extra("titlebar_background")),
        One("bellforeground", Extra("bell_foreground")),
        One("bellbackground", Extra("bell")),
        One("remoteforeground", Extra("remote_foreground")),
        One("remotebackground", Extra("remote_background")),
        One("superuserforeground", Extra("superuser_foreground")),
        One("superuserbackground", Extra("superuser_background")),
        One("/palette.name", Name),
    ]];

    Tilix "Tilix", ["tilix"], [Json], [at("")], [NAMED, &[
        One("foregroundcolor", Foreground),
        One("backgroundcolor", Background),
        List("palette", 0, Indexed),
        One("cursorbackgroundcolor", Cursor),
        One("cursorforegroundcolor", CursorText),
        One("highlightbackgroundcolor", SelectionBackground),
        One("highlightforegroundcolor", SelectionForeground),
        One("badgecolor", Extra("badge")),
        One("boldcolor", Extra("bold")),
        Bold("useboldcolor", true, false),
        One("backgroundtransparencypercent", Transparency),
    ]];

    Terminator "Terminator", ["terminator"], [Ini], [at("profiles.*"), at("*")], [&[
        One("foregroundcolor", Foreground),
        One("backgroundcolor", Background),
        One("cursorcolor", Cursor),
        One("cursorbgcolor", Cursor),
        One("cursorfgcolor", CursorText),
        One("selectionbackgroundcolor", SelectionBackground),
        One("selectionforegroundcolor", SelectionForeground),
        List("palette", 0, Indexed),
        One("backgrounddarkness", Opacity),
    ]];

    GnomeTerminal "GNOME Terminal", ["gnome", "dconf", "mate"], [Ini], [at("*"), at("")], [GNOME];

    Xfce "Xfce Terminal", ["xfce", ".theme", "terminalrc"], [Ini], [at("scheme"), at("configuration"), at("")], [&[
        One("colorforeground", Foreground),
        One("colorbackground", Background),
        One("colorcursor", Cursor),
        One("colorcursorforeground", CursorText),
        One("colorselectionbackground", SelectionBackground),
        One("colorselection", SelectionForeground),
        One("colorbold", Extra("bold")),
        Bold("colorboldusedefault", false, false),
        One("tabactivitycolor", Extra("tab_activity")),
        List("colorpalette", 0, Indexed),
        Number("colorpalette{}", 1, Indexed),
        One("name", Name),
    ]];

    Rio "Rio", ["rio"], [Toml, Ini], [at("colors")], [PLAIN, &[
        Eight("{}", COLORS, 0, Indexed),
        Eight("light{}", COLORS, 8, Indexed),
        Eight("dim{}", COLORS, 0, Dim),
        One("cursor", Cursor),
        One("vicursor", Extra("copy_mode_cursor")),
        One("selectionbackground", SelectionBackground),
        One("selectionforeground", SelectionForeground),
        One("lightforeground", Extra("bold")),
        Bold("*drawboldtextwithlightcolors", true, false),
        One("dimforeground", Extra("dim_foreground")),
        One("tabs", Extra("tab_inactive_background")),
        One("tabsforeground", Extra("tab_inactive_foreground")),
        One("tabsactive", Extra("tab_active_background")),
        One("tabsactiveforeground", Extra("tab_active_foreground")),
        One("tabsactivehighlight", Extra("accent")),
        One("bar", Extra("tab_bar_background")),
        One("split", Extra("border")),
        One("splitactive", Extra("border_active")),
        One("searchmatchbackground", Extra("search_background")),
        One("searchmatchforeground", Extra("search_foreground")),
        One("searchfocusedmatchbackground", Extra("search_active_background")),
        One("searchfocusedmatchforeground", Extra("search_active_foreground")),
        One("hintforeground", Extra("hint_foreground")),
        One("hintbackground", Extra("hint_background")),
        One("/window.opacity", Opacity),
        One("/theme", Elsewhere),
        One("/adaptivetheme.light", Elsewhere),
        One("/adaptivetheme.dark", Elsewhere),
    ]];

    Tabby "Tabby", ["tabby", "terminus"], [Yaml], [at("terminal.customcolorschemes.*"), at("terminal.colorscheme"), light("terminal.lightcolorscheme"), at("")], [PLAIN, NAMED, &[
        List("colors", 0, Indexed),
        One("cursor", Cursor),
        One("cursoraccent", CursorText),
        One("selection", SelectionBackground),
        One("selectionforeground", SelectionForeground),
    ]];

    Hyper "Hyper", ["hyper", ".js"], [Json], [at("*.config"), at("config"), at("*"), at("")], [&[
        One("foregroundcolor", Foreground),
        One("backgroundcolor", Background),
        One("cursorcolor", Cursor),
        One("cursoraccentcolor", CursorText),
        One("selectioncolor", SelectionBackground),
        One("bordercolor", Extra("border")),
        Eight("colors.{}", COLORS, 0, Indexed),
        Eight("colors.light{}", COLORS, 8, Indexed),
        List("colors", 0, Indexed),
        One("name", Name),
    ]];

    Mintty "mintty", ["mintty", "minttyrc", "wsltty"], [Ini], [at("")], [MINTTY, &[Bold("boldascolour", true, true)]];

    MobaXterm "MobaXterm", ["mobaxterm"], [Ini], [at("colors")], [MINTTY];

    Putty "PuTTY", ["putty", "kitty", ".reg"], [Ini], [at("*"), at("")], [&[
        One("colour0", Foreground),
        One("colour1", Extra("bold")),
        Bold("boldascolour", true, true),
        One("colour2", Background),
        One("colour3", Extra("background_bold")),
        One("colour4", CursorText),
        One("colour5", Cursor),
        One("colour6", Indexed(0)),
        One("colour7", Indexed(8)),
        One("colour8", Indexed(1)),
        One("colour9", Indexed(9)),
        One("colour10", Indexed(2)),
        One("colour11", Indexed(10)),
        One("colour12", Indexed(3)),
        One("colour13", Indexed(11)),
        One("colour14", Indexed(4)),
        One("colour15", Indexed(12)),
        One("colour16", Indexed(5)),
        One("colour17", Indexed(13)),
        One("colour18", Indexed(6)),
        One("colour19", Indexed(14)),
        One("colour20", Indexed(7)),
        One("colour21", Indexed(15)),
    ]];

    WindowsConsole "Windows console", ["colortool", "console"], [Ini], [at("*"), at("")], [&[
        // Windows counts in the order blue, green, red.
        Eight("colortable0{}", &["0", "4", "2", "6", "1", "5", "3", "7"], 0, Indexed),
        Eight("colortable{}", &["08", "12", "10", "14", "09", "13", "11", "15"], 8, Indexed),
        One("defaultforeground", Foreground),
        One("defaultbackground", Background),
        One("cursorcolor", Cursor),
        // The files of ColorTool.
        Eight("table.dark{}", COLORS, 0, Indexed),
        Eight("table.bright{}", COLORS, 8, Indexed),
        One("screen.foreground", Foreground),
        One("screen.background", Background),
        One("info.name", Name),
        One("info.author", Author),
    ]];

    Termux "Termux", ["termux", ".properties"], [Ini], [at("")], [PLAIN, COLOR_N, &[
        One("cursor", Cursor),
        // Other programs with the same plain names.
        One("bgcolor", Background),
        One("fgcolor", Foreground),
        One("highlightbgcolor", SelectionBackground),
        One("highlightfgcolor", SelectionForeground),
    ]];

    Remmina "Remmina or Termite", ["remmina", "termite", ".colors"], [Ini], [at("colors"), at("sshcolors")], [PLAIN, COLOR_N, &[
        One("cursor", Cursor),
        One("cursorforeground", CursorText),
        One("highlight", SelectionBackground),
        One("highlightforeground", SelectionForeground),
        One("foregroundbold", Extra("bold")),
        One("colorbd", Extra("bold")),
        Bold("", true, true),
    ]];

    LxTerminal "LXTerminal", ["lxterminal"], [Ini], [at("general"), at("")], [&[
        One("fgcolor", Foreground),
        One("bgcolor", Background),
        Number("palettecolor{}", 0, Indexed),
        One("colorpreset", Name),
    ]];

    Tilda "Tilda", ["tilda"], [Ini], [at("")], [&[
        List("palette", 0, Indexed),
        Parts("text", Foreground),
        Parts("back", Background),
        Parts("cursor", Cursor),
    ]];

    Xresources "X resources", ["xresources", "xdefaults", "xrdb", "urxvt", "xterm"], [Resources], [at("")], [PLAIN, COLOR_N, ITERM, &[
        One("cursorcolor2", CursorText),
        One("highlightcolor", SelectionBackground),
        One("highlighttextcolor", SelectionForeground),
        One("colorbd", Extra("bold")),
        Bold("colorbdmode", true, false),
        One("colorul", Extra("underline")),
        One("bordercolor", Extra("border")),
        One("include", Elsewhere),
    ]];

    Base16 "base16", ["base16", "tinted"], [Yaml, Json], [at("palette"), at("")], [BASE16];

    Base24 "base24", ["base24"], [Yaml, Json], [at("palette"), at("")], [BASE24, BASE16];

    VsCode "Visual Studio Code", ["vscode", "code"], [Json], [
        at("colors"), at("workbench.colorcustomizations"), at("workbench.colorcustomizations.*"), at("")
    ], [&[
        Eight("terminal.ansi{}", COLORS, 0, Indexed),
        Eight("terminal.ansibright{}", COLORS, 8, Indexed),
        One("terminal.foreground", Foreground),
        One("terminal.background", Background),
        One("terminalcursor.foreground", Cursor),
        One("terminalcursor.background", CursorText),
        One("terminal.selectionbackground", SelectionBackground),
        One("terminal.selectionforeground", SelectionForeground),
        Or("editor.foreground", Foreground),
        Or("foreground", Foreground),
        Or("panel.background", Background),
        Or("editor.background", Background),
        Or("editorcursor.foreground", Cursor),
        Or("editor.selectionbackground", SelectionBackground),
        Or("editor.selectionforeground", SelectionForeground),
        One("terminal.border", Extra("border")),
        One("terminal.findmatchbackground", Extra("search_active_background")),
        One("terminal.findmatchhighlightbackground", Extra("search_background")),
        One("tab.activebackground", Extra("tab_active_background")),
        One("tab.activeforeground", Extra("tab_active_foreground")),
        One("tab.inactivebackground", Extra("tab_inactive_background")),
        One("tab.inactiveforeground", Extra("tab_inactive_foreground")),
        One("editorgroupheader.tabsbackground", Extra("tab_bar_background")),
        One("statusbar.background", Extra("status_bar_background")),
        One("statusbar.foreground", Extra("status_bar_foreground")),
        One("focusborder", Extra("border_active")),
        One("button.background", Extra("accent")),
        One("/name", Name),
        One("/author", Author),
        One("/type", Slot::Shade),
        One("/include", Elsewhere),
    ]];

    Gogh "Gogh", ["gogh"], [Yaml, Json, Ini], [at(""), at("*")], [PLAIN, NAMED, &[
        Number("color{}", 1, Indexed),
        One("foregroundcolor", Foreground),
        One("backgroundcolor", Background),
        One("cursorcolor", Cursor),
        One("cursor", Cursor),
        One("variant", Slot::Shade),
        One("profilename", Name),
    ]];

    CosmicTerm "COSMIC Terminal", ["cosmic", ".ron"], [Json], [at("")], [PLAIN, NAMED, NORMAL_BRIGHT_DIM, &[
        One("cursor", Cursor),
        One("brightforeground", Extra("bold")),
        One("dimforeground", Extra("dim_foreground")),
    ]];

    Contour "Contour", ["contour"], [Yaml], [at("colorschemes.*"), at("")], [NORMAL_BRIGHT_DIM, &[
        One("default.foreground", Foreground),
        One("default.background", Background),
        One("default.brightforeground", Extra("bold")),
        Bold("*drawboldtextwithbrightcolors", true, false),
        One("default.dimmedforeground", Extra("dim_foreground")),
        One("cursor.default", Cursor),
        One("cursor.text", CursorText),
        One("selection.background", SelectionBackground),
        One("selection.foreground", SelectionForeground),
        One("hyperlinkdecoration.normal", Extra("link")),
    ]];

    Pywal "pywal", ["wal"], [Json], [at("")], [&[
        One("special.foreground", Foreground),
        One("special.background", Background),
        One("special.cursor", Cursor),
        Number("colors.color{}", 0, Indexed),
    ]];

    RoyalTs "Royal TS", ["royalts", ".termcolors"], [Json], [at("colors")], [PLAIN, &[
        Eight("ansi{}", COLORS, 0, Indexed),
        Eight("ansibright{}", COLORS, 8, Indexed),
        One("cursorbackground", Cursor),
        One("cursorforeground", CursorText),
        One("selectionbackground", SelectionBackground),
        One("selectionforeground", SelectionForeground),
        One("boldforeground", Extra("bold")),
        One("boldbackground", Extra("background_bold")),
        One("/name", Name),
    ]];

    Electerm "electerm", ["electerm"], [Ini], [at("")], [&[
        Eight("terminal:{}", COLORS, 0, Indexed),
        Eight("terminal:bright{}", COLORS, 8, Indexed),
        One("terminal:foreground", Foreground),
        One("terminal:background", Background),
        One("terminal:cursor", Cursor),
        One("terminal:cursoraccent", CursorText),
        One("terminal:selection", SelectionBackground),
        One("terminal:selectionbackground", SelectionBackground),
        One("terminal:selectionforeground", SelectionForeground),
        One("primary", Extra("accent")),
        One("themename", Name),
    ]];

    Otty "Otty", ["otty"], [Toml, Ini], [at("terminal")], [PLAIN, &[
        List("palette", 0, Indexed),
        One("cursor", Cursor),
        One("cursortext", CursorText),
        One("selectionbackground", SelectionBackground),
        One("selectionforeground", SelectionForeground),
        One("/meta.name", Name),
        One("/meta.author", Author),
        One("/meta.mode", Slot::Shade),
    ]];

    Termframe "termframe", ["termframe"], [Toml, Ini], [at("theme.colors")], [PLAIN, &[
        Number("palette.{}", 0, Indexed),
        One("brightforeground", Extra("bold")),
        Bold("*boldisbright", true, false),
    ]];

    Zed "Zed", ["zed"], [Json], [at("themes.*.style"), at("style")], [&[
        Eight("terminal.ansi.{}", COLORS, 0, Indexed),
        Eight("terminal.ansi.bright{}", COLORS, 8, Indexed),
        Eight("terminal.ansi.dim{}", COLORS, 0, Dim),
        One("terminal.foreground", Foreground),
        One("terminal.background", Background),
        Or("editor.foreground", Foreground),
        Or("editor.background", Background),
        One("players.0.cursor", Cursor),
        One("players.0.selection", SelectionBackground),
        One("terminal.brightforeground", Extra("bold")),
        One("terminal.dimforeground", Extra("dim_foreground")),
        One("border", Extra("border")),
        One("name", Name),
        One("author", Author),
        One("appearance", Slot::Shade),
    ]];

    FreeBsdConsole "FreeBSD console", ["freebsd"], [Ini], [at("")], [&[
        Number("kern.vt.color.{}.rgb", 0, Indexed),
        // It has no others for text and background.
        One("kern.vt.color.7.rgb", Foreground),
        One("kern.vt.color.0.rgb", Background),
    ]];

    Sequences "escape sequences", [".sh", "sequences"], [Sequences], [at("")], [PLAIN, &[
        Number("{}", 0, Indexed),
        One("cursor", Cursor),
        One("cursortext", CursorText),
        One("selectionbackground", SelectionBackground),
        One("selectionforeground", SelectionForeground),
    ]];
}

impl Format {
    pub fn all() -> impl Iterator<Item = Self> {
        LAYOUTS.iter().map(|l| l.format)
    }

    /// Its name for the person.
    pub fn label(self) -> &'static str {
        LAYOUTS.iter().find(|l| l.format == self).map_or("", |l| l.label)
    }
}
