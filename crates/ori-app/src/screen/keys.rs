//! Every command with the keys that run it, and what giving it one or taking one away
//! makes of the setting `input.keys`.

use crate::keys::Chord;
use serde_json::{Map, Value, json};

/// A key that runs a command now.
#[derive(Debug, Clone, PartialEq)]
pub struct Bound {
    /// As it is printed on keyboards, and as it is written in the settings.
    pub shown: String,
    pub written: String,
    /// The person's, and not one that comes with the app.
    pub own: bool,
}

/// A way to run a command.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub title: String,
    pub category: String,
    pub id: String,
    /// What the settings say of a key that runs it. False leaves a key to the program.
    pub run: Value,
    pub keys: Vec<Bound>,
}

impl Row {
    /// Whether all the words are in it, or in one of its keys, whose parts may be called and
    /// joined as people do: "ctrl+t", "control t".
    pub fn has(&self, words: &[String]) -> bool {
        let text = format!("{} {} {}", self.title, self.category, self.id).to_lowercase();
        let named = words.iter().any(|w| split(w).iter().any(|p| is_modifier(called(p))));
        // Beside Ctrl a letter is a key, and not one of some title.
        let said = |w: &str| text.contains(w) && !(named && w.chars().count() == 1);
        words.iter().all(|w| said(w)) || self.keys.iter().any(|k| {
            let (parts, shown) = (parts(&k.written), k.shown.to_lowercase());
            let is = |part: &str| parts.iter().any(|p| if is_modifier(part) || part.chars().count() == 1 { p == part } else { !is_modifier(p) && p.contains(part) });
            words.iter().all(|w| said(w) || shown == *w || split(w).iter().all(|p| is(called(p))))
        })
    }

    /// Whether this key is one of its keys, or among those that are pressed one after the other.
    pub fn runs_by(&self, key: Chord) -> bool {
        let wanted = key.written();
        self.keys.iter().any(|k| plain(&k.written).split(' ').any(|k| k == wanted))
    }
}

fn is_modifier(part: &str) -> bool {
    matches!(part, "ctrl" | "alt" | "shift" | "super")
}

/// The keys in a word, of which the last may be the plus itself.
fn split(word: &str) -> Vec<&str> {
    let parts: Vec<&str> = word.split('+').filter(|p| !p.is_empty()).collect();
    if word == "+" || word.ends_with("++") { parts.into_iter().chain(["+"]).collect() } else { parts }
}

/// Each key by itself in how one is written.
fn parts(written: &str) -> Vec<String> {
    let plain = plain(written).to_lowercase();
    plain.split(' ').flat_map(split).map(|p| p.replace('_', "")).collect()
}

/// What we call a key that keyboards and people call otherwise.
fn called(part: &str) -> &str {
    match part {
        "control" => "ctrl",
        "option" | "opt" => "alt",
        "cmd" | "command" | "win" | "windows" | "meta" => "super",
        "return" => "enter",
        part => part,
    }
}

/// One way to write a key that can be written in several.
pub fn plain(written: &str) -> String {
    written.split_whitespace().map(|k| Chord::parse(k).map_or(k.into(), Chord::written)).collect::<Vec<_>>().join(" ")
}

/// The person's keys without one, however they wrote it.
fn without(own: &Value, written: &str) -> Map<String, Value> {
    let gone = plain(written);
    own.as_object().into_iter().flatten().filter(|(k, _)| plain(k) != gone).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// The person's keys with one more, which no longer does what it did.
pub fn give(own: &Value, written: &str, run: &Value) -> Value {
    let mut all = without(own, written);
    all.insert(written.into(), run.clone());
    Value::Object(all)
}

/// The person's keys without this one. One that comes with the app is theirs to refuse.
pub fn take(own: &Value, key: &Bound) -> Value {
    let mut all = without(own, &key.written);
    if !key.own {
        all.insert(key.written.clone(), json!(false));
    }
    Value::Object(all)
}

/// What else a key does now.
pub fn did<'a>(rows: &'a [Row], written: &str, but: usize) -> Option<&'a str> {
    let wanted = plain(written);
    let has = |r: &Row| r.run != json!(false) && r.keys.iter().any(|k| plain(&k.written) == wanted);
    rows.iter().enumerate().find(|(i, r)| *i != but && has(r)).map(|(_, r)| r.title.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_given_taken_and_found() {
        let key = |written: &str, own| Bound { shown: written.to_uppercase(), written: written.into(), own };
        let row = |title: &str, id: &str, keys| Row { title: title.into(), category: "Tabs".into(), id: id.into(), run: json!(id), keys };
        let rows = [row("Open new tab", "tab.new", vec![key("ctrl+shift+t", false)]), row("Close the tab", "tab.close", vec![key("f4", true)])];
        let own = json!({ "f4": "tab.close" });
        assert_eq!(give(&own, "f5", &rows[0].run), json!({ "f4": "tab.close", "f5": "tab.new" }));
        assert_eq!(take(&own, &rows[1].keys[0]), json!({}));
        assert_eq!(take(&own, &rows[0].keys[0]), json!({ "f4": "tab.close", "ctrl+shift+t": false }));
        assert_eq!((did(&rows, "f4", 0), did(&rows, "f4", 1), did(&rows, "f9", 0)), (Some("Close the tab"), None, None));
        let has = |words: &str| rows.iter().filter(|r| r.has(&words.split(' ').map(String::from).collect::<Vec<_>>())).count();
        assert_eq!([has("tab"), has("ctrl+shift new"), has("nothing")], [2, 1, 0]);
        assert_eq!(["ctrl+t", "control t", "shift+ctrl+t", "ctrl+", "f4", "ctrl+x", "alt+t", "ctrl w"].map(has), [1, 1, 1, 1, 1, 0, 0, 0]);
        let by = |key: &str| rows.iter().filter(|r| r.runs_by(Chord::parse(key).unwrap())).count();
        assert_eq!(["shift+ctrl+t", "ctrl+t", "f4"].map(by), [1, 0, 1]);
    }

    #[test]
    fn keys_are_found_by_what_people_call_them() {
        let has = |written: &str, words: &str| {
            let key = Bound { shown: Chord::parse(written.split(' ').next().unwrap()).unwrap().to_string(), written: written.into(), own: false };
            let row = Row { title: "It".into(), category: String::new(), id: String::new(), run: json!("x"), keys: vec![key] };
            row.has(&words.split(' ').map(String::from).collect::<Vec<_>>())
        };
        for (written, words) in [("ctrl++", "ctrl++"), ("shift+page_up", "pageup"), ("shift+page_up", "shift page up"), ("super+k", "cmd+k"), ("alt+left", "option left"), ("escape", "esc"), ("ctrl+enter", "ctrl+return"), ("ctrl+a c", "ctrl+a c")] {
            assert!(has(written, words), "{words} does not find {written}");
        }
        assert!(!has("ctrl+shift+left", "ctrl+t") && !has("ctrl+-", "ctrl++"));
    }

    #[test]
    fn a_key_is_the_same_however_it_was_written() {
        let own = json!({ "shift+ctrl+t": "tab.close", "ctrl+a c": "tab.new" });
        assert_eq!(give(&own, "ctrl+shift+t", &json!("tab.new")), json!({ "ctrl+a c": "tab.new", "ctrl+shift+t": "tab.new" }));
        assert_eq!(did(&[Row { title: "It".into(), category: String::new(), id: String::new(), run: json!("x"), keys: vec![Bound { shown: String::new(), written: "shift+ctrl+t".into(), own: true }] }], "ctrl+shift+t", 9), Some("It"));
    }
}
