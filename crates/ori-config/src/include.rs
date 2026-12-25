//! Settings files that take in others. What a file says itself counts more than what it takes
//! in, and of those the later more than the earlier.

use crate::{MOST_BYTES, Problem, Settings, TOO_LARGE, json, load, problem_at, read_over};
use ori_core::Registry;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};
use toml_edit::Document;

/// The word at the top of a file that names others.
pub(crate) const INCLUDE: &str = "include";
/// How many files one start reads, and how many one below the other. More is a mistake.
const MOST: usize = 64;
const DEEPEST: usize = 8;

const MISSING: &str = "Included file {file} was not found. Check the name or create the file. It will load as soon as it exists.";
const CIRCLE: &str = "Included file {file} loops back to this file and was skipped. Remove one of the `include` entries to break the loop.";
const MANY: &str = "Too many included files or levels (at most 64 files and 8 levels deep). {file} and later files were skipped. Use fewer files or levels.";
const FORM: &str = "The `include` setting has the wrong format. Use a list of file names in quotes, such as `include = [\"colors.toml\"]`.";

/// What a file and all that it takes in say together.
#[derive(Debug)]
pub struct Gathered {
    pub settings: Settings,
    /// Those of the file itself come first.
    pub problems: Vec<Problem>,
    /// Every other file that was named, whether it is there or not, to be watched. What a later
    /// one says counts more.
    pub files: Vec<PathBuf>,
    /// Whether all that is there could be read. A file that is written at this moment is no
    /// reason to drop what it said before.
    pub whole: bool,
}

struct Gathering<'a, H> {
    registry: &'a Registry<H>,
    absent: &'a [String],
    home: Option<&'a Path>,
    found: Gathered,
    /// The files that are being read, one taken in by the other.
    within: Vec<PathBuf>,
    /// How many were read. One that several name is read for each, and counts each time.
    read: usize,
    /// How large they are together, in bytes.
    size: u64,
}

/// Reads the text of the settings file at a path and the files that it names. The text is given,
/// as it may have changes that are not in the file yet. Only one that is no TOML is an error.
pub fn gather<H>(path: &Path, text: &str, registry: &Registry<H>, absent: &[String], home: Option<&Path>) -> Result<Gathered, Problem> {
    let found = Gathered { settings: Settings::default(), problems: Vec::new(), files: Vec::new(), whole: true };
    let mut gathering = Gathering { registry, absent, home, found, within: Vec::new(), read: 0, size: 0 };
    let mut problems = gathering.file(path, text)?;
    problems.append(&mut gathering.found.problems);
    Ok(Gathered { problems, ..gathering.found })
}

/// The same as [`problem_at`] for a value that may stand in one of the files that were taken in.
pub fn problem_among(text: &str, files: &[PathBuf], path: &[&str], what: impl Into<String>) -> Problem {
    let says = |text: &str| Document::parse(text).is_ok_and(|d| path.iter().try_fold(d.as_item(), |item, name| item.get(name)).is_some());
    let other = files.iter().rev().filter(|_| !says(text)).find_map(|file| Some((file, load(file).ok()??)).filter(|(_, text)| says(text)));
    match other {
        Some((file, text)) => Problem { file: Some(file.clone()), ..problem_at(&text, path, what) },
        None => problem_at(text, path, what),
    }
}

impl<H> Gathering<'_, H> {
    /// Takes in what a file names, lays over it what it says, and gives what is wrong with it.
    fn file(&mut self, path: &Path, text: &str) -> Result<Vec<Problem>, Problem> {
        // A file that is broken anywhere takes in nothing.
        let (named, mut problems) = names(text)?;
        self.within.push(real(path));
        for name in named {
            if self.read >= MOST || self.within.len() > DEEPEST {
                problems.push(problem_at(text, &[INCLUDE], MANY.replace("{file}", &name)));
                break;
            }
            if let Err(what) = self.take_in(path, &name) {
                problems.push(problem_at(text, &[INCLUDE], what));
            }
        }
        self.within.pop();
        problems.extend(read_over(text, self.registry, self.absent, &mut self.found.settings)?);
        problems.sort_by_key(|p| (p.line, p.column));
        Ok(problems)
    }

    /// Takes in one file, or says why it is not.
    fn take_in(&mut self, from: &Path, name: &str) -> Result<(), String> {
        self.read += 1;
        let file = self.place(from, name);
        if self.within.contains(&real(&file)) {
            return Err(CIRCLE.replace("{file}", name));
        }
        let read = load(&file);
        let missing = matches!(read, Ok(None));
        let read = match read {
            Ok(None) => Ok(Vec::new()),
            Ok(Some(text)) => {
                self.size += text.len() as u64;
                if self.size > MOST_BYTES { Err(Problem::new(&text, None, TOO_LARGE)) } else { self.file(&file, &text) }
            }
            Err(problem) => Err(problem),
        };
        self.found.files.retain(|f| *f != file);
        self.found.files.push(file.clone());
        let wrong = read.unwrap_or_else(|problem| {
            self.found.whole = false;
            vec![problem]
        });
        for problem in wrong.into_iter().map(|p| Problem { file: Some(file.clone()), ..p }) {
            if !self.found.problems.contains(&problem) {
                self.found.problems.push(problem);
            }
        }
        if missing { Err(MISSING.replace("{file}", name)) } else { Ok(()) }
    }

    /// The file that is meant by a name in another. It is looked for beside that one, by the
    /// path that one was read by, even if that is a link.
    fn place(&self, from: &Path, name: &str) -> PathBuf {
        let home = name.strip_prefix('~').filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']));
        if let (Some(rest), Some(home)) = (home, self.home) {
            return home.join(rest.trim_start_matches(['/', '\\']));
        }
        let whole = from.parent().map_or_else(|| name.into(), |folder| folder.join(name));
        // Without `.`, so that the same file is watched once.
        whole.components().filter(|c| *c != Component::CurDir).collect()
    }
}

/// The files that a text names, and what is wrong with how it does.
fn names(text: &str) -> Result<(Vec<String>, Vec<Problem>), Problem> {
    let document = Document::parse(text).map_err(|e| Problem::new(text, e.span(), e.message()))?;
    let Some(item) = document.get(INCLUDE) else { return Ok(Default::default()) };
    let given = match json(item) {
        one @ Value::String(_) => vec![one],
        Value::Array(all) => all,
        _ => vec![Value::Null],
    };
    let named: Vec<_> = given.iter().filter_map(Value::as_str).filter(|n| !n.is_empty()).map(String::from).collect();
    let wrong = if named.len() < given.len() { vec![problem_at(text, &[INCLUDE], FORM)] } else { Vec::new() };
    Ok((named, wrong))
}

/// By which a file is known, whatever leads to it.
fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.into())
}
