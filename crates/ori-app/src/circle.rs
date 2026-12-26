//! The modules of the app that need each other in a circle can only be understood, tested
//! and changed together. So the largest such circle may shrink, and never grow.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// How many modules the largest circle has. Whoever makes it smaller writes that here.
const LARGEST: usize = 55;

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

/// The paths that begin at `from`, with what stands in braces spread out.
fn spread(from: &str) -> Vec<String> {
    let end = from.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':')).unwrap_or(from.len());
    let (path, rest) = from.split_at(end);
    if !path.ends_with("::") || !rest.starts_with('{') {
        return vec![path.to_string()];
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

/// Which modules each one names by their paths.
fn graph(sources: &BTreeMap<String, String>) -> Graph {
    let known = |path: &str| {
        let mut parts: Vec<&str> = path.split("::").filter(|p| !p.is_empty()).collect();
        while !parts.is_empty() && !sources.contains_key(&parts.join("::")) {
            parts.pop();
        }
        Some(parts.join("::")).filter(|p| !p.is_empty())
    };
    let named = |module: &str, text: &str| {
        let mut all = BTreeSet::new();
        for word in ["crate::", "super::"] {
            for (at, _) in text.match_indices(word) {
                // The second of `super::super::` was read with the first.
                if text[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == ':') {
                    continue;
                }
                for path in spread(&text[at..]) {
                    let (mut base, mut path) = (module.to_string(), path.as_str());
                    if let Some(rest) = path.strip_prefix("crate::") {
                        (base, path) = (String::new(), rest);
                    }
                    while let Some(rest) = path.strip_prefix("super::") {
                        (base, path) = (base.rsplit_once("::").map_or(String::new(), |(b, _)| b.to_string()), rest);
                    }
                    all.extend(known(&format!("{base}::{path}")).filter(|p| p != module));
                }
            }
        }
        all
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

#[test]
fn the_largest_circle_of_modules_does_not_grow() {
    let mut all = BTreeMap::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), "", &mut all);
    let graph = graph(&all);
    let circle = largest(&graph);
    assert!(circle.len() <= LARGEST, "{} modules need each other, and {LARGEST} did: {}", circle.len(), circle.join(" "));
    assert!(circle.len() == LARGEST, "the circle is smaller now: write {} in the place of {LARGEST}", circle.len());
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
    // Something for tests in the middle hides nothing that comes after it.
    let after = made(&[("a", "#[cfg(test)]\n#[path = \"x.rs\"]\nmod x;\n#[cfg(test)]\nfn t() {\n    x();\n}\nuse crate::b;"), ("b", "use crate::a;")]);
    assert_eq!(largest(&after), ["a", "b"]);
}
