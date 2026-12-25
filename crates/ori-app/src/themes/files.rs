//! The files of the themes that a person makes: written whole or not at all, and never over
//! one that is not theirs to lose.

use super::file_name;
use crate::theme;
use ori_config::file::{How, replace};
use ori_theme::{Scheme, Shade};
use std::path::{Path, PathBuf};

/// The name of a theme without the word that tells its halves apart.
fn bare(name: &str) -> &str {
    let cut = |word: &str| name.len().checked_sub(word.len()).filter(|&at| name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(word)).map(|at| name[..at].trim_end());
    cut(" light").or_else(|| cut(" dark")).unwrap_or(name)
}

fn is_light(name: &str) -> bool {
    bare(name).len() < name.len() && name.to_lowercase().ends_with(" light")
}

/// What two halves are called under one name: the light one of `Paper` is `Paper Light`.
fn both(name: &str) -> [String; 2] {
    [if is_light(name) { bare(name) } else { name }.into(), format!("{} Light", bare(name))]
}

/// The names under which the halves of a theme are found. One half alone has the name as it is.
pub fn names(name: &str, halves: &[&Scheme]) -> Vec<String> {
    let whole = file_name(name.trim());
    if halves.len() < 2 {
        return vec![whole];
    }
    let [dark, light] = both(&whole);
    halves.iter().map(|h| if h.shade == Shade::Light { light.clone() } else { dark.clone() }).collect()
}

/// A theme of the person's with its light half, if that is a file as well.
pub fn whole(folder: &Path, name: &str) -> Vec<String> {
    let light = both(name)[1].clone();
    let mut all = vec![name.to_string()];
    if !is_light(name) && of(folder, &light).is_some() {
        all.push(light);
    }
    all
}

/// The file of a theme in the folder, whatever its format.
pub fn of(folder: &Path, name: &str) -> Option<PathBuf> {
    let same = |p: &PathBuf| p.file_stem().is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(name));
    std::fs::read_dir(folder).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_file()).filter(same).min()
}

/// Writes the halves. `mine` are names that may be written over, as they are what is being
/// changed. Nothing is written if any other is taken.
pub fn save(folder: &Path, name: &str, halves: &[&Scheme], mine: &[String]) -> Result<Vec<String>, String> {
    let names = names(name, halves);
    if names.iter().any(|n| n.is_empty()) {
        return Err("The color scheme name is empty. Enter a name to save.".into());
    }
    let mut places = Vec::new();
    for name in &names {
        if theme::built_in(name).is_some() {
            return Err(format!("\"{name}\" is a built-in color scheme and cannot be overwritten. Choose another name."));
        }
        let there = of(folder, name);
        if there.is_some() && !mine.iter().any(|m| m.eq_ignore_ascii_case(name)) {
            return Err(format!("A custom color scheme named \"{name}\" already exists. Choose another name."));
        }
        // One of another terminal's stays as it is, or its owner would miss what it has more.
        if let Some(other) = there.iter().find(|p| p.extension().is_none_or(|e| e != "json")) {
            return Err(format!("Cannot save over {} without losing data used by another terminal app. Save under another name.", other.display()));
        }
        places.push(there.unwrap_or_else(|| folder.join(format!("{name}.json"))));
    }
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    for ((name, scheme), place) in names.iter().zip(halves).zip(&places) {
        let text = ori_theme::export_set(&Scheme { name: name.clone(), ..(*scheme).clone() });
        // The app may be reading the file.
        replace(place, text.as_bytes(), How::default()).map_err(|e| format!("{}: {e}", place.display()))?;
    }
    Ok(names)
}

/// Another name for a theme of the person's and its light half. Gives each name with the
/// new one. Nothing is renamed if one of them is taken.
pub fn rename(folder: &Path, from: &str, to: &str) -> Result<Vec<(String, String)>, String> {
    let to = file_name(to.trim());
    if to.is_empty() {
        return Err("The new name is empty. Enter a name for the color scheme.".into());
    }
    let old = whole(folder, from);
    let new = if old.len() == 2 { both(&to).to_vec() } else { vec![to] };
    let places = old.iter().map(|n| of(folder, n).ok_or_else(|| format!("No custom color scheme is named \"{n}\". Check the name and try again."))).collect::<Result<Vec<_>, _>>()?;
    if let Some(taken) = new.iter().find(|n| theme::built_in(n).is_some() || of(folder, n).is_some_and(|p| !places.contains(&p))) {
        return Err(format!("Another color scheme is already named \"{taken}\". Choose another name."));
    }
    for (name, place) in new.iter().zip(&places) {
        let there = match place.extension() {
            Some(ending) => folder.join(format!("{name}.{}", ending.to_string_lossy())),
            None => folder.join(name),
        };
        std::fs::rename(place, there).map_err(|e| format!("{}: {e}", place.display()))?;
    }
    Ok(old.into_iter().zip(new).collect())
}

/// Deletes a theme of the person's and its light half. Gives the names of what is gone.
pub fn delete(folder: &Path, name: &str) -> Result<Vec<String>, String> {
    let all = whole(folder, name);
    for name in &all {
        let place = of(folder, name).ok_or_else(|| format!("No custom color scheme is named \"{name}\", so nothing was deleted. Check the name and try again."))?;
        std::fs::remove_file(&place).map_err(|e| format!("{}: {e}", place.display()))?;
    }
    Ok(all)
}

/// The name, or the first one like it with a number that is free.
pub fn free(folder: &Path, name: &str) -> String {
    let bare = file_name(name);
    let taken = |n: &str| theme::built_in(n).is_some() || of(folder, n).is_some();
    (1..).map(|i| if i == 1 { bare.clone() } else { format!("{bare} {i}") }).find(|n| !taken(n)).unwrap_or(bare)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{BUILT_IN_NAME, built_in, find, light_half};

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test").join(format!("made-{name}-{}", std::process::id()));
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_theme_is_saved_found_renamed_and_deleted() {
        let folder = Folder::new("saved");
        let mut dark = built_in(BUILT_IN_NAME).unwrap();
        dark.chrome.clear();
        dark.chrome.insert("accent".into(), [1, 2, 3]);
        let light = Scheme { shade: Shade::Light, ..dark.clone() };
        assert_eq!(save(&folder.0, "Mine", &[&dark, &light], &[]).unwrap(), ["Mine", "Mine Light"]);
        assert_eq!(light_half("Mine", &["Mine Light".into()]).unwrap(), "Mine Light");
        let read = find("Mine", Path::new("Mine"), &folder.0).unwrap().0;
        assert!(read.same_colors(&dark));
        assert_eq!(read.chrome, dark.chrome, "what follows from the others was written down");
        assert!(save(&folder.0, "mine", &[&dark], &[]).unwrap_err().contains("already"));
        assert!(save(&folder.0, "Brutal", &[&dark], &[]).is_err() && save(&folder.0, " ", &[&dark], &[]).is_err());
        save(&folder.0, "Mine", &[&dark], &["Mine".into()]).unwrap();
        let pairs = |all: &[(&str, &str)]| all.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert_eq!(rename(&folder.0, "Mine", "Other/one").unwrap(), pairs(&[("Mine", "Other-one"), ("Mine Light", "Other-one Light")]));
        save(&folder.0, "Alone", &[&dark], &[]).unwrap();
        assert!(rename(&folder.0, "Other-one", "Alone").is_err() && rename(&folder.0, "Alone", "Other-one Light").is_err());
        assert_eq!(rename(&folder.0, "Other-one Light", "Day").unwrap(), pairs(&[("Other-one Light", "Day")]), "the light half alone");
        assert_eq!([free(&folder.0, "Alone"), free(&folder.0, "New")], ["Alone 2", "New"]);
        assert_eq!(rename(&folder.0, "Day", "Alone Light").unwrap().len(), 1);
        assert_eq!(delete(&folder.0, "Alone").unwrap(), ["Alone", "Alone Light"]);
        assert!(of(&folder.0, "Alone Light").is_none() && delete(&folder.0, "Brutal").is_err());
        assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1, "a part of a file was left");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_beside_the_file_is_not_written_through() {
        let folder = Folder::new("link");
        std::fs::create_dir_all(&folder.0).unwrap();
        let other = folder.0.join("other");
        std::fs::write(&other, "as it was").unwrap();
        for name in ["Mine.json.part", "Mine.json"] {
            std::os::unix::fs::symlink(&other, folder.0.join(name)).unwrap();
        }
        save(&folder.0, "Mine", &[&built_in(BUILT_IN_NAME).unwrap()], &["Mine".into()]).unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "as it was");
        assert!(find("Mine", Path::new("Mine"), &folder.0).is_ok());
    }

    #[test]
    fn a_file_of_another_terminal_stays_as_it_is() {
        let folder = Folder::new("foreign");
        std::fs::create_dir_all(&folder.0).unwrap();
        std::fs::write(folder.0.join("paper.conf"), "background #ffffff\n").unwrap();
        let scheme = built_in(BUILT_IN_NAME).unwrap();
        assert!(save(&folder.0, "paper", &[&scheme], &["paper".into()]).unwrap_err().contains("another terminal"));
        assert_eq!(std::fs::read_to_string(folder.0.join("paper.conf")).unwrap(), "background #ffffff\n");
    }

    #[test]
    fn halves_have_the_names_that_they_are_found_by() {
        let dark = built_in(BUILT_IN_NAME).unwrap();
        let light = Scheme { shade: Shade::Light, ..dark.clone() };
        assert_eq!(names("Paper Dark", &[&dark, &light]), ["Paper Dark", "Paper Light"]);
        assert_eq!(names("Paper Light", &[&dark, &light]), ["Paper", "Paper Light"]);
        assert_eq!(names("Paper Light", &[&light]), ["Paper Light"]);
        assert_eq!(names("Moonlight", &[&dark, &light]), ["Moonlight", "Moonlight Light"]);
    }
}
