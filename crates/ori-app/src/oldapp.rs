//! The app under the name it had before, which on a Mac stays beside this one: whoever drags a new
//! app to the others replaces only one that is called the same. Its entry in the Dock goes on
//! opening it, so people would keep the old version without noticing.

#[cfg(target_os = "macos")]
mod acts;

use std::fs;
use std::io::Result as Written;
use std::path::{Path, PathBuf};

/// What it was called where a person reads it.
const BEFORE: &str = "Ori Term";
/// It is there once the person has answered.
const FILE: &str = "old-app";

/// What came of a yes.
#[derive(Debug, Clone, PartialEq)]
pub enum Came {
    Moved,
    /// It has windows, and what is in them is the person's to close.
    Open,
    Failed(String),
}

/// The old app, if it lies beside our own and nobody was asked yet. `names` tells what an app calls
/// itself for the system, as somebody else's may have the same file name.
pub fn beside(own: &Path, state: &Path, names: impl Fn(&Path) -> Option<String>) -> Option<PathBuf> {
    let old = own.with_file_name(format!("{BEFORE}.app"));
    // A link is something that the person has set up, and may lead to our own. Ours can still have
    // that name itself, where it was updated in its place.
    let is_other = fs::symlink_metadata(&old).ok()?.is_dir() && old.canonicalize().ok()? != own.canonicalize().ok()?;
    (is_other && !state.join(FILE).exists() && names(&old)? == names(own)?).then_some(old)
}

/// Not to be asked again.
pub fn answered(state: &Path) -> Written<()> {
    fs::create_dir_all(state)?;
    fs::write(state.join(FILE), "")
}

/// Does what a yes is for. Unless the old app is gone then, the next start asks again.
pub fn put_away(old: &Path, state: &Path, is_open: impl Fn(&Path) -> bool, trash: impl Fn(&Path) -> Result<(), String>) -> Came {
    if is_open(old) {
        return Came::Open;
    }
    match trash(old) {
        // It is gone, so there is nothing to ask about even if this cannot be written down.
        Ok(()) => {
            let _ = answered(state);
            Came::Moved
        }
        Err(why) => Came::Failed(why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        /// Our own app, and a place for what is remembered.
        fn new(name: &str) -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/oldapp-{name}-{}", std::process::id()));
            fs::create_dir_all(root.join("Oriterm.app")).unwrap();
            Self(root.canonicalize().unwrap())
        }

        fn own(&self) -> PathBuf {
            self.0.join("Oriterm.app")
        }

        fn old(&self) -> PathBuf {
            self.0.join("Ori Term.app")
        }

        fn state(&self) -> PathBuf {
            self.0.join("state")
        }

        fn found(&self) -> Option<PathBuf> {
            beside(&self.own(), &self.state(), |_| Some("ours".into()))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_old_app_is_found_beside_our_own_only_and_only_if_it_is_ours() {
        let folder = Folder::new("found");
        assert_eq!(folder.found(), None, "there is none");
        fs::create_dir(folder.old()).unwrap();
        assert_eq!(folder.found(), Some(folder.old()));
        let old = folder.old();
        for other in [None, Some("theirs".to_string())] {
            assert_eq!(beside(&folder.own(), &folder.state(), |app| if app == old { other.clone() } else { Some("ours".into()) }), None, "{other:?}");
        }
        assert_eq!(beside(&old, &folder.state(), |_| Some("ours".into())), None, "it is our own");
    }

    #[test]
    #[cfg(unix)]
    fn a_link_is_left_as_it_is() {
        let folder = Folder::new("link");
        fs::create_dir(folder.0.join("elsewhere")).unwrap();
        for to in [folder.own(), folder.0.join("elsewhere"), folder.0.join("nowhere")] {
            std::os::unix::fs::symlink(&to, folder.old()).unwrap();
            assert_eq!(folder.found(), None, "{to:?}");
            fs::remove_file(folder.old()).unwrap();
        }
    }

    #[test]
    fn a_no_holds_for_good() {
        let folder = Folder::new("no");
        fs::create_dir(folder.old()).unwrap();
        answered(&folder.state()).unwrap();
        assert_eq!(folder.found(), None);
        assert!(folder.old().is_dir());
    }

    #[test]
    fn a_yes_moves_it_unless_it_is_open_and_what_did_not_work_is_asked_again() {
        let folder = Folder::new("yes");
        fs::create_dir(folder.old()).unwrap();
        let moves = |old: &Path| fs::rename(old, folder.0.join("trash")).map_err(|why| why.to_string());
        let open = put_away(&folder.old(), &folder.state(), |_| true, |_| panic!("it is open"));
        assert_eq!((open, folder.found()), (Came::Open, Some(folder.old())));
        let failed = put_away(&folder.old(), &folder.state(), |_| false, |_| Err("no".into()));
        assert_eq!((failed, folder.found()), (Came::Failed("no".into()), Some(folder.old())));
        assert_eq!(put_away(&folder.old(), &folder.state(), |_| false, moves), Came::Moved);
        assert!(!folder.old().exists() && folder.0.join("trash").is_dir());
        // Whoever puts it back wants it there.
        fs::create_dir(folder.old()).unwrap();
        assert_eq!(folder.found(), None);
    }
}
