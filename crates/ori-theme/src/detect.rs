//! Finds which format fits a file best, and takes the schemes out by its table.

use crate::color::{self, Color};
use crate::derive::derive;
use crate::formats::registry::{Format, LAYOUTS, Layout, Root, Row};
use crate::formats::{self, Index, Node, Syntax, Value};
use crate::scheme::{Draft, Meaning, Scheme, Shade, Slot, clean, mislabeled};
use crate::{Error, MOST_BYTES};
use std::collections::HashSet;

/// Schemes taken from one file.
const MOST_SCHEMES: usize = 2000;
/// What a file whose format nobody named has to reach: four colours.
const ENOUGH: usize = 40;
/// The name of the colour for bold text among the extras, where the terminal it is from shows it.
/// `bold` is there in any case.
const BOLD_TEXT: &str = "bold_text";

pub fn read(wanted: Option<Format>, name: Option<&str>, bytes: &[u8]) -> Result<Vec<Scheme>, Error> {
    if bytes.len() > MOST_BYTES {
        return Err(Error::TooBig);
    }
    let text = formats::decode(bytes);
    // Pictures and programs lie in the folders of themes too.
    if text.contains('\0') && !bytes.starts_with(b"bplist00") {
        return Err(Error::NoColors { hint: None });
    }
    let layouts: Vec<&'static Layout> = LAYOUTS.iter().filter(|l| wanted.is_none_or(|w| w == l.format)).collect();
    let (mut trees, mut problems) = (Vec::new(), Vec::new());
    for syntax in Syntax::ALL {
        if !layouts.iter().any(|l| l.syntaxes.contains(&syntax)) {
            continue;
        }
        match syntax.read(bytes, &text) {
            Ok(tree) => {
                trees.push((syntax, tree));
                // These two are never something else as well.
                if matches!(syntax, Syntax::Json | Syntax::Plist) {
                    break;
                }
            }
            Err(why) => problems.push((syntax, clean(&why))),
        }
    }

    let hint = name.unwrap_or_default().to_lowercase();
    let words: Vec<&str> = hint.split(|c: char| !c.is_alphanumeric()).map(|w| w.trim_end_matches(|c: char| c.is_ascii_digit())).collect();
    let speaks = |layout: &Layout| layout.hints.iter().any(|h| if h.starts_with('.') { hint.ends_with(h) } else { words.contains(h) });
    let mut best: Option<(usize, &Layout, Syntax, Index, &Node)> = None;
    for (syntax, tree) in &trees {
        let index = Index::new(tree);
        let mut winner = None;
        for layout in layouts.iter().filter(|l| l.syntaxes.contains(syntax)) {
            let places = places(layout, tree, 64);
            let scores = places.iter().map(|p| found(layout, &index, p)).filter(|f| wanted.is_some() || whole(f)).map(|f| score(&f));
            let colors = scores.max().unwrap_or_default();
            // The name of a file decides between equals and nothing more.
            let score = colors * 2 + speaks(layout) as usize;
            if colors > 0 && winner.is_none_or(|(most, _)| score > most) {
                winner = Some((score, *layout));
            }
        }
        if let Some((score, layout)) = winner
            && best.as_ref().is_none_or(|b| score > b.0)
        {
            best = Some((score, layout, *syntax, index, tree));
        }
    }

    let least = if wanted.is_some() { 1 } else { ENOUGH };
    let Some((_, layout, syntax, index, tree)) = best.filter(|b| b.0 / 2 >= least) else {
        let likely: Vec<&Layout> = layouts.into_iter().filter(|l| wanted.is_some() || speaks(l)).collect();
        return Err(failure(wanted, &hint, &text, &problems, &trees, &likely));
    };
    let mut schemes = schemes(layout, &index, tree, least, name, &text);
    if syntax == Syntax::Ini && layout.syntaxes[0] != Syntax::Ini
        && let Some((broken, why)) = problems.iter().find(|(s, _)| *s == layout.syntaxes[0])
    {
        for scheme in &mut schemes {
            scheme.notes.insert(0, format!("The file is damaged {} ({why}), so colors were read line by line where possible.", broken.name()));
        }
    }
    if layout.format == Format::OriTerm {
        for scheme in &mut schemes {
            for (name, _) in derive(scheme).named() {
                let leaf = index.find(&format!("chrome.{}", formats::normal(name)));
                if let Some(Value::Text(text)) = leaf.map(|l| &index.leaves[l].value) {
                    match color::parse(text) {
                        Some(color) => drop(scheme.chrome.insert(name.into(), color.rgb)),
                        None => scheme.notes.push(format!("{:?} is not a color, so a matching color was chosen for {name}.", clean(text))),
                    }
                }
            }
        }
    }
    if schemes.is_empty() { Err(Error::NoColors { hint: None }) } else { Ok(schemes) }
}

/// What is most likely wrong, judged by what the file claims to be.
fn failure(wanted: Option<Format>, name: &str, text: &str, problems: &[(Syntax, String)], trees: &[(Syntax, Node)], likely: &[&'static Layout]) -> Error {
    let start = text.trim_start();
    let claims = |syntax: &Syntax| match syntax {
        Syntax::Json => start.starts_with('{') || name.ends_with(".json"),
        Syntax::Plist => start.starts_with("<?xml") || start.starts_with("bplist"),
        Syntax::Toml => name.ends_with(".toml"),
        Syntax::Yaml => name.ends_with(".yaml") || name.ends_with(".yml"),
        Syntax::Lua => name.ends_with(".lua"),
        _ => false,
    };
    let only = wanted.is_some() && trees.is_empty();
    if let Some((syntax, why)) = problems.iter().find(|(s, _)| claims(s)).or(problems.first().filter(|_| only)) {
        return Error::Broken { what: syntax.name(), why: why.clone() };
    }
    let named = trees.iter().find_map(|(syntax, tree)| {
        let index = Index::new(tree);
        let layouts = likely.iter().filter(|l| l.syntaxes.contains(syntax));
        layouts.flat_map(|l| places(l, tree, 8).iter().flat_map(|p| found(l, &index, p)).collect::<Vec<_>>()).find_map(|f| match (f.slot, f.given) {
            (Slot::Elsewhere, Given::Text(text)) => Some(clean(text)),
            _ => None,
        })
    });
    Error::NoColors { hint: named.filter(|n| !n.is_empty()).map(|n| format!("it only names color scheme {n:?}, whose colors are in another file or part of that app")) }
}

/// One place where a scheme may be.
struct Place<'a> {
    /// The path of it with a dot at the end, or nothing for the whole file.
    start: String,
    /// What the file calls it, if it is one of many.
    called: Option<&'a str>,
    root: &'static Root,
}

fn places<'a>(layout: &'static Layout, tree: &'a Node, most: usize) -> Vec<Place<'a>> {
    let mut all = Vec::new();
    for root in layout.roots {
        let most = all.len() + most;
        descend(tree, root, root.path, (String::new(), None), most, &mut all);
    }
    all
}

/// Names in a file may have dots themselves, so a path is not cut at them.
fn descend<'a>(node: &'a Node, root: &'static Root, path: &str, (start, called): (String, Option<&'a str>), most: usize, all: &mut Vec<Place<'a>>) {
    if path.is_empty() {
        all.push(Place { start, called, root });
        return;
    }
    for (name, normal, child) in node.children() {
        if all.len() >= most {
            return;
        }
        // Read line by line, a heading such as `[colors.primary]` is one name.
        if normal.strip_prefix(path).is_some_and(|rest| rest.starts_with('.')) {
            let start = format!("{start}{path}.");
            if all.last().is_none_or(|last| last.start != start) {
                all.push(Place { start, called, root });
            }
            continue;
        }
        let any = path.starts_with('*');
        let Some(rest) = path.strip_prefix(if any { "*" } else { &normal }) else { continue };
        if rest.is_empty() || rest.starts_with('.') {
            descend(child, root, rest.trim_start_matches('.'), (format!("{start}{normal}."), if any { name } else { called }), most, all);
        }
    }
}

#[derive(Clone)]
enum Given<'a> {
    Text(&'a str),
    Color(Color),
}

/// A name of the table that is in the file.
struct Match<'a> {
    slot: Slot,
    /// It stands in for another.
    instead: bool,
    leaf: usize,
    given: Given<'a>,
}

/// Everything in a place that the table knows, in the order of the table.
fn found<'a>(layout: &Layout, index: &'a Index<'a>, place: &Place) -> Vec<Match<'a>> {
    let mut all = Vec::new();
    let suffix = place.root.suffix;
    let given = |leaf: usize| match index.leaves[leaf].value {
        Value::Text(text) => Given::Text(text),
        Value::Color(color) => Given::Color(color),
    };
    let find = |name: &str| match name.strip_prefix('/') {
        Some(name) => index.find(name),
        None if suffix.is_empty() => index.find(&format!("{}{name}", place.start)),
        None => index.find(&format!("{}{name}{suffix}", place.start)).or_else(|| index.find(&format!("{}{name}", place.start))),
    };
    if !suffix.is_empty() && !index.leaves[index.under(&place.start)].iter().any(|l| l.path.ends_with(suffix)) {
        return all;
    }
    let mut push = |slot, instead, leaf, given| all.push(Match { slot, instead, leaf, given });
    // ColorTool names a colour of its list where others repeat it.
    let follow = |leaf: usize| match given(leaf) {
        Given::Text(text) if meaning(&Given::Text(text)).is_none() && text.len() < 40 => {
            let name = format!(".{}", formats::normal(text));
            index.leaves.iter().position(|l| l.path.ends_with(&name)).map_or(Given::Text(text), given)
        }
        plain => plain,
    };
    for row in layout.rows.iter().copied().flatten() {
        match row {
            Row::One(name, slot) | Row::Or(name, slot) => {
                let mut leaf = find(name);
                // What a file says of itself may be a level or two further out.
                if matches!(slot, Slot::Name | Slot::Author | Slot::Shade | Slot::Opacity | Slot::Elsewhere) && !name.starts_with('/') {
                    let mut start = place.start.trim_end_matches('.');
                    while leaf.is_none() && !start.is_empty() {
                        start = start.rfind('.').map_or("", |i| &start[..i]);
                        leaf = index.find(&if start.is_empty() { name.to_string() } else { format!("{start}.{name}") });
                    }
                }
                // Of a list of files the first will do.
                let leaf = leaf.or_else(|| (*slot == Slot::Elsewhere).then(|| find(&format!("{name}.0"))).flatten());
                if let Some(leaf) = leaf {
                    let ground = matches!(slot, Slot::Foreground | Slot::Background);
                    push(*slot, matches!(row, Row::Or(..)), leaf, if ground { follow(leaf) } else { given(leaf) });
                }
            }
            Row::Eight(pattern, words, first, slot) => {
                for (i, word) in words.iter().enumerate() {
                    if let Some(leaf) = find(&pattern.replace("{}", word)) {
                        push(slot(first + i as u8), false, leaf, given(leaf));
                    }
                }
            }
            Row::Number(pattern, zero, slot) => {
                let (before, after) = pattern.split_once("{}").unwrap_or((pattern, ""));
                let start = format!("{}{before}", place.start);
                for leaf in index.under(&start) {
                    // Of two with one name the later counts.
                    if index.leaves.get(leaf + 1).is_some_and(|next| next.path == index.leaves[leaf].path) {
                        continue;
                    }
                    let path = &index.leaves[leaf].path[start.len()..];
                    let digits = path.len() - path.trim_start_matches(|c: char| c.is_ascii_digit()).len();
                    let (number, rest) = path.split_at(digits);
                    let fits = match rest.strip_prefix(after) {
                        Some("") => suffix.is_empty() || index.find(&format!("{start}{path}{suffix}")).is_none(),
                        Some(ending) => ending == suffix,
                        None => false,
                    };
                    if fits && let Some(number) = number.parse::<u8>().ok().and_then(|n| n.checked_sub(*zero)) {
                        push(slot(number), false, leaf, given(leaf));
                    }
                }
            }
            Row::List(name, first, slot) => {
                let mut colors: Vec<(usize, Given)> = (0..=255).map_while(|i| find(&format!("{name}.{i}"))).map(|leaf| (leaf, given(leaf))).collect();
                if colors.is_empty()
                    && let Some(leaf) = find(name)
                    && let Value::Text(text) = index.leaves[leaf].value
                {
                    colors = split(text).into_iter().map(|given| (leaf, given)).collect();
                }
                for (i, (leaf, given)) in (*first..=255).zip(colors) {
                    push(slot(i), false, leaf, given);
                }
            }
            Row::Pair(name, first, second) => {
                if let Some(leaf) = find(name)
                    && let Value::Text(text) = index.leaves[leaf].value
                    && let Some((one, two)) = text.trim().split_once(char::is_whitespace)
                {
                    push(*first, false, leaf, Given::Text(one));
                    push(*second, false, leaf, Given::Text(two.trim()));
                }
            }
            Row::Parts(name, slot) => {
                let part = |part: &str| find(&format!("{name}{part}")).and_then(|leaf| match index.leaves[leaf].value {
                    Value::Text(text) => Some((leaf, wide(text)?)),
                    Value::Color(_) => None,
                });
                if let (Some((leaf, r)), Some((_, g)), Some((_, b))) = (part("red"), part("green"), part("blue")) {
                    push(*slot, false, leaf, Given::Color([r, g, b].into()));
                }
            }
            Row::Extras(_) | Row::Bold(..) => {}
        }
    }
    all
}

fn wide(text: &str) -> Option<u8> {
    // Some tools count one step too many.
    text.trim().parse::<u32>().ok().filter(|n| *n < 66_000).map(|n| ((n.min(65535) + 128) / 257) as u8)
}

/// The colours in a text such as `#000:#fff`, `['rgb(0,0,0)', '#fff']` or Tilda's
/// `{0, 0, 0, 65535, 65535, 65535}`.
fn split(text: &str) -> Vec<Given<'_>> {
    let text = text.trim().trim_start_matches("@as").trim().trim_matches(['[', ']', '{', '}']);
    let mark = [';', ':'].into_iter().find(|m| text.contains(*m)).unwrap_or(',');
    let mut inside = 0i32;
    let parts = text.split(|c| {
        inside += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        c == mark && inside <= 0
    });
    let parts: Vec<&str> = parts.map(|p| p.trim().trim_matches(['\'', '"'])).filter(|p| !p.is_empty()).take(800).collect();
    if parts.len() >= 24 && let Some(numbers) = parts.iter().map(|p| wide(p)).collect::<Option<Vec<u8>>>() {
        return numbers.chunks_exact(3).map(|c| Given::Color([c[0], c[1], c[2]].into())).collect();
    }
    parts.into_iter().map(Given::Text).collect()
}

fn meaning(given: &Given) -> Option<Meaning> {
    let text = match given {
        Given::Color(color) => return Some(Meaning::Color(*color)),
        Given::Text(text) => text.trim().trim_matches(['"', '\'']),
    };
    // mintty allows a second colour for use as a background.
    if let Some(color) = color::parse(text).or_else(|| color::parse(text.split_once(';')?.0)) {
        return Some(Meaning::Color(color));
    }
    match formats::normal(text.get(..20).unwrap_or(text)).as_str() {
        "cellforeground" | "foreground" => Some(Meaning::Foreground),
        "cellbackground" | "background" => Some(Meaning::Background),
        "" | "none" | "null" | "nil" | "default" | "auto" | "system" | "unset" | "1" | "no" | "false" => Some(Meaning::Nothing),
        _ => None,
    }
}

/// Whether a switch is on. A number in the registry of Windows was read as a colour.
fn switch(text: &str) -> Option<bool> {
    match text.trim().trim_matches(['"', '\'']).to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Some(true),
        "false" | "no" | "off" => Some(false),
        number => Some(number).filter(|n| !n.is_empty() && n.trim_start_matches('#').bytes().all(|b| b.is_ascii_digit())).map(|n| n.contains(|c| matches!(c, '1'..='9'))),
    }
}

fn is_color(slot: Slot) -> bool {
    !matches!(slot, Slot::Name | Slot::Author | Slot::Shade | Slot::Opacity | Slot::Transparency | Slot::Elsewhere)
}

/// Whether it has text or background, or else all sixteen. A shorter list of colours
/// may be anything.
fn whole(found: &[Match]) -> bool {
    let set: HashSet<Slot> = found.iter().filter(|m| matches!(meaning(&m.given), Some(Meaning::Color(_)))).map(|m| m.slot).collect();
    set.contains(&Slot::Foreground) || set.contains(&Slot::Background) || (0..16).all(|i| set.contains(&Slot::Indexed(i)))
}

/// Ten for each colour, less for one that stands in or is no part of the terminal, and
/// one for a name.
fn score(found: &[Match]) -> usize {
    let named = found.iter().any(|m| m.slot == Slot::Name) as usize;
    let mut seen = HashSet::new();
    let colors = found.iter().filter(|m| is_color(m.slot) && seen.insert(m.slot) && matches!(meaning(&m.given), Some(Meaning::Color(_))));
    colors.map(|m| if matches!(m.slot, Slot::Extra(_)) { 1 } else if m.instead { 5 } else { 10 }).sum::<usize>() + named
}

fn schemes(layout: &'static Layout, index: &Index, tree: &Node, least: usize, file: Option<&str>, text: &str) -> Vec<Scheme> {
    let mut all: Vec<Scheme> = Vec::new();
    let places = places(layout, tree, MOST_SCHEMES);
    let mut paired: HashSet<&str> = HashSet::new();
    let about = remarks(text);
    for place in &places {
        let found = found(layout, index, place);
        if score(&found) < least || places.len() > 1 && !whole(&found) || all.len() >= MOST_SCHEMES {
            continue;
        }
        if !place.root.suffix.is_empty() {
            paired.insert(&place.start);
        } else if paired.contains(place.start.as_str()) {
            continue;
        }
        let mut draft = draft(layout, index, place, found);
        let own = draft.name.take().or_else(|| place.called.map(clean)).filter(|n| !n.is_empty());
        draft.author = draft.author.or_else(|| about.1.clone());
        let name = own.or_else(|| about.0.clone()).or_else(|| file.map(stem)).filter(|n| !n.is_empty());
        let scheme = draft.finish(layout.format, name.unwrap_or_else(|| format!("Imported from {}", layout.label)));
        let first = all.is_empty();
        match all.last_mut().filter(|last| last.name == scheme.name && last.same_colors(&scheme)) {
            Some(last) => {
                if last.shade != scheme.shade {
                    let looks = color::luminance(last.background) > color::luminance(last.foreground);
                    last.shade = if looks { Shade::Light } else { Shade::Dark };
                    last.notes.retain(|n| ![Shade::Light, Shade::Dark].map(mislabeled).contains(&n.as_str()));
                    last.notes.push("The light and dark versions of this color scheme are the same.".into());
                }
            }
            // Scripts hold their colours several times over, whole and in pieces.
            None if layout.format == Format::Hyper && !first => {}
            None => all.push(scheme),
        }
    }
    all
}

fn draft(layout: &Layout, index: &Index, place: &Place, found: Vec<Match>) -> Draft {
    let mut draft = Draft { shade: place.root.shade, ..Draft::default() };
    draft.notes.extend(index.note.map(String::from));
    let mut known: HashSet<usize> = HashSet::new();
    let mut clear = false;
    for Match { slot, instead, leaf, given } in found {
        known.insert(leaf);
        let shown = index.leaves[leaf].shown;
        let text = match &given {
            Given::Text(text) => *text,
            Given::Color(_) => "",
        };
        let part = || text.trim().trim_end_matches('%').parse::<f64>().ok().filter(|n| n.is_finite());
        match slot {
            Slot::Name => draft.name = draft.name.or_else(|| Some(clean(text)).filter(|t| !t.is_empty())),
            Slot::Author => draft.author = draft.author.or_else(|| Some(clean(text)).filter(|t| !t.is_empty())),
            Slot::Shade => {
                let shade = match formats::normal(text.get(..10).unwrap_or(text)).as_str() {
                    "light" | "lighter" | "hclight" => Some(Shade::Light),
                    "dark" | "darker" | "hcdark" => Some(Shade::Dark),
                    _ => None,
                };
                // Warp names the shade of its details, which is that of the theme.
                draft.shade = draft.shade.or(shade);
            }
            Slot::Opacity => draft.opacity = draft.opacity.or(part().map(|n| if n > 1.0 { n / 100.0 } else { n }.clamp(0.0, 1.0))),
            Slot::Transparency => draft.opacity = draft.opacity.or(part().map(|n| 1.0 - if n > 1.0 { n / 100.0 } else { n }.clamp(0.0, 1.0))),
            Slot::Elsewhere if !text.is_empty() => draft.notes.push(format!("The file refers to {:?}, whose contents are not available here.", clean(text))),
            Slot::Elsewhere => {}
            _ if draft.colors.contains_key(&slot) => {}
            _ => match meaning(&given) {
                // Wholly transparent text is a way of saying that it keeps its colour.
                Some(Meaning::Color(c)) if c.alpha == 0.0 && matches!(slot, Slot::SelectionForeground | Slot::CursorText) => {
                    draft.colors.insert(slot, Meaning::Nothing);
                }
                Some(meaning) => {
                    if instead {
                        draft.notes.push(format!("{} was not set for the terminal, so the entry {:?} was used.", words(slot), clean(shown)));
                    }
                    if let Meaning::Color(c) = meaning
                        && c.alpha < 0.999
                    {
                        match slot {
                            Slot::Background if c.alpha > 0.0 => draft.opacity = draft.opacity.or(Some(c.alpha)),
                            Slot::SelectionBackground => {}
                            _ => clear = true,
                        }
                    }
                    draft.colors.insert(slot, meaning);
                }
                None => draft.notes.push(format!("The entry {:?} is set to {:?}, which is not a recognized color.", clean(shown), clean(text))),
            },
        }
    }
    if clear {
        draft.notes.push("Colors with less than 100% opacity were made solid.".into());
    }
    for (slot, meaning) in &draft.colors {
        if let (Slot::Extra(name), Meaning::Color(c)) = (slot, meaning) {
            draft.extras.insert(name.to_string(), c.rgb);
        }
    }
    for row in layout.rows.iter().copied().flatten() {
        let Row::Bold(name, on, unsaid) = row else { continue };
        let suffixed = format!("{}{name}{}", place.start, place.root.suffix);
        let leaf = match name.strip_prefix('*') {
            // Outside the scheme, as it is not about one.
            Some(name) => index.leaves.iter().rposition(|l| l.path.strip_suffix(name).is_some_and(|before| before.is_empty() || before.ends_with('.'))),
            None => index.find(&suffixed).or_else(|| index.find(&format!("{}{name}", place.start))),
        };
        known.extend(leaf);
        let shown = leaf.and_then(|leaf| match index.leaves[leaf].value {
            Value::Text(text) => switch(text),
            Value::Color(_) => None,
        });
        if shown.map_or(*unsaid, |is| is == *on) && let Some(color) = draft.extras.get("bold").copied() {
            draft.extras.insert(BOLD_TEXT.into(), color);
        }
    }
    let inside = index.under(&place.start);
    for row in layout.rows.iter().copied().flatten() {
        if let Row::Extras(name) = row {
            for leaf in index.under(&format!("{}{name}.", place.start)) {
                if let Value::Text(text) = index.leaves[leaf].value
                    && let Some(color) = color::parse(text)
                {
                    known.insert(leaf);
                    draft.extras.insert(clean(index.leaves[leaf].shown), color.rgb);
                }
            }
        }
    }
    let suffix = place.root.suffix;
    let left: Vec<String> = inside
        // Of two with one name the earlier is no loss.
        .filter(|i| index.leaves.get(i + 1).is_none_or(|next| next.path != index.leaves[*i].path))
        .filter(|i| !known.contains(i) && (suffix.is_empty() || index.leaves[*i].path.ends_with(suffix)))
        .map(|i| &index.leaves[i])
        .filter(|leaf| match leaf.value {
            Value::Text(text) => color::is_plain(text),
            Value::Color(_) => true,
        })
        .map(|leaf| clean(&leaf.path[place.start.len()..]))
        .collect();
    if !left.is_empty() {
        let more = left.len().saturating_sub(8);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        draft.notes.push(format!("The entries {}{more} apply only to the other app and were skipped.", left[..left.len().min(8)].join(", ")));
    }
    draft
}

fn words(slot: Slot) -> &'static str {
    match slot {
        Slot::Foreground => "The text color",
        Slot::Background => "The background color",
        Slot::Cursor => "The cursor color",
        Slot::SelectionBackground | Slot::SelectionForeground => "The selection color",
        _ => "A color",
    }
}

/// The name and author that many files give in a comment near their start.
fn remarks(text: &str) -> (Option<String>, Option<String>) {
    let (mut name, mut author) = (None, None);
    for line in text.lines().take(40) {
        let line = line.get(..300).unwrap_or(line);
        let line = line.trim_start_matches(['#', '!', ';', '/', '*', '-', ' ', '\t']);
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = Some(clean(value.trim().trim_matches(['"', '\'', ',']))).filter(|v| !v.is_empty());
        match key.trim().to_lowercase().as_str() {
            "name" | "theme" | "theme name" | "scheme" => name = name.or(value),
            "author" | "scheme author" | "maintainer" => author = author.or(value),
            _ => {}
        }
    }
    (name, author)
}

/// A file's name without its folder and its ending, if that is one we know: names of
/// themes have dots too.
fn stem(file: &str) -> String {
    const ENDINGS: [&str; 26] = [
        "toml", "yaml", "yml", "json", "jsonc", "json5", "conf", "ini", "theme", "config", "colorscheme", "itermcolors", "terminal", "palette", "properties", "reg",
        "lua", "js", "ron", "xrdb", "xresources", "sh", "txt", "colors", "termcolors", "dconf",
    ];
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let known = |ending: &str| ENDINGS.contains(&ending.to_lowercase().as_str()) || matches!(ending, "ottytheme" | "minttyrc" | "itermcolors_config_0");
    clean(name.rsplit_once('.').filter(|(start, ending)| !start.is_empty() && known(ending)).map_or(name, |(start, _)| start))
}
