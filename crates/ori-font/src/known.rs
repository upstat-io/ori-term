//! Which fonts were found for what the ones that are set lack, kept in a file for the next start.
//!
//! A line for each font, and after it one for each script, sign and name that it is for. It is a
//! memory and no setting: without it, or if a line makes no sense, the search is made again.

use crate::face::{Face, Variation};
use crate::library::{Options, Style};
use crate::search::{Wanted, fits, is_icon, script};
use crate::system;
use std::collections::HashMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::UNIX_EPOCH;
use unicode_script::Script;

/// The most signs and names that are remembered. Nobody sees as many, but a program can print them.
const MOST: usize = 4096;

/// A font as it was when it was found.
#[derive(Debug, Clone, PartialEq)]
struct Source {
    path: PathBuf,
    /// How large the file was and when it was written, so that another one is not taken for it.
    stamp: (u64, u128),
    index: u32,
    embolden: bool,
    skew: Option<f32>,
    variations: Vec<Variation>,
}

fn stamp(path: &Path) -> Option<(u64, u128)> {
    let file = path.metadata().ok()?;
    Some((file.len(), file.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos()))
}

impl Source {
    fn of(face: &Face) -> Option<Self> {
        let path = face.path.as_ref()?.to_path_buf();
        // It has a line of its own.
        path.to_str().filter(|p| !p.contains(['\n', '\r']))?;
        Some(Self { stamp: stamp(&path)?, path, index: face.index, embolden: face.embolden, skew: face.skew, variations: face.variations.clone() })
    }

    fn open(&self) -> Option<Arc<Face>> {
        if stamp(&self.path) != Some(self.stamp) {
            return None;
        }
        let mut face = Face::open(&self.path, self.index, self.variations.clone())?;
        (face.embolden, face.skew) = (self.embolden, self.skew);
        Some(Arc::new(face))
    }

    fn write(&self, out: &mut String) {
        let skew = self.skew.map(|s| s.to_string()).unwrap_or_default();
        let axes: Vec<_> = self.variations.iter().map(|v| format!("{}={}", String::from_utf8_lossy(&v.axis), v.value)).collect();
        let _ = writeln!(out, "font\t{}\t{}\t{}\t{}\t{skew}\t{}\t{}", self.stamp.0, self.stamp.1, self.index, self.embolden, axes.join(","), self.path.display());
    }

    fn read(line: &str) -> Option<Self> {
        let mut parts = line.splitn(7, '\t');
        let stamp = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        let (index, embolden) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        let skew = parts.next().filter(|s| !s.is_empty()).map(str::parse).transpose().ok()?;
        let axis = |text: &str| {
            let (axis, value) = text.split_once('=')?;
            Some(Variation { axis: axis.as_bytes().try_into().ok()?, value: value.parse().ok()? })
        };
        let variations = parts.next()?.split(',').filter(|a| !a.is_empty()).map(axis).collect::<Option<_>>()?;
        Some(Self { path: parts.next()?.into(), stamp, index, embolden, skew, variations })
    }
}

#[derive(Default)]
pub(crate) struct Known {
    fonts: Vec<(Source, OnceLock<Option<Arc<Face>>>)>,
    /// By the place of the font, in the order they were found. A font may be slanted or thickened
    /// for the style that it was looked for in, and is right for no other.
    scripts: Vec<((Script, Style), usize)>,
    /// The signs that belong to no script, and the families that were asked for by name.
    /// Such a family may be known not to be there.
    others: HashMap<(Wanted, Style), Option<usize>>,
}

/// Where fonts are installed, and where the system notes that it has read them. A folder that
/// is not there may come later.
pub fn folders() -> Vec<PathBuf> {
    let mut all = system::folders();
    if cfg!(not(any(windows, target_os = "macos"))) {
        let own = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        let own = own.or_else(|| Some(std::env::home_dir()?.join(".cache"))).map(|p| p.join("fontconfig"));
        all.extend([Some("/var/cache/fontconfig".into()), own].into_iter().flatten());
    }
    all
}

/// What the choice of a font hangs on besides the text: which ones are asked for, and which
/// are installed. A folder is as old as the last font that came or went.
pub(crate) fn head(options: &Options, folders: &[PathBuf]) -> String {
    let times: Vec<_> = folders.iter().map(|f| stamp(f).map_or(0, |s| s.1)).collect();
    format!("2 {:?}", (&options.families, options.weight, options.bold_weight, times))
}

fn read_style(index: &str) -> Option<Style> {
    Style::ALL.get(index.parse::<usize>().ok()?).copied()
}

impl Known {
    pub(crate) fn read(path: &Path, head: &str) -> Self {
        std::fs::read_to_string(path).ok().map(|text| Self::parse(&text, head)).unwrap_or_default()
    }

    fn parse(text: &str, head: &str) -> Self {
        let mut known = Self::default();
        let mut lines = text.lines();
        if lines.next() != Some(head) {
            return known;
        }
        // Lines after a font that makes no sense are not for the one before it.
        let mut font = None;
        for line in lines {
            match line.split_once('\t') {
                Some(("font", rest)) => {
                    font = Source::read(rest).map(|source| {
                        known.fonts.push((source, OnceLock::new()));
                        known.fonts.len() - 1
                    });
                }
                Some(("script", rest)) => {
                    let script = rest.split_once('\t').and_then(|(style, name)| Some((Script::from_short_name(name)?, read_style(style)?)));
                    known.scripts.extend(script.zip(font));
                }
                Some((kind @ ("sign" | "family" | "absent"), rest)) => {
                    let what: fn(Box<str>) -> Wanted = if kind == "sign" { Wanted::Text } else { Wanted::Family };
                    let other = rest.split_once('\t').and_then(|(style, text)| Some((what(text.into()), read_style(style)?)));
                    let place = if kind == "absent" { Some(None) } else { font.map(Some) };
                    known.others.extend(other.zip(place));
                }
                _ => {}
            }
        }
        known
    }

    /// The face for something, or that there is none. Its file is opened when it is first asked for.
    pub(crate) fn face(&self, what: &Wanted, style: Style) -> Option<Option<Arc<Face>>> {
        let open = |at: usize| {
            let (source, face) = &self.fonts[at];
            face.get_or_init(|| source.open()).clone()
        };
        let other = || match *self.others.get(&(what.clone(), style))? {
            Some(at) => open(at).map(Some),
            None => Some(None),
        };
        let Wanted::Text(cluster) = what else { return other() };
        let serves = |face: &Arc<Face>| fits(face, cluster) || is_icon(face, cluster);
        match script(cluster) {
            Some(script) => self.scripts.iter().filter(|s| s.0 == (script, style)).find_map(|s| open(s.1).filter(serves)).map(Some),
            None => other().filter(|face| face.as_ref().is_some_and(serves)),
        }
    }

    /// Adds what was found to the file. Another window of the app may have done so meanwhile, so
    /// it is read anew.
    pub(crate) fn add(path: &Path, head: &str, news: &[(Wanted, Style, Option<Arc<Face>>)]) {
        let mut known = Self::read(path, head);
        let mut changed = false;
        for (what, style, face) in news {
            let (Wanted::Text(text) | Wanted::Family(text)) = what;
            let is_kept = known.others.len() < MOST && !text.contains(['\n', '\r']);
            let Some(face) = face else {
                changed |= is_kept && known.others.insert((what.clone(), *style), None) != Some(None);
                continue;
            };
            let Some(source) = Source::of(face) else { continue };
            let at = known.fonts.iter().position(|f| f.0 == source).unwrap_or_else(|| {
                known.fonts.push((source, OnceLock::new()));
                known.fonts.len() - 1
            });
            if let Some(script) = script(text).filter(|_| matches!(what, Wanted::Text(_))) {
                let script = ((script, *style), at);
                if !known.scripts.contains(&script) {
                    known.scripts.push(script);
                    changed = true;
                }
            } else if is_kept {
                changed |= known.others.insert((what.clone(), *style), Some(at)) != Some(Some(at));
            }
        }
        if changed {
            // Only the search made again depends on it, so a full disk is no problem to tell.
            let _ = known.write(path, head);
        }
    }

    fn write(&self, path: &Path, head: &str) -> std::io::Result<()> {
        let mut text = head.to_string() + "\n";
        for ((what, style), _) in self.others.iter().filter(|o| o.1.is_none()) {
            if let Wanted::Family(name) = what {
                let _ = writeln!(text, "absent\t{}\t{name}", style.index());
            }
        }
        for (at, (source, _)) in self.fonts.iter().enumerate() {
            source.write(&mut text);
            for ((script, style), _) in self.scripts.iter().filter(|s| s.1 == at) {
                let _ = writeln!(text, "script\t{}\t{}", style.index(), script.short_name());
            }
            for ((what, style), _) in self.others.iter().filter(|o| *o.1 == Some(at)) {
                let (kind, name) = match what {
                    Wanted::Text(sign) => ("sign", sign),
                    Wanted::Family(name) => ("family", name),
                };
                let _ = writeln!(text, "{kind}\t{}\t{name}", style.index());
            }
        }
        // The folder is for whoever named it to make: if it is gone, it was taken away on purpose.
        // Whoever reads the file sees all of it or none.
        let half = path.with_extension(std::process::id().to_string());
        std::fs::write(&half, text)?;
        std::fs::rename(&half, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_memory_that_makes_no_sense_is_as_good_as_none() {
        let options = Options::default();
        let font = "font\t9\t9\t0\tfalse\t\twght=700\t/nowhere/a\tb.ttf\nscript\t2\tHani\nsign\t1\t★\n";
        let whole = Known::parse(&format!("{}\n{font}", head(&options, &[])), &head(&options, &[]));
        assert_eq!((whole.fonts.len(), whole.scripts.len(), whole.others.len()), (1, 1, 1));
        assert_eq!((&whole.fonts[0].0.path, whole.fonts[0].0.variations[0].value), (&PathBuf::from("/nowhere/a\tb.ttf"), 700.0));
        let mut written = String::new();
        whole.fonts[0].0.write(&mut written);
        assert!(font.starts_with(&written), "{written}");
        // The file is gone.
        assert!(whole.face(&Wanted::Text("★".into()), Style { bold: true, italic: false }).is_none());
        // Its signs do not go to the font before it.
        let broken = Known::parse(&format!("{}\n{font}font\tx\nsign\t0\t☆\nsign\t9\t☆\nother\n", head(&options, &[])), &head(&options, &[]));
        assert_eq!((broken.fonts.len(), broken.others.len()), (1, 1));
        // With other fonts asked for, other ones may be found.
        let other = Options { weight: 300.0, ..Options::default() };
        assert!(Known::parse(&format!("{}\n{font}", head(&options, &[])), &head(&other, &[])).fonts.is_empty());
    }
}
