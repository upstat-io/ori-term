//! Newer versions of the app. `ori-setup`, which lies beside a copy that our installer put
//! there, looks, checks and installs. What is here is when it may, and what the person hears
//! of it. Without that program the copy is somebody else's to update, and nothing is asked,
//! looked for or offered.
//!
//! Nothing waits for a time: a look is due after the first picture and when something opens,
//! and only once a day has passed.

pub mod asking;
#[path = "../../ori-setup/src/keys.rs"]
mod keys;

use crate::choice::words;
use crate::system;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

pub const SETTING: &str = "app.updates";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const OWN: &str = env!("CARGO_PKG_VERSION");

/// In the folder of the updates. Its time is that of the last look, whatever came of it.
const LOOKED: &str = "lock";
/// Its time is that of the last look that found a list signed by us.
const HEARD: &str = "seen";
/// What the last update brought, until the version it is about has read it.
const NEWS: &str = "news";
/// The person was asked, by us or by the installer, which wrote the answer into it.
const ASKED: &str = "asked";

words! {
    /// Whether newer versions are looked for and installed.
    pub enum Wish {
        /// Nobody has said yet. Nothing is looked for.
        Ask = "ask",
        On = "on",
        Off = "off",
    }
}

/// A copy that updates itself.
#[derive(Debug, Clone, PartialEq)]
struct Own {
    setup: PathBuf,
    folder: PathBuf,
}

impl Own {
    /// By where the app runs from. `state` is where the installer of the Mac keeps things,
    /// whatever file the settings are read from.
    /// A build without a key can take no update, so it has none to look for or to offer.
    fn of(app: &Path, state: &Path, can: bool) -> Option<Self> {
        let beside = app.parent()?;
        let setup = beside.join(format!("ori-setup{}", std::env::consts::EXE_SUFFIX));
        let folder = if cfg!(target_os = "macos") {
            state.join("update")
        } else if cfg!(windows) {
            beside.join(".update")
        } else {
            // Each version has a folder of its own there, and this is beside them.
            beside.parent()?.join(".update")
        };
        (can && setup.is_file()).then_some(Self { setup, folder })
    }

    fn time(&self, name: &str) -> Option<SystemTime> {
        fs::metadata(self.folder.join(name)).and_then(|m| m.modified()).ok()
    }

    /// When the next look is due. A time in the future is that of a clock that was wrong.
    fn due(&self, now: SystemTime) -> SystemTime {
        self.time(LOOKED).filter(|t| *t <= now).map_or(now, |t| t + DAY)
    }

    /// What the installer was told, or that somebody was asked and said nothing.
    fn answer(&self) -> Option<Option<Wish>> {
        let said = fs::read_to_string(self.folder.join(ASKED)).ok()?;
        Some(match said.trim() {
            "yes" => Some(Wish::On),
            "no" => Some(Wish::Off),
            _ => None,
        })
    }

    fn news(&self) -> Option<News> {
        News::read(&fs::read_to_string(self.folder.join(NEWS)).ok()?)
    }

    fn run(&self, words: &[&str]) -> Result<String, String> {
        let mut command = Command::new(&self.setup);
        ori_pty::as_before(&mut command);
        system::silence(&mut command);
        let done = command.args(words).stdin(Stdio::null()).output().map_err(|e| format!("{}: {e}", self.setup.display()))?;
        let said = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
        if done.status.success() { Ok(said(&done.stdout)) } else { Err(said(&done.stderr)) }
    }
}

fn state() -> PathBuf {
    let set = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    set.or_else(|| Some(crate::settings::home()?.join(".local/state"))).unwrap_or_default().join("ori-term")
}

/// What an update brought.
#[derive(Debug, Clone, PartialEq, Default)]
struct News {
    from: String,
    to: String,
    security: bool,
    says: Vec<String>,
}

impl News {
    fn read(text: &str) -> Option<Self> {
        let all = |word: &'static str| text.lines().filter_map(move |l| l.strip_prefix(word)?.strip_prefix(' ').map(String::from));
        Some(Self { from: all("from").next()?, to: all("to").next()?, security: all("security").any(|s| s == "yes"), says: all("says").collect() })
    }
}

/// What the status bar says of it, until it was clicked or the app ends.
#[derive(Debug, Clone, PartialEq)]
enum Told {
    Offer,
    /// This version is new here.
    New(News),
    /// A version that closes a hole waits for the next start.
    Waits(News),
}

/// What came of something that took a while.
#[derive(Debug)]
pub enum Came {
    Answered(Wish),
    /// What the installer said, and whether the person had asked for it.
    Ran(Result<String, String>, bool),
}

#[derive(Default)]
pub struct Updates {
    /// Missing until the first picture is there, and for good if the copy is not ours.
    own: Option<Own>,
    /// When a look is due.
    due: Option<SystemTime>,
    runs: bool,
    told: Option<Told>,
}

impl Updates {
    /// Finds out once what there is to say, and when a look is due. Gives what the person
    /// told the installer, if the settings do not say it yet.
    fn begin(&mut self, own: Own, wish: Wish, now: SystemTime) -> Option<Wish> {
        self.due = Some(own.due(now));
        let answer = own.answer();
        if wish == Wish::Ask && answer.flatten().is_some() {
            // The settings say it from now on, and may be set back without this coming again.
            let _ = fs::write(own.folder.join(ASKED), "");
        }
        if let Some(news) = own.news().filter(|n| n.to == OWN) {
            // Only once, whatever becomes of it.
            let _ = fs::remove_file(own.folder.join(NEWS));
            self.told = Some(Told::New(news));
        } else if wish == Wish::Ask && answer.is_none() && fs::create_dir_all(&own.folder).and_then(|()| fs::write(own.folder.join(ASKED), "")).is_ok() {
            self.told = Some(Told::Offer);
        }
        self.own = Some(own);
        answer.flatten().filter(|_| wish == Wish::Ask)
    }

    /// Who looks now, if a look is due.
    fn turn(&mut self, wish: Wish, now: SystemTime) -> Option<Own> {
        if wish != Wish::On || self.runs || self.due.is_none_or(|due| now < due) {
            return None;
        }
        self.due = Some(now + DAY);
        self.runs = self.own.is_some();
        self.own.clone()
    }
}

/// Text in lines that fit a list.
fn lines(text: &str) -> Vec<String> {
    const FITS: usize = 84;
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match out.last_mut() {
            Some(line) if line.chars().count() + word.chars().count() < FITS => *line += &format!(" {word}"),
            _ => out.push(word.into()),
        }
    }
    out
}

/// How long ago the release page last had an answer that counts. What to make of it is left to
/// the person.
fn heard(when: Option<SystemTime>, now: SystemTime) -> String {
    let days = when.map(|t| now.duration_since(t).unwrap_or_default().as_secs() / DAY.as_secs());
    match days {
        None => "No successful check yet".into(),
        Some(0) => "Last successful check: today".into(),
        Some(1) => "Last successful check: yesterday".into(),
        Some(days) => format!("Last successful check: {days} days ago"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Trial(PathBuf);

    impl Trial {
        /// A copy as the installer leaves it, or one without its updater.
        fn new(name: &str, ours: bool) -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/updates-{name}-{}", std::process::id()));
            fs::create_dir_all(root.join("0.8.0")).unwrap();
            if ours {
                fs::write(root.join(format!("0.8.0/ori-setup{}", std::env::consts::EXE_SUFFIX)), "").unwrap();
            }
            Self(root)
        }

        fn own(&self) -> Option<Own> {
            Own::of(&self.0.join("0.8.0/ori-term"), &self.0.join("state"), true)
        }

        fn write(&self, name: &str, text: &str) {
            let folder = self.own().unwrap().folder;
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(name), text).unwrap();
        }

        fn begun(&self, wish: Wish) -> (Updates, Option<Wish>) {
            let mut updates = Updates::default();
            let said = updates.begin(self.own().unwrap(), wish, SystemTime::now());
            (updates, said)
        }
    }

    impl Drop for Trial {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_copy_that_something_else_put_there_is_left_to_that() {
        assert_eq!(Trial::new("packaged", false).own(), None);
        let mut updates = Updates::default();
        assert_eq!(updates.turn(Wish::On, SystemTime::now()), None);
        assert_eq!(updates.told, None);
    }

    #[test]
    fn a_build_without_a_key_neither_offers_nor_looks() {
        let trial = Trial::new("keyless", true);
        let of = |can| Own::of(&trial.0.join("0.8.0/ori-term"), &trial.0.join("state"), can);
        assert_eq!((of(true).is_some(), of(false)), (true, None));
        assert_eq!(keys::CAN, !keys::KEYS.trim().is_empty());
    }

    #[test]
    fn nothing_is_looked_for_unless_the_person_said_so() {
        let trial = Trial::new("unasked", true);
        for wish in [Wish::Ask, Wish::Off] {
            assert_eq!(trial.begun(wish).0.turn(wish, SystemTime::now() + DAY * 9), None);
        }
    }

    #[test]
    fn a_look_is_due_once_a_day() {
        let (trial, now) = (Trial::new("daily", true), SystemTime::now());
        let (mut updates, _) = trial.begun(Wish::On);
        assert!(updates.turn(Wish::On, now + Duration::from_secs(1)).is_some(), "there was none yet");
        assert_eq!(updates.turn(Wish::On, now + DAY * 2), None, "one is under way");
        updates.runs = false;
        assert_eq!(updates.turn(Wish::On, now + DAY / 2), None);
        assert!(updates.turn(Wish::On, now + DAY * 2).is_some());
        // Another start on the same day.
        trial.write(LOOKED, "");
        let (mut updates, _) = trial.begun(Wish::On);
        assert_eq!(updates.turn(Wish::On, SystemTime::now() + DAY / 2), None);
        assert!(updates.turn(Wish::On, SystemTime::now() + DAY).is_some());
    }

    #[test]
    fn long_text_loses_no_word_to_the_width() {
        let text = "Each check asks for one file. ".repeat(12);
        assert!(lines(&text).len() > 3 && lines(&text).iter().all(|l| l.len() <= 84));
        assert_eq!(lines(&text).join(" "), text.trim());
    }

    #[test]
    fn it_says_how_old_the_last_answer_is() {
        let now = SystemTime::now();
        assert_eq!(heard(None, now), "No successful check yet");
        assert_eq!([0, 1, 40].map(|d| heard(Some(now - DAY * d), now)), ["Last successful check: today", "Last successful check: yesterday", "Last successful check: 40 days ago"]);
        assert_eq!(heard(Some(now + DAY), now), "Last successful check: today", "a clock was wrong");
    }

    #[test]
    fn a_clock_that_was_wrong_holds_no_look_back() {
        let trial = Trial::new("clock", true);
        trial.write(LOOKED, "");
        let before = SystemTime::now() - DAY * 400;
        assert_eq!(trial.own().unwrap().due(before), before);
    }

    #[test]
    fn the_offer_comes_once() {
        let trial = Trial::new("offer", true);
        assert_eq!(trial.begun(Wish::Ask).0.told, Some(Told::Offer));
        assert_eq!(trial.begun(Wish::Ask).0.told, None);
        let other = Trial::new("chosen", true);
        assert_eq!(other.begun(Wish::Off).0.told, None, "whoever has chosen is not asked");
    }

    #[test]
    fn what_the_installer_was_told_counts_until_the_settings_say_it() {
        let trial = Trial::new("told", true);
        for (said, wish) in [("yes\n", Some(Wish::On)), ("no\n", Some(Wish::Off)), ("", None)] {
            trial.write(ASKED, said);
            let (updates, answer) = trial.begun(Wish::Ask);
            assert_eq!((answer, updates.told), (wish, None));
        }
        trial.write(ASKED, "yes\n");
        assert_eq!((trial.begun(Wish::Ask).1, trial.begun(Wish::Ask).1), (Some(Wish::On), None), "it is taken over once");
        trial.write(ASKED, "yes\n");
        assert_eq!(trial.begun(Wish::Off).1, None, "the settings are the later word");
    }

    #[test]
    fn a_new_version_says_once_what_it_brought() {
        let trial = Trial::new("news", true);
        trial.write(NEWS, &format!("from 0.1.0\nto {OWN}\nsecurity no\nsays It starts faster.\nsays It is smaller.\n"));
        let Some(Told::New(news)) = trial.begun(Wish::On).0.told else { panic!("nothing was said") };
        assert_eq!((news.from.as_str(), news.says.len()), ("0.1.0", 2));
        assert_eq!(trial.begun(Wish::On).0.told, None);
        // One that is not in use yet keeps its news for its own first start.
        trial.write(NEWS, "from 0.8.0\nto 99.0.0\nsecurity yes\n");
        assert_eq!(trial.begun(Wish::On).0.told, None);
        assert!(trial.own().unwrap().news().is_some_and(|n| n.security && n.says.is_empty()));
    }
}
