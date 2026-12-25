//! Text of panes, for those who want it back: a file for each, beside the one on what is
//! open. It is only read again when somebody looks at the pane.

use crate::app::App;
use crate::settings::Restore;
use ori_config::file::{How, replace};
use ori_mux::ContentId;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The last lines of a pane that are kept. People want to see where they were, not all of it.
const MOST: usize = 2000;
/// Stands under what was there before.
const RESTORED: &[u8] = b"\x1b[0;2m[Restored]\x1b[m\r\n";
const BREAK: &[u8] = b"\r\n";

/// Which panes have a file, and as of when.
#[derive(Default)]
pub struct Texts {
    known: HashMap<ContentId, Option<(bool, u64)>>,
    /// What the next writing takes along.
    pub fresh: Vec<(OsString, Vec<u8>)>,
}

/// The folder for the texts that a file speaks of.
pub fn folder(file: &Path) -> PathBuf {
    file.with_extension("")
}

fn name(content: ContentId) -> OsString {
    format!("{}.text", content.0).into()
}

impl Texts {
    /// The file of a pane, if it has one.
    pub fn of(&self, content: ContentId) -> Option<PathBuf> {
        self.known.contains_key(&content).then(|| name(content).into())
    }

    /// Takes over the text of a pane that ran elsewhere, or under another number.
    pub fn take(&mut self, from: &Path, own: &Path, content: ContentId) -> Option<PathBuf> {
        let to = folder(own).join(name(content));
        std::fs::create_dir_all(folder(own)).and_then(|()| std::fs::rename(from, &to)).ok()?;
        self.known.insert(content, None);
        Some(to)
    }
}

/// Writes them, and lets go of those that nothing speaks of any more.
pub fn write(own: &Path, fresh: &[(OsString, Vec<u8>)], named: &[PathBuf]) -> std::io::Result<()> {
    let folder = folder(own);
    if !fresh.is_empty() {
        std::fs::create_dir_all(&folder)?;
    }
    for (name, text) in fresh {
        replace(&folder.join(name), text, How { private: true, ..How::default() })?;
    }
    for old in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
        if !named.iter().any(|n| n.as_os_str() == old.file_name()) {
            let _ = std::fs::remove_file(old.path());
        }
    }
    Ok(())
}

/// What a pane shows before its shell says anything.
pub fn read(file: Option<&PathBuf>) -> Vec<u8> {
    let mut text = file.and_then(|f| std::fs::read(f).ok()).unwrap_or_default();
    // A mark on how the last command ended may follow the last line, and some shells begin
    // with an empty one.
    let mut lines = text.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1);
    while text[..lines].ends_with(&[BREAK, BREAK].concat()) {
        lines -= BREAK.len();
    }
    if text[..lines].ends_with(RESTORED) {
        text.truncate(lines);
    } else if !text.is_empty() {
        text.extend(RESTORED);
    }
    text
}

impl App {
    /// Has the text of those panes ready that changed since it was last written.
    pub fn gather_texts(&mut self) {
        let texts = &mut self.keeper.texts;
        if self.settings.now.restore != Restore::Text {
            texts.known.clear();
            return;
        }
        texts.known.retain(|content, _| self.consoles.contains_key(content) || self.asleep.contains_key(content));
        for (content, console) in &self.consoles {
            let text = console.pane.with(|t| {
                let now = Some((t.is_alternate(), t.grid().revision()));
                (texts.known.insert(*content, now) != Some(now)).then(|| t.written(MOST))
            });
            texts.fresh.retain(|(n, _)| text.is_none() || *n != name(*content));
            texts.fresh.extend(text.map(|text| (name(*content), text)));
        }
    }
}
