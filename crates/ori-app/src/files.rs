//! What plugins with the right to it see and write of files. Each is on a thread of its own:
//! a folder may be on a disk that sleeps or on the network.

use crate::commands::{act, Declared, Outcome};
use crate::settings::expanded;
use ori_core::{Effect, Kind, Right, Schema, Values};
use serde_json::{Value, json};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

/// A folder with more is no place to choose from.
const MOST: usize = 10_000;
/// Bytes read at once. A long file is read in parts.
const PART: i64 = 1 << 22;

fn list(directory: &Path) -> Result<Value, String> {
    // On Windows a person may write either slash; what is answered has one kind.
    let directory: &Path = &directory.components().collect::<std::path::PathBuf>();
    let entries = std::fs::read_dir(directory).map_err(|e| format!("{}: {e}", directory.display()))?;
    // A link to a folder counts as one.
    let one = |entry: std::fs::DirEntry| Some(json!({ "name": entry.file_name().to_str()?, "path": entry.path().to_str()?, "directory": entry.path().is_dir() }));
    let mut all: Vec<_> = entries.flatten().filter_map(one).take(MOST).collect();
    all.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(all.into())
}

/// Opens what holds text. A pipe would keep the thread for good, and a device has no end.
fn open(path: &Path, how: &std::fs::OpenOptions) -> Result<(std::fs::File, u64), String> {
    let wrong = |e: std::io::Error| format!("{}: {e}", path.display());
    match std::fs::metadata(path) {
        Ok(found) if !found.is_file() => return Err(format!("{} is not a file. Check the file name and folder.", path.display())),
        _ => {}
    }
    let file = how.open(path).map_err(wrong)?;
    let size = file.metadata().map_err(wrong)?.len();
    Ok((file, size))
}

/// A part of a file, from a place or, if that is less than none, so far from its end.
fn read(path: &Path, from: i64, most: i64) -> Result<Value, String> {
    let (mut file, size) = open(path, std::fs::OpenOptions::new().read(true))?;
    let from = if from < 0 { size.saturating_sub(from.unsigned_abs()) } else { from as u64 };
    let mut part = Vec::new();
    let done = file.seek(SeekFrom::Start(from)).and_then(|_| file.take(most as u64).read_to_end(&mut part));
    done.map_err(|e| format!("{}: {e}", path.display()))?;
    // The next part begins with a character that is cut off here.
    let whole = match std::str::from_utf8(&part) {
        Err(e) if e.error_len().is_none() && e.valid_up_to() > 0 => e.valid_up_to(),
        _ => part.len(),
    };
    Ok(json!({ "text": String::from_utf8_lossy(&part[..whole]), "from": from, "next": from + whole as u64, "size": size }))
}

/// What it makes, folders too, is for the person alone: a plugin may keep there what a program
/// printed. What is there stays as it is. Windows gives a file the rights of its folder.
fn append(path: &Path, text: &str) -> Result<Value, String> {
    use std::fs::OpenOptions;
    let wrong = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = if path.exists() { open(path, OpenOptions::new().append(true))?.0 } else {
        let (mut folders, mut how) = (std::fs::DirBuilder::new(), OpenOptions::new());
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
            folders.mode(0o700);
            how.mode(0o600);
        }
        path.parent().map_or(Ok(()), |f| folders.recursive(true).create(f)).map_err(wrong)?;
        // Only a new one: a link that leads nowhere would have it made somewhere else.
        how.append(true).create_new(true).open(path).map_err(wrong)?
    };
    file.write_all(text.as_bytes()).map_err(wrong)?;
    Ok(Value::Null)
}

/// Does it where it may take long.
fn later(work: impl FnOnce() -> Result<Value, String> + Send + 'static) -> anyhow::Result<Outcome> {
    Ok(Outcome::Later(Box::new(move |_, done| {
        std::thread::Builder::new().name("files".into()).spawn(move || done(work()))?;
        Ok(())
    })))
}

pub fn commands() -> Vec<Declared> {
    let folder = Schema::default().required("directory", Kind::Path, "Path to the folder whose contents are returned. You can use `~` for the home folder.");
    let path = || Schema::default().required("path", Kind::Path, "Path to a file, not a folder. You can use `~` for the home folder.");
    let part = path()
        .with_default("from", Kind::Integer { min: i64::MIN + 1, max: i64::MAX }, 0, "Byte position to start at. Negative numbers count back from the end of the file.")
        .with_default("most", Kind::Integer { min: 1, max: PART }, 1 << 20, "Maximum number of bytes to return. Use the returned `next` value as the starting byte for the following call.");
    // Whoever outside may only read is to see the terminal, not every file the person has.
    vec![
        act("files.list", "Returns the contents of a folder", "Scripting", Effect::Risks, folder, |_, _, _, given| {
            let directory = expanded(text(given, "directory"));
            later(move || list(&directory))
        }).needs(&[Right::Files]),
        act("files.read", "Returns bytes from a file, starting at a given position", "Scripting", Effect::Risks, part, |_, _, _, given| {
            let (path, whole) = (expanded(text(given, "path")), |name: &str| given.get(name).and_then(Value::as_i64).unwrap_or(0));
            let (from, most) = (whole("from"), whole("most"));
            later(move || read(&path, from, most))
        }).needs(&[Right::Files]),
        act("files.append", "Adds text to the end of a file", "Scripting", Effect::Risks, path().required("text", Kind::Text, "Text to write. No line break is added after it."), |_, _, _, given| {
            let (path, added) = (expanded(text(given, "path")), text(given, "text").to_string());
            later(move || append(&path, &added))
        }).needs(&[Right::Files]),
    ]
}

fn text<'a>(given: &'a Values, name: &str) -> &'a str {
    given.get(name).and_then(Value::as_str).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_listed_by_name() {
        let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(format!("../../.local/test/files-{}", std::process::id()));
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::write(root.join("a"), "").unwrap();
        let all = list(&root).unwrap();
        assert_eq!((all[0]["name"].as_str(), all[0]["directory"].as_bool()), (Some("a"), Some(false)));
        assert_eq!((all[1]["name"].as_str(), all[1]["directory"].as_bool()), (Some("b"), Some(true)));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(list(&root).is_err());
    }

    #[test]
    fn a_file_is_read_in_parts_and_added_to() {
        let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(format!("../../.local/test/parts-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a");
        assert!(read(&file, 0, 9).is_err());
        append(&file, "one\n").unwrap();
        append(&file, "zwölf\n").unwrap();
        let part = |from, most| read(&file, from, most).map(|p| (p["text"].as_str().unwrap().to_string(), p["next"].as_u64().unwrap())).unwrap();
        // The third letter takes two bytes, and the part ends between them.
        assert_eq!(part(0, 7), ("one\nzw".into(), 6));
        assert_eq!(part(6, 100), ("ölf\n".into(), 11));
        assert_eq!(part(-4, 100), ("\u{fffd}lf\n".into(), 11));
        assert_eq!((part(-100, 3), part(50, 3)), (("one".into(), 3), (String::new(), 50)));
        // A folder and a device are none.
        assert!(read(&root, 0, 9).unwrap_err().contains("not a file") && append(&root, "x").is_err());
        #[cfg(unix)]
        assert!(read(Path::new("/dev/zero"), 0, 9).unwrap_err().contains("not a file"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn what_is_made_is_for_the_person_alone_and_what_is_there_stays() {
        use std::os::unix::fs::PermissionsExt;
        let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(format!("../../.local/test/own-{}", std::process::id()));
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let file = root.join("logs/a");
        append(&file, "one").unwrap();
        assert_eq!((mode(&root), mode(&root.join("logs")), mode(&file)), (0o700, 0o700, 0o600));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        append(&file, "two").unwrap();
        assert_eq!((mode(&file), std::fs::read_to_string(&file).unwrap().as_str()), (0o640, "onetwo"));
        // A link is followed to what is there, and to nothing else.
        let link = |name: &str, to: &str| {
            std::os::unix::fs::symlink(root.join(to), root.join(name)).unwrap();
            append(&root.join(name), "three")
        };
        assert!(link("good", "logs/a").is_ok() && link("bad", "elsewhere").is_err() && !root.join("elsewhere").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
