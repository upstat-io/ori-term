//! What the installer and the app tell each other of updates, by files in a folder that both
//! know. Both read this, so that neither writes what the other does not understand.

use std::path::PathBuf;

/// The name of the folder beside the installed versions. A Mac has it elsewhere, see [`on_a_mac`].
pub const BESIDE: &str = ".update";
/// Its time is that of the last look, whatever came of it. Whoever updates holds it.
pub const LOCK: &str = "lock";
/// When the last list was signed that was found good. Its time is that of the look that found it.
pub const SEEN: &str = "seen";
/// What the last update brought, until the version it is about has read it.
pub const NEWS: &str = "news";
/// The person was asked, by the app or by the installer, which writes the answer into it.
pub const ASKED: &str = "asked";

/// Not beside the app: whoever drags that to the bin would leave this behind in the folder of
/// all applications.
pub fn on_a_mac() -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let state = set("XDG_STATE_HOME").or_else(|| Some(set("HOME")?.join(".local/state")))?;
    Some(state.join("ori-term/update"))
}

/// What the lines say that begin with a word. A word that stands for one thing counts where it
/// comes first.
pub fn all<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines().filter_map(move |l| l.strip_prefix(word)?.strip_prefix(' '))
}

/// Whether a version closes a hole that others could use.
pub fn is_security(text: &str) -> bool {
    all(text, "security").next() == Some("yes")
}

/// What an update brought.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct News {
    pub from: String,
    pub to: String,
    pub security: bool,
    /// What is new, a line each.
    pub says: Vec<String>,
}

impl News {
    pub fn read(text: &str) -> Option<Self> {
        let one = |word| all(text, word).next().map(String::from);
        Some(Self { from: one("from")?, to: one("to")?, security: is_security(text), says: all(text, "says").map(String::from).collect() })
    }

    pub fn written(&self) -> String {
        let says: String = self.says.iter().map(|l| format!("says {l}\n")).collect();
        format!("from {}\nto {}\nsecurity {}\n{says}", self.from, self.to, if self.security { "yes" } else { "no" })
    }
}

/// What the installer was told when it asked whether to look for updates.
pub fn answer(yes: bool) -> &'static str {
    if yes { "yes\n" } else { "no\n" }
}

/// None if somebody was asked and said nothing.
pub fn answered(text: &str) -> Option<bool> {
    [true, false].into_iter().find(|yes| text.trim() == answer(*yes).trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_one_writes_the_other_reads() {
        for security in [true, false] {
            let news = News { from: "0.8.0".into(), to: "0.9.0".into(), security, says: vec!["security yes".into(), "It starts faster.".into()] };
            assert_eq!(News::read(&news.written()), Some(news));
        }
        assert_eq!([answer(true), answer(false), "", "perhaps"].map(answered), [Some(true), Some(false), None, None]);
    }

    /// Of two lines the first counts, for a list as for news.
    #[test]
    fn a_version_closes_a_hole_only_if_the_first_line_says_so() {
        let found = ["security yes\n", "security no\nsecurity yes\n", "security yes\nsecurity no\n", "security\n", "says security yes\n", ""].map(is_security);
        assert_eq!(found, [true, false, true, false, false, false]);
    }
}
