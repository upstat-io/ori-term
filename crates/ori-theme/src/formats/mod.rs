//! Readers for the syntaxes that themes come in. Each turns a text into the same
//! kind of tree, which knows nothing of colours or terminals.

pub mod ini;
pub mod json;
pub mod keyed;
pub mod lua;
pub mod plist;
pub mod registry;
pub mod toml;
pub mod yaml;

use crate::color::{self, Color, Space};
use std::borrow::Cow;

/// Deeper trees are refused.
pub const DEPTH: usize = 32;
/// Values in one file. Copies that a file asks for count each time.
pub const MOST_NODES: usize = 400_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Node {
    #[default]
    Nothing,
    Text(String),
    /// Three numbers from 0 to 1, with their opacity.
    Color([f64; 3], f64, Space),
    List(Vec<Node>),
    Map(Vec<(String, Node)>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    /// With comments and trailing commas, and the object literals of JavaScript and Rust.
    Json,
    Plist,
    Lua,
    Toml,
    Yaml,
    /// `name = value`, with sections or without.
    Ini,
    /// `name value`
    Spaced,
    /// `*name: value`, as X has it.
    Resources,
    /// Escape sequences that set colours, or a script that prints them.
    Sequences,
}

impl Syntax {
    pub const ALL: [Self; 9] = [Self::Json, Self::Plist, Self::Lua, Self::Toml, Self::Yaml, Self::Ini, Self::Spaced, Self::Resources, Self::Sequences];

    pub fn name(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Plist => "property list",
            Self::Lua => "Lua",
            Self::Toml => "TOML",
            Self::Yaml => "YAML",
            _ => "configuration",
        }
    }

    pub fn read(self, bytes: &[u8], text: &str) -> Result<Node, String> {
        match self {
            // Their parsers may take two hundred bytes for each one they read.
            Self::Toml | Self::Yaml if text.len() > 1 << 20 => Err("the file is larger than 1 MB".into()),
            Self::Json => json::read(text),
            Self::Plist => plist::read(bytes, text),
            Self::Lua => lua::read(text),
            Self::Toml => toml::read(text),
            Self::Yaml => yaml::read(text),
            Self::Ini => ini::read(text),
            Self::Spaced => keyed::spaced(text),
            Self::Resources => keyed::resources(text),
            Self::Sequences => keyed::sequences(text),
        }
    }
}

/// Counts what a reader makes, so that a small file cannot ask for a huge tree.
#[derive(Default)]
pub struct Budget(usize);

impl Budget {
    pub fn spend(&mut self, nodes: usize) -> Result<(), String> {
        self.0 += nodes;
        if self.0 > MOST_NODES { Err("the file has too many entries".into()) } else { Ok(()) }
    }

    /// A copy, paid for before it is made.
    pub fn copy(&mut self, node: &Node) -> Result<Node, String> {
        self.spend(node.count())?;
        Ok(node.clone())
    }
}

/// How many entries a text counts for, beside the one that holds it.
fn weight(text: &str) -> usize {
    text.len() / 16
}

impl Node {
    /// What a copy costs. A long text costs more than a short one, or a file could name one
    /// thousands of times and fill the memory.
    fn count(&self) -> usize {
        1 + match self {
            Self::Text(text) => weight(text),
            Self::List(items) => items.iter().map(Self::count).sum(),
            Self::Map(entries) => entries.iter().map(|(name, n)| weight(name) + n.count()).sum(),
            Self::Nothing | Self::Color(..) => 0,
        }
    }

    /// The entries of a map, or the items of a list without names.
    pub fn children(&self) -> Vec<(Option<&str>, String, &Node)> {
        match self {
            Self::Map(entries) => entries.iter().map(|(k, n)| (Some(k.as_str()), normal(k), n)).collect(),
            Self::List(items) => items.iter().enumerate().map(|(i, n)| (None, i.to_string(), n)).collect(),
            _ => Vec::new(),
        }
    }
}

/// Names differ between terminals, and between versions of one, in case and in the
/// marks between words, never in anything that matters more.
pub fn normal(name: &str) -> String {
    name.chars().filter(|c| !matches!(c, '-' | '_' | ' ')).flat_map(char::to_lowercase).collect()
}

/// Text in whatever encoding the file's first bytes tell. PuTTY's come in UTF-16.
pub fn decode(bytes: &[u8]) -> Cow<'_, str> {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = rest.chunks_exact(2).map(|c| unit([c[0], c[1]]));
        char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect::<String>().into()
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest),
        _ => String::from_utf8_lossy(bytes),
    }
}

/// One value at the end of a path.
pub struct Leaf<'a> {
    /// The normal forms of all names on the way, with dots between.
    pub path: String,
    /// The last name as the file has it.
    pub shown: &'a str,
    pub value: Value<'a>,
}

#[derive(Clone, Copy)]
pub enum Value<'a> {
    Text(&'a str),
    Color(Color),
}

/// All values of a tree in the order of their paths.
pub struct Index<'a> {
    pub leaves: Vec<Leaf<'a>>,
    /// Something the person should know about all colours.
    pub note: Option<&'static str>,
}

/// Longer paths are no names of ours.
const LONGEST_PATH: usize = 200;

impl<'a> Index<'a> {
    pub fn new(tree: &'a Node) -> Self {
        let mut found = Vec::new();
        walk(tree, String::new(), "", 0, &mut found);
        // iTerm2 once stored colours without saying in which space, and that was
        // Apple's generic one. Tools that write its files from ordinary hexadecimal
        // colours leave the space out too, and are told by numbers that are all whole
        // steps of 255. No colour picker gives such numbers throughout.
        let whole = found.iter().all(|(leaf, unsaid)| match (unsaid, &leaf.value) {
            (Some(parts), _) => parts.iter().all(|p| (p * 255.0 - (p * 255.0).round()).abs() < 0.02),
            _ => true,
        });
        let unsaid = found.iter().any(|(_, unsaid)| unsaid.is_some());
        let mut leaves: Vec<Leaf> = Vec::with_capacity(found.len());
        for (mut leaf, unsaid) in found {
            if let (Some(parts), Value::Color(color)) = (unsaid, &mut leaf.value) {
                color.rgb = color::from_components(parts, if whole { Space::Srgb } else { Space::Generic });
            }
            leaves.push(leaf);
        }
        // Stable, so that of two with one name the later still comes last.
        leaves.sort_by(|a, b| a.path.cmp(&b.path));
        let note = (unsaid && !whole).then_some("The file uses an older Apple color system. The colors were converted to look the same here.");
        Self { leaves, note }
    }

    /// Where a path is. The last of several wins, as in the terminals.
    pub fn find(&self, path: &str) -> Option<usize> {
        let end = self.leaves.partition_point(|l| l.path.as_str() <= path);
        end.checked_sub(1).filter(|i| self.leaves[*i].path == path)
    }

    /// All whose path begins so.
    pub fn under(&self, start: &str) -> std::ops::Range<usize> {
        let first = self.leaves.partition_point(|l| l.path.as_str() < start);
        let count = self.leaves[first..].partition_point(|l| l.path.starts_with(start));
        first..first + count
    }
}

type Found<'a> = (Leaf<'a>, Option<[f64; 3]>);

fn walk<'a>(node: &'a Node, path: String, shown: &'a str, depth: usize, into: &mut Vec<Found<'a>>) {
    if path.len() > LONGEST_PATH || depth > DEPTH || into.len() >= MOST_NODES {
        return;
    }
    let mut leaf = |value, unsaid| into.push((Leaf { path: path.clone(), shown, value }, unsaid));
    let join = |name: &str| if path.is_empty() { name.to_string() } else { format!("{path}.{name}") };
    match node {
        Node::Nothing => {}
        Node::Text(text) => leaf(Value::Text(text), None),
        Node::Color(parts, alpha, space) => leaf(Value::Color(Color { rgb: color::from_components(*parts, *space), alpha: *alpha }), None),
        Node::Map(entries) => {
            if let Some((parts, alpha, space)) = components(entries) {
                let rgb = color::from_components(parts, space.unwrap_or(Space::Srgb));
                return leaf(Value::Color(Color { rgb, alpha }), space.is_none().then_some(parts));
            }
            for (name, inner) in entries {
                if name.len() <= LONGEST_PATH {
                    walk(inner, join(&normal(name)), name, depth + 1, into);
                }
            }
        }
        Node::List(items) => {
            for (i, item) in items.iter().enumerate() {
                // A list of numbered or named colours is a map in other words.
                match numbered(item) {
                    Some((name, color)) if name.len() <= LONGEST_PATH => walk(color, join(&normal(name)), name, depth + 1, into),
                    _ => walk(item, join(&i.to_string()), shown, depth + 1, into),
                }
            }
        }
    }
}

fn entry<'a>(entries: &'a [(String, Node)], name: &str) -> Option<&'a Node> {
    entries.iter().find(|(k, _)| normal(k) == name).map(|(_, n)| n)
}

fn numbered(item: &Node) -> Option<(&str, &Node)> {
    let Node::Map(entries) = item else { return None };
    match entry(entries, "index").or_else(|| entry(entries, "terminalmapping"))? {
        Node::Text(name) => Some((name, entry(entries, "color")?)),
        _ => None,
    }
}

/// iTerm2's way of writing a colour. No space means that the file names none that
/// can be relied on.
fn components(entries: &[(String, Node)]) -> Option<([f64; 3], f64, Option<Space>)> {
    if entries.len() < 3 || entries.len() > 8 {
        return None;
    }
    let number = |name: &str| match entry(entries, name)? {
        Node::Text(text) => text.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    };
    let parts = [number("redcomponent")?, number("greencomponent")?, number("bluecomponent")?];
    let space = match entry(entries, "colorspace") {
        Some(Node::Text(space)) => match normal(space).as_str() {
            "srgb" => Some(Space::Srgb),
            "p3" | "displayp3" => Some(Space::DisplayP3),
            _ => None,
        },
        _ => None,
    };
    Some((parts, number("alphacomponent").unwrap_or(1.0).clamp(0.0, 1.0), space))
}
