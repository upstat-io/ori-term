//! Names that programs give to files. They come from other computers, so each is made into
//! one that is a plain name on every system, or refused.

use ori_vt::unseen::is_unseen;

/// Bytes, or on Windows letters, that every file system takes.
const MOST: usize = 255;
/// Room for a number and what else makes a name another.
const ROOM: usize = 24;
/// Folders within folders. More is no tree that anyone keeps.
const MOST_DEEP: usize = 64;

/// What Windows takes for a device, whatever follows a dot.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let port = stem.strip_prefix("COM").or(stem.strip_prefix("LPT")).is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{b9}" | "\u{b2}" | "\u{b3}"));
    port || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$")
}

fn cut(text: &str, most: usize) -> &str {
    &text[..text.floor_char_boundary(most)]
}

/// The name and what follows its last dot, or the last two for a packed archive.
fn parts(name: &str) -> (&str, &str) {
    let dot = |text: &str| text.rfind('.').filter(|&at| at > 0 && text.len() - at <= 16);
    match dot(name) {
        Some(at) if name[..at].ends_with(".tar") && at > 4 => name.split_at(at - 4),
        Some(at) => name.split_at(at),
        None => (name, ""),
    }
}

/// One part of a path as the name of a file, or nothing if nothing is left of it.
fn plain(part: &str, on_windows: bool) -> Option<String> {
    let mut name: String = part.chars().filter(|c| !is_unseen(*c)).collect();
    // Each is a separator somewhere, and Windows takes a colon for a stream of a file.
    name = name.replace(|c| matches!(c, '/' | '\\') || on_windows && matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'), "_");
    let trimmed = |name: &str| name.trim_start().trim_end_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    name = trimmed(&name);
    if name.len() > MOST - ROOM {
        let (stem, end) = parts(&name);
        name = trimmed(&format!("{}{end}", cut(stem, MOST - ROOM - end.len())));
    }
    if is_device(&name) {
        name.insert(0, '_');
    }
    (!name.is_empty()).then_some(name)
}

/// The same for what is put into the folder itself, where one that is hidden would not be
/// noticed, and might be read by some program as its settings.
pub fn top(part: &str) -> String {
    let name = plain(part, cfg!(windows)).unwrap_or_else(|| "file".into());
    if name.starts_with('.') { format!("_{name}") } else { name }
}

/// The same for what lies in a folder that was sent.
pub fn inner(part: &str) -> String {
    plain(part, cfg!(windows)).unwrap_or_else(|| "file".into())
}

/// The parts of a path that a program gave, unless it leads up or nowhere.
pub fn split(path: &str) -> Option<Vec<&str>> {
    let parts: Vec<_> = path.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    (!parts.is_empty() && parts.len() <= MOST_DEEP && !parts.contains(&"..")).then_some(parts)
}

/// The name that is tried after so many others were there already.
pub fn numbered(name: &str, before: usize) -> String {
    if before == 0 {
        return name.into();
    }
    let (stem, end) = parts(name);
    format!("{stem} ({}){end}", before + 1)
}

/// A path as it can be shown to the person: nothing in it can hide or move anything, and its
/// beginning and end stay if it is long.
pub fn shown(path: &str, most: usize) -> String {
    let mut out = String::new();
    for c in path.chars() {
        if is_unseen(c) { out.extend(c.escape_unicode()) } else { out.push(c) }
    }
    let count = out.chars().count();
    if count > most {
        let begin: String = out.chars().take(most / 3).collect();
        let end: String = out.chars().skip(count - (most - most / 3 - 1)).collect();
        out = format!("{begin}\u{2026}{end}");
    }
    out
}

/// How large something is, for the person.
pub fn size(bytes: u64) -> String {
    let mut size = bytes as f64;
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    for unit in ["kB", "MB", "GB"] {
        size /= 1000.0;
        if size < 999.5 {
            return if size < 9.95 { format!("{size:.1} {unit}") } else { format!("{size:.0} {unit}") };
        }
    }
    format!("{:.1} TB", size / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_plain_on_every_system() {
        for (given, name) in [
            ("a b.txt", "a b.txt"),
            ("..\\..\\x", ".._.._x"),
            ("a/b", "a_b"),
            ("x.txt. . ", "x.txt"),
            ("  x", "x"),
            ("a\x1b[31m\n\r\0b", "a[31mb"),
            ("cod\u{202e}fdp.exe", "codfdp.exe"),
            ("a\u{200b}\u{feff}b", "ab"),
            ("NUL", "_NUL"),
            ("con.txt", "_con.txt"),
            ("Com1 .log", "_Com1 .log"),
            ("lpt\u{b9}", "_lpt\u{b9}"),
            ("console", "console"),
            ("com10", "com10"),
            ("\u{5d0}\u{e9}", "\u{5d0}\u{e9}"),
            (".git", ".git"),
        ] {
            assert_eq!(plain(given, false).as_deref(), Some(name), "{given:?}");
        }
        assert_eq!(plain("a:b?.txt", true).unwrap(), "a_b_.txt");
        assert_eq!(plain("a:b?.txt", false).unwrap(), "a:b?.txt");
        for nothing in ["", ".", "..", "...", " . ", "\u{202e}", "\n"] {
            assert_eq!(plain(nothing, false), None, "{nothing:?}");
        }
        assert_eq!((top(".."), top(".bashrc"), inner(".bashrc")), ("file".into(), "_.bashrc".into(), ".bashrc".into()));
    }

    #[test]
    fn a_long_name_keeps_its_end_and_room_for_a_number() {
        let name = plain(&format!("{}.tar.gz", "\u{e9}".repeat(200)), false).unwrap();
        assert!(name.ends_with("\u{e9}.tar.gz") && name.len() <= MOST - ROOM);
        assert!(numbered(&name, 1_000_000).len() <= MOST);
        assert!(plain(&"x".repeat(255), false).unwrap().len() <= MOST - ROOM);
        assert!(plain(&format!("a.{}", "x".repeat(250)), false).unwrap().len() <= MOST - ROOM);
    }

    #[test]
    fn a_number_goes_before_the_end() {
        let first = |name| numbered(name, 1);
        assert_eq!([first("a.txt"), first("a"), first("a.tar.gz"), first(".tar.gz"), first(".x"), first("a. long sentence that ends")], ["a (2).txt", "a (2)", "a (2).tar.gz", ".tar (2).gz", ".x (2)", "a. long sentence that ends (2)"]);
        assert_eq!((numbered("a.txt", 0), numbered("a.txt", 9)), ("a.txt".into(), "a (10).txt".into()));
    }

    #[test]
    fn a_path_that_leads_up_is_none() {
        assert_eq!(split("~/a//./b/"), Some(vec!["~", "a", "b"]));
        for path in ["", "/", "a/../b", "..", &"a/".repeat(65)] {
            assert_eq!(split(path), None, "{path}");
        }
    }

    #[test]
    fn what_is_shown_hides_nothing() {
        assert_eq!(shown("~/a\u{202e}b\n", 99), "~/a\\u{202e}b\\u{a}");
        assert_eq!(shown("~/0123456789/.ssh/id", 12), "~/01\u{2026}.ssh/id");
        assert_eq!([size(0), size(999), size(1500), size(12_345_678), size(999_999), size(5_000_000_000_000)], ["0 B", "999 B", "1.5 kB", "12 MB", "1.0 MB", "5.0 TB"]);
    }
}
