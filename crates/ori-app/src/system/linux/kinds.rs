//! What data on the clipboard is called. Programs ask by the names that the web gave them,
//! and desktops have older ones for text.

/// Names that all mean text in UTF-8, the best first.
const TEXT: [&str; 4] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain;charset=UTF-8", "text/plain"];
/// Text in the letters of Western Europe, which is what X11 began with.
pub const LATIN: &str = "STRING";
const PLAIN: &str = "text/plain";
/// Enough for any program, and few enough to list.
const MOST: usize = 128;

fn is_text(name: &str) -> bool {
    TEXT.contains(&name) || name == LATIN
}

/// The kinds that a program is told of, where these names are offered.
pub fn told(names: &[String]) -> Vec<String> {
    let text = names.iter().any(|n| is_text(n)).then(|| PLAIN.to_string());
    let clean = |n: &&String| n.contains('/') && !n.contains(|c: char| c.is_whitespace() || c.is_control());
    let mut kinds: Vec<String> = Vec::new();
    for kind in text.into_iter().chain(names.iter().filter(|n| !is_text(n)).filter(clean).cloned()).take(MOST) {
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    kinds
}

/// The name to ask for, where these are offered.
pub fn asked<'a>(kind: &'a str, names: &[String]) -> Option<&'a str> {
    let there = |name: &str| names.iter().any(|n| n == name);
    if is_text(kind) { TEXT.into_iter().chain([LATIN]).find(|n| there(n)) } else { there(kind).then_some(kind) }
}

/// The names that data is offered under.
pub fn offered(kinds: &[String]) -> Vec<String> {
    let text = kinds.iter().any(|k| is_text(k));
    let mut names: Vec<String> = if text { TEXT.iter().map(|n| n.to_string()).collect() } else { Vec::new() };
    names.extend(kinds.iter().filter(|k| !is_text(k)).cloned());
    names
}

/// Text as it was asked for, in UTF-8.
pub fn read(name: &str, data: Vec<u8>) -> Vec<u8> {
    if name == LATIN && std::str::from_utf8(&data).is_err() { data.into_iter().map(char::from).collect::<String>().into_bytes() } else { data }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(all: &[&str]) -> Vec<String> {
        all.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_program_is_told_of_text_once_and_of_no_inner_names() {
        assert_eq!(told(&names(&["TARGETS", "image/png", "STRING", "UTF8_STRING", "text/plain", "text/html", "image/png", "a /b"])), ["text/plain", "image/png", "text/html"]);
        assert_eq!(told(&names(&["TIMESTAMP"])), Vec::<String>::new());
    }

    #[test]
    fn text_is_asked_for_by_the_best_name_that_is_there() {
        assert_eq!(asked("text/plain", &names(&["STRING", "UTF8_STRING"])), Some("UTF8_STRING"));
        assert_eq!(asked("text/plain", &names(&["STRING"])), Some("STRING"));
        assert_eq!(asked("image/png", &names(&["STRING", "image/png"])), Some("image/png"));
        assert_eq!(asked("image/png", &names(&["STRING"])), None);
    }

    #[test]
    fn old_programs_find_text_too() {
        assert_eq!(offered(&names(&["text/plain", "text/html"])), names(&["text/plain;charset=utf-8", "UTF8_STRING", "text/plain;charset=UTF-8", "text/plain", "text/html"]));
        assert_eq!(offered(&names(&["image/png"])), ["image/png"]);
    }

    #[test]
    fn old_text_becomes_new_text() {
        assert_eq!(read(LATIN, vec![b'a', 0xe4]), "aä".as_bytes());
        assert_eq!(read(LATIN, "aä".into()), "aä".as_bytes());
        assert_eq!(read("image/png", vec![0xe4]), [0xe4]);
    }
}
