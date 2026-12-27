//! The modules of the app that need each other in a circle can only be understood, tested
//! and changed together. So the largest such circle may shrink, and never grow.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// How many modules the largest circle may have. It is lowered once work on several of them has
/// come together, as the size after that is not known to any one of those who did it.
const LARGEST: usize = 75;

/// The end of the name of a module that acts on the whole app. What it works with stands in the
/// module above it, where others can have it without the app.
const ACTS: &str = "::acts";

/// Those that put the app together or are handed all of it.
const WHOLE: [&str; 4] = ["commands", "main", "parts", "timers"];

/// Those that hold both still. Whoever parts one takes its line away, and none is added.
const MIXED: &[&str] = &[
    "access",
    "backdrop",
    "clipboard::asking",
    "closing",
    "control",
    "drag",
    "dragout",
    "dropdown",
    "dropping",
    "effects",
    "events",
    "finding",
    "flags",
    "floats",
    "fonts",
    "hearing",
    "hosts",
    "hosts::ask",
    "hosts::join",
    "installed",
    "layouts",
    "marks",
    "menu",
    "modes",
    "notices",
    "offering::asking",
    "opening",
    "outside",
    "overlay",
    "panecare",
    "parting",
    "picking",
    "plugins",
    "plugins::life",
    "pointer",
    "printed",
    "restore",
    "restore::left",
    "restore::named",
    "restore::texts",
    "scrollbar",
    "scrolledit",
    "selecting",
    "sending",
    "settings",
    "settings::draft",
    "several",
    "sounding",
    "tabcolor",
    "themes",
    "tmux::asked",
    "tmux::follow",
    "transfer::asking",
    "typing",
    "updates::asking",
    "views",
    "watching",
    "wishes",
    "workspace",
];

type Graph = BTreeMap<String, BTreeSet<String>>;

/// The sources below a folder, each with the path of its module and without its tests.
fn sources(folder: &Path, under: &str, into: &mut BTreeMap<String, String>) {
    for entry in std::fs::read_dir(folder).unwrap().map(Result::unwrap) {
        let path = entry.path();
        let name = path.file_stem().unwrap().to_str().unwrap();
        let module = if under.is_empty() { name.to_string() } else { format!("{under}::{name}") };
        if path.is_dir() {
            sources(&path, &module, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            into.insert(module, code(&std::fs::read_to_string(&path).unwrap()));
        }
    }
}

/// What of a file is part of the program: no comments, and nothing that only tests have.
fn code(text: &str) -> String {
    let (mut own, mut lines) = (String::new(), text.lines());
    while let Some(line) = lines.next() {
        if line.starts_with("#[cfg(") && line.contains("test") && !line.contains("not(") {
            // What it stands before ends with a line of its own, or is no longer than one.
            let whole = lines.by_ref().find(|l| !l.starts_with("#["));
            if whole.is_some_and(|l| !l.ends_with([';', '}'])) {
                lines.by_ref().find(|l| l.starts_with('}'));
            }
            continue;
        }
        own += line.split_once("//").map_or(line, |(code, _)| code);
        own.push('\n');
    }
    own
}

fn in_path(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == ':'
}

/// The paths that begin at `from`, with what stands in braces spread out. One that is given
/// another name keeps ` as ` and that name.
fn spread(from: &str) -> Vec<String> {
    let (path, rest) = from.split_at(from.find(|c| !in_path(c)).unwrap_or(from.len()));
    if path.ends_with("::") && rest.starts_with('*') {
        return vec![format!("{path}*")];
    }
    if !(path.is_empty() || path.ends_with("::")) || !rest.starts_with('{') {
        let other = rest.strip_prefix(" as ").map(|o| &o[..o.find(|c| !in_path(c)).unwrap_or(o.len())]);
        return vec![other.map_or(path.to_string(), |o| format!("{path} as {o}"))];
    }
    let (mut depth, mut start, mut all) = (0, 1, Vec::new());
    for (at, c) in rest.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if (c == ',' && depth == 1) || depth == 0 {
            all.extend(spread(rest[start..at].trim()).into_iter().map(|p| format!("{path}{p}")));
            start = at + 1;
        }
        if depth == 0 {
            break;
        }
    }
    all
}

/// The modules that one can name by a single word, and where each of them is.
type Names = BTreeMap<String, String>;

/// The paths in a text that begin with one of these names or from a fixed place, and all it uses.
fn paths(text: &str, names: &Names) -> Vec<String> {
    let begun = |word: &str, skip: usize| {
        // The second of `super::super::` was read with the first.
        let whole = text.match_indices(word).filter(|(at, _)| !text[..*at].ends_with(in_path));
        whole.flat_map(|(at, _)| spread(&text[at + skip..])).collect::<Vec<_>>()
    };
    let first = ["crate", "super", "self"].into_iter().chain(names.keys().map(String::as_str));
    first.flat_map(|n| begun(&format!("{n}::"), 0)).chain(begun("use ", "use ".len())).collect()
}

/// Where a path leads that stands in a module, told from the root. None for another crate's.
fn full(module: &str, path: &str, names: &Names) -> Option<String> {
    let mut steps = path.split("::");
    let own = || module.split("::").filter(|_| module != "main").collect::<Vec<_>>();
    let mut at = match steps.next()? {
        "crate" => Vec::new(),
        "self" => own(),
        "super" => own().split_last().map_or(Vec::new(), |(_, above)| above.to_vec()),
        name => names.get(name)?.split("::").collect(),
    };
    for step in steps {
        match step {
            "super" => drop(at.pop()),
            "self" | "" => {}
            _ => at.push(step),
        }
    }
    Some(at.join("::"))
}

/// The names of the modules in each one: its children, those it uses, and all that come with a `*`.
fn names(sources: &BTreeMap<String, String>) -> BTreeMap<&str, Names> {
    let children = |module: &str| {
        let own = if module == "main" { String::new() } else { format!("{module}::") };
        let below = sources.keys().filter_map(|m| Some((m.strip_prefix(&own)?, m)));
        below.filter(|(name, _)| !name.contains("::")).map(|(name, m)| (name.to_string(), m.clone())).collect()
    };
    let mut all: BTreeMap<&str, Names> = sources.keys().map(|m| (m.as_str(), children(m))).collect();
    // One name may lead to the next.
    loop {
        let mut grown = false;
        for (module, text) in sources {
            let mine = all[module.as_str()].clone();
            let mut more = Names::new();
            for path in paths(text, &mine) {
                let (path, other) = path.split_once(" as ").map_or((path.as_str(), None), |(p, o)| (p, Some(o)));
                let Some(to) = full(module, path, &mine) else { continue };
                if let Some(from) = to.strip_suffix('*') {
                    let from = if from.is_empty() { "main" } else { from.trim_end_matches(':') };
                    more.extend(all.get(from).cloned().unwrap_or_default());
                } else if sources.contains_key(&to) {
                    more.insert(other.or(to.rsplit("::").next()).unwrap().to_string(), to);
                }
            }
            for (name, to) in more {
                grown |= !mine.contains_key(&name);
                all.get_mut(module.as_str()).unwrap().entry(name).or_insert(to);
            }
        }
        if !grown {
            return all;
        }
    }
}

/// Which modules each one names by their paths.
fn graph(sources: &BTreeMap<String, String>) -> Graph {
    let known = |path: String| {
        let mut parts: Vec<&str> = path.split("::").collect();
        while !parts.is_empty() && !sources.contains_key(&parts.join("::")) {
            parts.pop();
        }
        Some(parts.join("::")).filter(|p| !p.is_empty())
    };
    let names = names(sources);
    let named = |module: &str, text: &str| {
        let mine = &names[module];
        let all = paths(text, mine).into_iter().filter_map(|p| known(full(module, p.split(" as ").next()?, mine)?));
        all.filter(|m| m != module).collect()
    };
    sources.iter().map(|(module, text)| (module.clone(), named(module, text))).collect()
}

/// All that can be reached from a module.
fn reached<'a>(graph: &'a Graph, from: &'a str) -> BTreeSet<&'a str> {
    let (mut seen, mut left) = (BTreeSet::new(), vec![from]);
    while let Some(module) = left.pop() {
        left.extend(graph[module].iter().map(String::as_str).filter(|m| seen.insert(*m)));
    }
    seen
}

/// The modules of the largest circle, none if there is no circle.
fn largest(graph: &Graph) -> Vec<&str> {
    let reached: BTreeMap<&str, BTreeSet<&str>> = graph.keys().map(|m| (m.as_str(), reached(graph, m))).collect();
    let circle = |m: &str| reached[m].iter().copied().filter(|o| reached[o].contains(m)).collect::<Vec<_>>();
    graph.keys().map(|m| circle(m)).max_by_key(Vec::len).unwrap_or_default()
}

/// The modules that name the app, or one that acts on it, and are not made for that.
fn mixed(graph: &Graph) -> Vec<&str> {
    let needs = |of: &BTreeSet<String>| of.iter().any(|m| m == "app" || m.ends_with(ACTS));
    graph.iter().filter(|(m, of)| needs(of) && !m.ends_with(ACTS) && !WHOLE.contains(&m.as_str())).map(|(m, _)| m.as_str()).collect()
}

/// What a module and those in it name that stands above them: it leads back to them, or to the app.
fn above(graph: &Graph, part: &str) -> Vec<String> {
    let own = |m: &str| m.strip_prefix(part).is_some_and(|rest| rest.is_empty() || rest.starts_with("::"));
    let is_above = |m: &str| m == "app" || reached(graph, m).iter().any(|o| *o == "app" || own(o));
    let named = graph.iter().filter(|(m, _)| own(m)).flat_map(|(m, of)| of.iter().map(move |o| (m, o)));
    named.filter(|(_, o)| !own(o) && is_above(o)).map(|(m, o)| format!("{m} names {o}")).collect()
}

fn ours() -> Graph {
    let mut all = BTreeMap::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), "", &mut all);
    // The paths in the samples below are no part of the program.
    all.remove("circle");
    graph(&all)
}

#[test]
fn the_largest_circle_of_modules_does_not_grow() {
    let graph = ours();
    let circle = largest(&graph);
    assert!(circle.len() <= LARGEST, "{} modules need each other, and {LARGEST} may: {}", circle.len(), circle.join(" "));
}

#[test]
fn only_what_acts_on_the_whole_app_names_it() {
    let graph = ours();
    let now = mixed(&graph);
    let new: Vec<_> = now.iter().filter(|m| !MIXED.contains(m)).collect();
    assert!(new.is_empty(), "these name the app, which belongs into a module `acts` below each: {new:?}");
    let parted: Vec<_> = MIXED.iter().filter(|m| !now.contains(m)).collect();
    assert!(parted.is_empty(), "these name the app no more, so take them off the list: {parted:?}");
}

/// What the systems do can so be read and changed without the app. A plain value that both need
/// stands in `system`, and what the app knows is handed in.
#[test]
fn the_systems_name_nothing_above_them() {
    let above = above(&ours(), "system");
    let why = "A module is above `system` if what it names leads back to `system` or to the app, over however many others";
    let mend = "Move the plain value into `system`, hand in what the app knows, or take out of the named module what leads back";
    assert!(above.is_empty(), "{}.\n{why}.\n{mend}.", above.join(", "));
}

#[test]
fn what_leads_back_to_a_module_or_to_the_app_is_above_it() {
    let made = |files: &[(&str, &str)]| above(&graph(&files.iter().map(|(m, t)| (m.to_string(), code(t))).collect()), "s");
    let rest = [("app", "use crate::s;"), ("b", "use crate::c;"), ("c", "use crate::s::x;"), ("d", "use crate::app;"), ("low", "use crate::lower;"), ("lower", ""), ("sent", "use crate::app;")];
    let with = |s: &str, x: &str| made(&[&[("s", s), ("s::x", x)], &rest[..]].concat());
    assert_eq!(with("mod x;\nuse crate::low;", "use super::*;\nuse crate::{lower, s};"), Vec::<String>::new());
    assert_eq!(with("use crate::app::App;", ""), ["s names app"]);
    assert_eq!(with("", "use crate::b;"), ["s::x names b"], "it leads back over another");
    assert_eq!(with("", "use crate::{d, low};"), ["s::x names d"], "it leads to the app");
    assert_eq!(with("", "use crate::sent;"), ["s::x names sent"], "the same beginning makes it none of them");
}

#[test]
fn a_module_is_mixed_if_it_names_the_app_or_what_acts_on_it() {
    let made = |files: &[(&str, &str)]| graph(&files.iter().map(|(m, t)| (m.to_string(), code(t))).collect());
    let some = made(&[("app", "use crate::b;"), ("parts", "use crate::{app::App, b};"), ("b", "pub mod acts;"), ("b::acts", "use super::*;\nuse crate::app::App;"), ("c", "use crate::b::acts::go;"), ("d", "fn f(_: &crate::app::App) {}"), ("e", "use crate::b;"), ("f", "pub mod acts;\nfn f() { acts::go() }"), ("f::acts", "")]);
    assert_eq!(mixed(&some), ["c", "d", "f"]);
    // The app itself is above none of them.
    assert_eq!(mixed(&made(&[("app", "use crate::b::acts;"), ("b", ""), ("b::acts", "")])), ["app"]);
}

/// Each way to name a module, in a tree of its own where `a` is the one that names.
#[test]
fn a_module_is_seen_however_it_is_named() {
    let named = |a: &str, others: &[(&str, &str)]| {
        let some = [("main", "mod a;\nmod b;"), ("a", a), ("a::k", ""), ("b", ""), ("b::x", ""), ("b::x::y", ""), ("c", "")];
        let whole = graph(&some.iter().chain(others).map(|(m, t)| (m.to_string(), code(t))).collect());
        whole["a"].iter().cloned().collect::<Vec<_>>().join(" ")
    };
    for (written, seen) in [
        // From a fixed place, in a `use` or without.
        ("use crate::b;", "b"),
        ("use crate::b::Thing;", "b"),
        ("fn f() { crate::b::x::go() }", "b::x"),
        ("fn f(_: super::b::Thing) {}", "b"),
        ("use self::k::Thing;", "a::k"),
        // A child by its name alone, also one that is only handed on.
        ("mod k;\nfn f() { k::go() }", "a::k"),
        ("mod k;\npub use k::Thing;", "a::k"),
        ("mod k;\npub use k::*;", "a::k"),
        ("mod k;\npub(crate) use k::{Thing, go as run};", "a::k"),
        ("mod k;\nuse k as z;", "a::k"),
        // Several at once.
        ("use crate::{b::{self, x::{y, Z}}, c::*};", "b b::x b::x::y c"),
        ("use {crate::b, crate::c::Thing};", "b c"),
        ("use crate::{\n    b,\n    c::Thing,\n};", "b c"),
        // By a name that another line brought, and one that this brought again.
        ("use crate::b;\nfn f() { b::x::go() }", "b b::x"),
        ("use crate::b as z;\nfn f() { z::x::go() }", "b b::x"),
        ("use crate::b::{self as z, Thing};\nfn f() { z::x::go() }", "b b::x"),
        ("use crate::b;\nuse b::x;\nfn f() { x::y::go() }", "b b::x b::x::y"),
        ("use crate::b::*;\nfn f() { x::go() }", "b b::x"),
        ("use super::*;\nfn f() { b::x::go() }", "b::x"),
        ("macro_rules! m { () => { $crate::b::go() } }", "b"),
        // None of ours.
        ("use other::b::Thing;\nfn f() { ::b::go() }", ""),
        ("fn f() { bb::go(); b_x::go() }\n// crate::b", ""),
        ("mod k;", ""),
    ] {
        assert_eq!(named(written, &[]), seen, "{written}");
    }
    // What `b` hands on is had from `b`, and `b` is seen to have it from the other.
    let on = [("b", "pub use crate::c;\npub use crate::c::*;"), ("c::z", "")];
    assert_eq!(named("use crate::b::*;\nfn f() { c::z::go() }", &on), "b c::z");
    // Two that bring each other's names come to an end.
    let round = [("b", "pub use crate::c::*;\nmod x;"), ("c", "pub use crate::b::*;"), ("c::z", "")];
    assert_eq!(named("use crate::c::*;\nfn f() { x::go() }", &round), "b::x c");
    // The root names its children like any other.
    let root = graph(&[("main", "mod b;\nfn main() { b::x::go() }"), ("b", ""), ("b::x", "")].map(|(m, t)| (m.to_string(), t.to_string())).into());
    assert_eq!(root["main"], BTreeSet::from(["b::x".to_string()]));
}

#[test]
fn a_circle_is_found_however_it_is_written() {
    let made = |files: &[(&str, &str)]| graph(&files.iter().map(|(m, t)| (m.to_string(), code(t))).collect());
    let one = made(&[("a", "use crate::{b::Thing, c};"), ("b", "fn f(_: crate::c::Sort) {}"), ("c", "use super::a::{self, X};"), ("d", "use crate::a;")]);
    assert_eq!(largest(&one), ["a", "b", "c"]);
    let deep = made(&[("a", "use crate::a::b::{c::{X, Y}, Z};"), ("a::b", ""), ("a::b::c", "use super::super::Top;"), ("d", "")]);
    assert_eq!(deep["a"].iter().map(String::as_str).collect::<Vec<_>>(), ["a::b", "a::b::c"]);
    assert_eq!(largest(&deep), ["a", "a::b::c"]);
    let none = made(&[("a", "use crate::b;"), ("b", "// crate::a\nfn f() {}\n#[cfg(test)]\nmod tests { use crate::a; }")]);
    assert_eq!(largest(&none), Vec::<&str>::new());
    // A child is named by itself or from here on, and something else of that name is none.
    let child = made(&[("a", "mod b;\nmod c;\nuse b::X;\nfn f() { self::c::go(other::d::Y) }"), ("a::b", "use super::Top;"), ("a::c", "use super::b;"), ("a::d", "")]);
    assert_eq!(child["a"].iter().map(String::as_str).collect::<Vec<_>>(), ["a::b", "a::c"]);
    assert_eq!(largest(&child), ["a", "a::b", "a::c"]);
    // Something for tests in the middle hides nothing that comes after it.
    let after = made(&[("a", "#[cfg(test)]\n#[path = \"x.rs\"]\nmod x;\n#[cfg(test)]\nfn t() {\n    x();\n}\nuse crate::b;"), ("b", "use crate::a;")]);
    assert_eq!(largest(&after), ["a", "b"]);
}
