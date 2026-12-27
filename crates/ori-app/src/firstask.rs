//! Being the terminal of a Mac: what is remembered of it. Nothing runs there when an app is
//! installed, so its first start has to ask what an installer asks elsewhere. The file here says
//! whether the question is still open, or what opened files and links before us.

#[cfg(target_os = "macos")]
mod acts;

use std::fs;
use std::path::Path;

const FILE: &str = "default-terminal";
const OPEN: &str = "ask";

#[derive(Debug, Clone, PartialEq)]
pub enum Kept {
    /// Nobody was asked yet.
    Open,
    /// We are it, and these were before us.
    Ours([String; 2]),
}

impl Kept {
    pub fn read(state: &Path) -> Option<Self> {
        let text = fs::read_to_string(state.join(FILE)).ok()?;
        let lines: Vec<&str> = text.lines().collect();
        match lines[..] {
            [OPEN] => Some(Self::Open),
            [script, link] => Some(Self::Ours([script.into(), link.into()])),
            _ => None,
        }
    }

    pub fn write(&self, state: &Path) -> std::io::Result<()> {
        fs::create_dir_all(state)?;
        let text = match self {
            Self::Open => format!("{OPEN}\n"),
            Self::Ours(before) => before.join("\n") + "\n",
        };
        fs::write(state.join(FILE), text)
    }

    pub fn forget(state: &Path) -> std::io::Result<()> {
        fs::remove_file(state.join(FILE))
    }
}

/// Before anything is written there: a version that ran here before has left something behind, and
/// whoever updates is not asked.
pub fn begin(settings: &Path, state: &Path) {
    if !settings.exists() && !state.exists() {
        // If it fails nothing is asked, and the settings have the same.
        let _ = Kept::Open.write(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Trial(PathBuf);

    impl Trial {
        fn new(name: &str) -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/firstask-{name}-{}", std::process::id()));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }

        fn begun(&self) -> Option<Kept> {
            let state = self.0.join("state/ori-term");
            begin(&self.0.join("settings.toml"), &state);
            Kept::read(&state)
        }
    }

    impl Drop for Trial {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_new_installation_asks_until_somebody_was_asked() {
        let trial = Trial::new("new");
        assert_eq!((trial.begun(), trial.begun()), (Some(Kept::Open), Some(Kept::Open)), "the first start may have been out of the disk image");
        Kept::forget(&trial.0.join("state/ori-term")).unwrap();
        assert_eq!(trial.begun(), None);
    }

    #[test]
    fn an_update_asks_nothing() {
        let trial = Trial::new("state");
        fs::create_dir_all(trial.0.join("state/ori-term")).unwrap();
        assert_eq!(trial.begun(), None);
        let trial = Trial::new("settings");
        fs::write(trial.0.join("settings.toml"), "").unwrap();
        assert_eq!(trial.begun(), None);
        assert!(!trial.0.join("state").exists());
    }

    #[test]
    fn what_was_there_before_us_is_kept() {
        let trial = Trial::new("before");
        let ours = Kept::Ours(["com.apple.Terminal".into(), "com.example.other".into()]);
        ours.write(&trial.0).unwrap();
        assert_eq!(Kept::read(&trial.0), Some(ours));
        for broken in ["", "one\n", "a\nb\nc\n"] {
            fs::write(trial.0.join(FILE), broken).unwrap();
            assert_eq!(Kept::read(&trial.0), None, "{broken:?}");
        }
    }
}
