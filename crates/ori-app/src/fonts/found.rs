//! The fonts of the system as they were last found, kept in a file, so that a start opens them
//! without looking for any. It is a memory and no setting: without it, or if a font is another
//! by now, they are looked for again.

use ori_config::file::{How, replace};
use ori_render::ori_font::Found;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// A font as a desktop names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Wish {
    pub family: String,
    /// From 1 to 1000, where 400 is regular.
    pub weight: f32,
}

/// When each folder of fonts, and each place where one is preferred to others, was last changed:
/// if any was, the fonts may be others than before.
pub fn installed<'a>(places: impl Iterator<Item = &'a PathBuf>) -> String {
    places.map(|path| stamp(path).map_or(0, |s| s.1).to_string()).collect::<Vec<_>>().join(" ")
}

/// A font that was found, and what the desktop had asked for then. Another wish means that the
/// person chose another font since.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub wish: Option<Wish>,
    /// Those of plain and of bold text that the files were picked for, since a family may have
    /// one for each. None if they are the same for all.
    pub weights: Option<(f32, f32)>,
    pub found: Found,
}

/// How large a file is and when it was written, so that another one is not taken for it.
fn stamp(path: &Path) -> Option<(u64, u128)> {
    let file = path.metadata().ok()?;
    Some((file.len(), file.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos()))
}

/// Nothing that would end a line or a part of one can be kept.
fn fits(text: &str) -> bool {
    !text.contains(['\t', '\n', '\r'])
}

/// By `Font`, and then those of bold and of slanted text, which only a person names.
pub(super) const NAMES: [&str; 4] = ["fixed", "interface", "bold", "slanted"];

/// Each of the first few names if its files are still as they were, and whether what is installed is as it
/// was too.
pub fn read<const N: usize>(path: &Path, installed: &str) -> (bool, [Option<Known>; N]) {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let same = text.lines().next().is_some_and(|l| l == format!("installed\t{installed}"));
    (same, std::array::from_fn(|at| parse(&text, NAMES[at])))
}

pub(super) fn parse(text: &str, name: &str) -> Option<Known> {
    let mut lines = text.lines().map(|l| l.split('\t').collect::<Vec<_>>()).skip_while(|l| l[0] != name);
    let head = lines.next()?;
    let [_, family, wished, weight, plain, bold] = head[..] else { return None };
    let wish = if wished.is_empty() { None } else { Some(Wish { family: wished.into(), weight: weight.parse().ok()? }) };
    // No font is as light as 0.
    let weights = Some((plain.parse().ok()?, bold.parse().ok()?)).filter(|w| *w != (0.0, 0.0));
    let mut files = [const { None }; 4];
    for line in lines.take_while(|l| l[0] == "file") {
        let [_, style, length, time, index, path] = line[..] else { return None };
        let path = PathBuf::from(path);
        // One style that is gone makes the others doubtful: the family was changed.
        if stamp(&path)? != (length.parse().ok()?, time.parse().ok()?) {
            return None;
        }
        *files.get_mut(style.parse::<usize>().ok()?)? = Some((path, index.parse().ok()?));
    }
    // One that is only known by its name has none at all.
    if files[0].is_none() && files.iter().any(Option::is_some) {
        return None;
    }
    Some(Known { wish, weights, found: Found { family: family.into(), files } })
}

/// Keeps them all. A full disk costs the next start a search and is no problem to tell.
pub fn write(path: &Path, installed: &str, fonts: &[Option<Known>]) {
    let mut text = format!("installed\t{installed}\n");
    for (name, known) in NAMES.into_iter().zip(fonts) {
        let lines = known.as_ref().and_then(|k| lines(name, k));
        text.push_str(&lines.unwrap_or_default());
    }
    let folder = path.parent().map_or(Ok(()), std::fs::create_dir_all);
    let _ = folder.and_then(|()| replace(path, text.as_bytes(), How::default()));
}

pub(super) fn lines(name: &str, known: &Known) -> Option<String> {
    let (wished, weight) = known.wish.as_ref().map_or(("", 0.0), |w| (w.family.as_str(), w.weight));
    if !fits(&known.found.family) || !fits(wished) {
        return None;
    }
    let (plain, bold) = known.weights.unwrap_or_default();
    let mut out = format!("{name}\t{}\t{wished}\t{weight}\t{plain}\t{bold}\n", known.found.family);
    for (style, file) in known.found.files.iter().enumerate() {
        let Some((path, index)) = file else { continue };
        let (length, time) = stamp(path)?;
        let path = path.to_str().filter(|p| fits(p))?;
        writeln!(out, "file\t{style}\t{length}\t{time}\t{index}\t{path}").ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test").join(format!("found-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn font(&self, family: &str, wish: &str) -> Option<Known> {
            let file = |style: &str| {
                let path = self.0.join(format!("{family}-{style}.ttf"));
                std::fs::write(&path, style).unwrap();
                Some((path, 0))
            };
            let wish = (!wish.is_empty()).then(|| Wish { family: wish.into(), weight: 500.0 });
            let weights = wish.as_ref().map(|_| (350.5, 910.0));
            Some(Known { wish, weights, found: Found { family: family.into(), files: [file("Regular"), None, file("Italic"), None] } })
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn what_was_found_is_known_until_a_file_of_it_changes() {
        let folder = Folder::new("known");
        let memory = folder.0.join("state/fonts");
        assert_eq!(read(&memory, "1"), (false, [None, None]));
        let both = [folder.font("Some Mono", ""), folder.font("Some Sans", "Some Sans")];
        write(&memory, "1", &both);
        assert_eq!(read(&memory, "1"), (true, both.clone()));
        assert_eq!(read(&memory, "2"), (false, both.clone()), "they are in use until others are found");
        // The other one is not in doubt for it.
        std::fs::write(folder.0.join("Some Sans-Italic.ttf"), "drawn anew").unwrap();
        assert_eq!(read(&memory, "1").1, [both[0].clone(), None]);
        std::fs::remove_file(folder.0.join("Some Mono-Regular.ttf")).unwrap();
        assert_eq!(read(&memory, "1").1, [None, None]);
    }

    #[test]
    fn a_damaged_memory_is_none() {
        let folder = Folder::new("damaged");
        let memory = folder.0.join("fonts");
        write(&memory, "1", &[None, folder.font("Some Sans", "")]);
        let whole = std::fs::read_to_string(&memory).unwrap();
        let without_regular: String = whole.lines().filter(|l| !l.starts_with("file\t0")).map(|l| format!("{l}\n")).collect();
        for damaged in ["interface", "interface\tSome Sans", &whole.replace("\t0\t0\n", "\n"), &whole.replace("file\t2", "file\t9"), &whole.replace("file\t0\t", "file\t0\tx"), &without_regular] {
            std::fs::write(&memory, damaged).unwrap();
            assert_eq!(read(&memory, "1").1, [None, None], "{damaged}");
        }
    }

    #[test]
    fn a_name_that_would_break_the_file_is_not_kept() {
        let folder = Folder::new("names");
        let memory = folder.0.join("fonts");
        let good = folder.font("Some Mono", "");
        write(&memory, "1", &[good.clone(), folder.font("Some Sans", "two\nlines")]);
        assert_eq!(read(&memory, "1").1, [good, None]);
    }
}
