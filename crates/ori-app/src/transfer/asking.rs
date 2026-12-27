//! What the person is asked about files, and what becomes of the answer.

use super::files::{Incoming, Listing, Mark, Outgoing};
use super::{Open, names};
use super::rules::{Answer, Deed, End, Granted, News, Same, Shown, Wish};
use crate::app::App;
use crate::asking;
use crate::chrome::Sign;
use crate::clipboard::reading::Leave;
use crate::commands::{Declared, Outcome, act};
use crate::overlay::Open as Over;
use crate::painting::OVERLAY;
use crate::links::Reading;
use crate::opening::{News as Found, What};
use crate::picker::{Choice, Item, Picker};
use crate::settings::home;
use crate::system::{self, Folder};
use anyhow::Context;
use ori_core::{Effect, Kind, Right, Schema, Values};
use ori_mux::{ContentId, WindowId};
use ori_pty::Writer;
use ori_ui::Ruler;
use ori_vt::terminal::transfer::{Fault, Status};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::Builder;
use std::time::{Duration, Instant};

const ANSWER: &str = "transfer.answer";
const STOP: &str = "transfer.stop";
const SHOW: &str = "transfer.show";
/// How long the status bar says where files are that have come.
const SAID: Duration = Duration::from_secs(10);
/// Letters of a path in the status bar and in the question.
const SHORT: usize = 40;
const LONG: usize = 90;
/// Letters of a name that stay however little room there is, and the most of one that stands by
/// itself.
const LEAST: usize = 9;
const WHOLE: usize = 300;
/// The sizes of the text of a question and of the lines above its answers.
const ASKED: f64 = 13.0;
const ABOVE: f64 = 12.0;
/// What a list takes of its width for its edges and the space inside them.
const AROUND: f64 = 34.0;

/// A folder as the person writes it.
fn called(folder: &Path) -> String {
    let own = home().and_then(|home| Some(format!("~/{}", folder.strip_prefix(home).ok()?.display())));
    own.map_or_else(|| folder.display().to_string(), |own| own.trim_end_matches('/').into())
}

fn count(files: usize) -> String {
    if files == 1 { "1 file".into() } else { format!("{files} files") }
}

enum Part {
    Says(String),
    /// What may be shortened, as nobody here chose its length.
    Name(String),
}

/// What the person is asked.
struct Question {
    /// Stands above the answers, so that the question itself stays short.
    before: Option<&'static str>,
    parts: Vec<Part>,
}

impl Question {
    /// For a program that is known to run there. What it says of itself does not count.
    fn of(wish: &Wish, listing: Option<&Listing>, running: Option<&str>, folder: &str) -> Self {
        let says = |text: &str| Part::Says(text.into());
        let who = Part::Name(running.filter(|n| !n.is_empty()).unwrap_or("an unknown program").into());
        let into = Part::Name(folder.into());
        let size = |size: Option<u64>| size.map_or(String::new(), |s| format!(" ({})", names::size(s)));
        let what = |after: &str| match &wish.name {
            Some(name) => [Part::Name(names::top(name)), Part::Says(size(wish.size) + after)],
            None => [Part::Says(count(wish.files)), Part::Says(size(wish.size) + after)],
        };
        let (before, parts) = match (wish.deed, listing) {
            (Deed::Take, _) if wish.agreed > 0 => {
                let [what, after] = what(" from ");
                (Some("This was not part of what you allowed."), vec![says("Also save "), what, after, who, says(" in "), into, says("?")])
            }
            (Deed::Take, _) if wish.files == 0 => (Some("Names and count are unknown until you say yes."), vec![says("Save every file from "), who, says(" in "), into, says("?")]),
            (Deed::Take, _) => {
                let [what, after] = what(" in ");
                (None, vec![says("Allow "), who, says(" to save "), what, after, into, says("?")])
            }
            (Deed::Give, Some(listing)) => {
                let what = match &listing.asked[..] {
                    [path] => Part::Name(path.clone()),
                    paths => Part::Says(format!("{} files and folders", paths.len())),
                };
                let mut parts = vec![says("Allow "), who, says(" to read "), what, Part::Says(format!(" from this computer ({}, {}", count(listing.files), names::size(listing.size)))];
                if !listing.hidden.is_empty() {
                    parts.extend([says(", including hidden: "), Part::Name(listing.hidden.join(", "))]);
                }
                parts.push(says(")?"));
                (None, parts)
            }
            (Deed::Give, None) => (None, vec![says("Allow "), who, says(" to read files from this computer (not yet known which ones)?")]),
        };
        Self { before, parts }
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().filter_map(|p| if let Part::Name(name) = p { Some(name.as_str()) } else { None })
    }

    /// With each name in so many letters at most.
    fn says(&self, mut most: impl Iterator<Item = usize>) -> String {
        let one = |part: &Part| match part {
            Part::Says(text) => text.clone(),
            Part::Name(name) => names::shown(name, most.next().unwrap_or(SHORT)),
        };
        self.parts.iter().map(one).collect()
    }

    /// In a line that is as wide as this: the widest name gives way first, in its middle, for as
    /// long as that helps. With it, what stands above: names that were shortened stand there whole.
    fn fitted(&self, room: f64, mut wide: impl FnMut(&str, f64) -> f64) -> (String, Vec<String>) {
        let mut most: Vec<_> = self.names().map(|_| SHORT).collect();
        let says = loop {
            let says = self.says(most.iter().copied());
            if wide(&says, ASKED) <= room {
                break says;
            }
            let shown = self.names().enumerate().map(|(i, name)| (i, names::shown(name, most[i])));
            let long = shown.map(|(i, name)| (i, name.chars().count(), wide(&name, ASKED))).filter(|n| n.1 > LEAST);
            let Some((i, letters, _)) = long.max_by(|a, b| a.2.total_cmp(&b.2)) else { break says };
            most[i] = letters - 1;
        };
        let mut above: Vec<_> = self.before.map(String::from).into_iter().collect();
        for (name, most) in self.names().zip(most) {
            let whole = names::shown(name, WHOLE);
            if whole == names::shown(name, most) {
                continue;
            }
            let mut line = String::new();
            for letter in whole.chars() {
                line.push(letter);
                if wide(&line, ABOVE) > room {
                    line.pop();
                    above.push(std::mem::replace(&mut line, letter.into()));
                }
            }
            above.push(line);
        }
        (says, above)
    }
}

/// The answers that end it, and those for files that come, each with what stands beside it.
fn answers_to_take(wish: &Wish, same: Same, into: &str) -> Vec<(&'static str, String, Answer)> {
    let refused = if wish.agreed > 0 { "Still saves what you allowed; this transfer won't ask again" } else { "" };
    let lost = |known: String| if wish.files == 0 { "Any file in that folder may be replaced".into() } else { known };
    let replace = |known| ("Allow and overwrite (cannot be undone)", lost(known), Answer::Replace);
    let mut all = vec![("Deny once", refused.into(), Answer::Refused)];
    match same {
        // The person set that already, so there is nothing else to choose.
        Same::Replace => all.push(replace(format!("Saves in the folder {into}"))),
        Same::Number => all.extend([
            ("Allow once", format!("Saves in {into}; if a name exists, the new file gets a number added"), Answer::Once),
            replace("Existing file contents will be lost".into()),
        ]),
    }
    all
}

/// What the status bar says of one that ended, if it brought anything.
fn came(end: &End, folder: &str) -> Option<String> {
    match (&end.last, end.files) {
        (_, 0) if end.last.is_none() => None,
        (Some(last), 0 | 1) => Some(format!("Saved {} in {folder} — click to open the folder", names::shown(last, SHORT))),
        (_, files) => Some(format!("Saved {} in {folder} — click to open the folder", count(files))),
    }
}

impl App {
    /// The folder that files are put into.
    fn receives_into(&self) -> PathBuf {
        let set = self.settings.now.files.folder.clone();
        set.or_else(system::downloads).or_else(home).unwrap_or_else(std::env::temp_dir)
    }

    /// Something was said, was asked, went on or ended in some pane.
    pub fn files_said(&mut self) {
        let mut heard = Vec::new();
        for (number, open) in super::heard() {
            if let Some((&content, _)) = self.consoles.iter().find(|(_, c)| c.pane.files.0 == number) {
                self.files_said_in(content, &open);
                heard.push(content);
            } else {
                // What a pane still read while it was closed.
                super::forget(number);
            }
        }
        super::tidy();
        let shown: Vec<_> = self.session.panes().filter(|(p, _)| heard.contains(&p.content)).map(|(_, spot)| spot.window).collect();
        self.windows.iter_mut().filter(|w| shown.contains(&w.id)).for_each(|w| w.refresh());
    }

    fn files_said_in(&mut self, content: ContentId, open: &Arc<Open>) {
        let Some(writer) = self.consoles.get(&content).map(|c| c.pane.writer()) else { return };
        for news in open.desk.news() {
            match news {
                News::Refuse(teller, fault, why) => tell(&writer, teller.status("", Status::Fault(fault, why))),
                News::Canceled(teller) => tell(&writer, teller.status("", Status::Canceled)),
                News::Lost(what) => self.fail(what),
                News::Asks => {}
                // A folder may be large or on a disk that sleeps.
                News::Look(number, paths) => {
                    let (open, refused) = (open.clone(), self.settings.now.files.send == Leave::Never);
                    let look = move || {
                        let listing = if refused { Listing::default() } else { Listing::of(&paths, &home().unwrap_or_default()) };
                        open.listings().insert(number, listing);
                        if !open.desk.looked(number) {
                            open.listings().remove(&number);
                        }
                        drop(open);
                        super::wake();
                    };
                    if let Err(error) = Builder::new().name("listed".into()).spawn(look) {
                        self.fail(format!("File transfer could not check requested files: {error}"));
                    }
                }
            }
        }
        while let Some(wish) = open.desk.first() {
            let rules = &self.settings.now.files;
            match if wish.deed == Deed::Take { rules.receive } else { rules.send } {
                Leave::Ask => break,
                Leave::Always => self.answer_files(content, open, Answer::Once, wish.number, Shown::All),
                Leave::Never => self.answer_files(content, open, Answer::Refused, wish.number, Shown::All),
            }
        }
        for (deed, end) in open.desk.ends() {
            if let Some(fault) = &end.fault {
                let what = if deed == Deed::Take { "File transfer incomplete: some incoming files did not arrive" } else { "File transfer incomplete: some requested files were not sent" };
                self.fail(format!("{what}. {fault}"));
            }
            let folder = self.receives_into();
            if deed == Deed::Take && let Some(says) = came(&end, &called(&folder)) {
                self.came = Some(Came { until: Instant::now() + SAID, content, says, folder });
            }
        }
    }

    fn answer_files(&mut self, content: ContentId, open: &Arc<Open>, answer: Answer, number: u64, shown: Shown) {
        let Some(writer) = self.consoles.get(&content).map(|c| c.pane.writer()) else { return };
        let same = if answer == Answer::Replace { Same::Replace } else { self.settings.now.files.same };
        if open.desk.answer_later(number, answer, shown, same) {
            return;
        }
        let listing = open.listings().remove(&number);
        let granted = match open.desk.answer(number, answer, shown) {
            Ok(granted) => granted,
            Err(refused) => return tell(&writer, refused.and_then(|t| t.status("", Status::Fault(Fault::Refused, "the file transfer was declined")))),
        };
        self.came = None;
        let (into, notes, deed) = (self.receives_into(), super::notes(&self.settings.state()), granted.deed);
        let theirs = open.clone();
        let run = move || {
            let end = match deed {
                Deed::Take => take(granted, &into, &notes, same, &writer),
                Deed::Give => give(granted, listing.unwrap_or_default(), &writer),
            };
            theirs.desk.ended(number, deed, end);
            drop(theirs);
            super::wake();
        };
        if let Err(error) = Builder::new().name("transfer".into()).spawn(run) {
            open.desk.stop(Some(number));
            self.fail(format!("File transfer could not start: {error}"));
        }
    }

    fn contents(&self, window: WindowId) -> impl Iterator<Item = ContentId> {
        self.session.panes().filter(move |(_, spot)| spot.window == window).map(|(pane, _)| pane.content)
    }

    /// What is under way in a pane, if anything is.
    fn files_in(&self, content: ContentId) -> Option<Arc<Open>> {
        let open = super::open(self.consoles.get(&content)?.pane.files.0)?;
        // One that was killed says nothing any more, but its shell prints something.
        if self.running(content).is_some() {
            open.runs.store(true, Ordering::Relaxed);
        } else if open.runs.swap(false, Ordering::Relaxed) {
            open.desk.leave();
            super::wake();
        }
        Some(open)
    }

    fn files_asked_in(&self, window: WindowId) -> Option<(ContentId, Arc<Open>, Wish, Question)> {
        let (content, open, wish) = self.contents(window).find_map(|c| {
            let open = self.files_in(c)?;
            let wish = open.desk.first()?;
            Some((c, open, wish))
        })?;
        let asks = Question::of(&wish, open.listings().get(&wish.number), self.running(content).as_deref(), &called(&self.receives_into()));
        Some((content, open, wish, asks))
    }

    /// That a program waits for an answer, else how far one is, else what came.
    pub fn files_sign(&self, window: WindowId) -> Option<Sign> {
        if super::is_quiet() && self.came.is_none() {
            return None;
        }
        if let Some((.., asks)) = self.files_asked_in(window) {
            return Some(Sign { says: asks.says(std::iter::empty()), warns: false, leads: ANSWER });
        }
        if let Some((_, deed, progress)) = self.contents(window).find_map(|c| self.files_in(c)?.desk.running().into_iter().next()) {
            return Some(Sign { says: progress.says(deed), warns: false, leads: STOP });
        }
        let came = self.came.as_ref().filter(|c| self.contents(window).any(|p| p == c.content))?;
        Some(Sign { says: came.says.clone(), warns: false, leads: SHOW })
    }

    /// Takes back what the status bar says of files that came, when that was long enough.
    pub fn end_came(&mut self) {
        self.came = None;
        self.windows.iter_mut().for_each(|w| w.refresh());
    }

    fn ask_about_files(&mut self, at: usize) {
        let Some((content, open, wish, asks)) = self.files_asked_in(self.windows[at].id) else { return };
        let Some(pane) = self.session.showing(content).map(|(p, _)| p.id.0) else { return };
        let item = |title: &str, detail: &str, answer: Answer| {
            let choice = Choice::Sure(ANSWER.into(), asking::says(Answer::WORDS[answer as usize], pane, wish.request()));
            Item { title: title.into(), detail: detail.into(), keys: String::new(), also: String::new(), choice }
        };
        let into = names::shown(&called(&self.receives_into()), SHORT);
        let mut items: Vec<_> = match wish.deed {
            Deed::Take => answers_to_take(&wish, self.settings.now.files.same, &into).into_iter().map(|(title, detail, answer)| item(title, &detail, answer)).collect(),
            Deed::Give => {
                let hidden = open.listings().get(&wish.number).map(|l| l.hidden.join(", ")).unwrap_or_default();
                let gets = if hidden.is_empty() { "The program can read only what is listed below".into() } else { format!("Includes hidden files: {}", names::shown(&hidden, SHORT)) };
                vec![item("Deny once", "", Answer::Refused), item("Allow once", &gets, Answer::Once)]
            }
        };
        items.push(item("Deny until this pane closes", "Does not ask again for requests from this pane", Answer::Never));
        // Each path by itself, so that none is hidden among the others. They answer nothing.
        if let Some(listing) = open.listings().get(&wish.number) {
            items.extend(listing.asked.iter().map(|path| Item { title: names::shown(path, LONG), detail: String::new(), keys: String::new(), also: String::new(), choice: Choice::Value(Value::Null) }));
        }
        let (scale, width) = (self.windows[at].handle.scale_factor(), self.windows[at].size.width);
        let across = Picker::question("", Vec::new()).width().min(f64::from(width) / scale - 2.0 * OVERLAY);
        let mut ruler = Ruler { text: &mut self.text, scale };
        let (asks, above) = asks.fitted(across - AROUND, |text, size| ruler.wide(text, size));
        self.open_overlay(at, Over::list(Picker::telling(asks, above, items)), None);
    }

    /// The pane that is meant, or the first of the window for which `fits` holds.
    fn files_pane(&self, at: usize, given: &Values, fits: impl Fn(&Open) -> bool) -> anyhow::Result<(ContentId, Arc<Open>)> {
        let content = match given.get("pane").and_then(Value::as_u64) {
            Some(pane) => Some(self.content(ori_mux::PaneId(pane)).context("The pane was not found. It may have been closed.")?),
            None => self.contents(self.windows[at].id).find(|c| self.files_in(*c).is_some_and(|open| fits(&open))),
        };
        content.and_then(|c| Some((c, self.files_in(c)?))).context("No file transfer is running or waiting in this pane")
    }
}

/// Files that came, for a while.
pub struct Came {
    pub until: Instant,
    content: ContentId,
    says: String,
    folder: PathBuf,
}

fn tell(writer: &Writer, answer: Option<String>) {
    if let Some(answer) = answer {
        writer.answer(answer.into_bytes());
    }
}

fn take(granted: Granted, into: &Path, notes: &Path, same: Same, writer: &Writer) -> End {
    let Granted { teller, held, hears, stop, progress, .. } = granted;
    let opened = Folder::open(into).and_then(|folder| Ok((folder, Mark::new(notes, into)?)));
    match opened {
        Ok((folder, mark)) => Incoming::new(folder, called(into), mark, same, teller, &progress, |t| writer.answer(t.into_bytes())).run(held, &hears, &stop),
        Err(error) => {
            tell(writer, teller.status("", Status::Fault(Fault::Failed, "its folder could not be opened")));
            End { files: 0, bytes: 0, last: None, fault: Some(format!("{}: {error}", into.display())), stopped: false }
        }
    }
}

fn give(granted: Granted, listing: Listing, writer: &Writer) -> End {
    let Granted { teller, hears, stop, progress, .. } = granted;
    let outgoing = Outgoing { listing, home: home().unwrap_or_default(), teller, progress: &progress, say: |t: String| writer.write_through(t.into_bytes()) };
    outgoing.run(&hears, &stop)
}

pub fn commands() -> Vec<Declared> {
    let sure = Schema::default()
        .with_default("pane", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the pane with the file transfer. If omitted, uses a pane in this window that has one.")
        .with_default("sure", Kind::Bool, false, "Stop without asking first.");
    vec![
        act(ANSWER, "Review file transfer request", "Edit", Effect::Risks, asking::given(Answer::WORDS), |app, _, at, given| {
            let Some(answer) = asking::answer::<Answer>(given) else {
                app.ask_about_files(at);
                return Ok(Outcome::DONE);
            };
            let (content, open) = app.files_pane(at, given, |open| open.desk.first().is_some())?;
            let first = open.desk.first().context("No program is waiting for an answer")?;
            // A yes is for what was on show, and more may have been named since.
            let request = given.get("request").and_then(Value::as_u64).unwrap_or_else(|| first.request());
            if let Some(shown) = first.shown(request) {
                app.answer_files(content, &open, answer, first.number, shown);
                // The next that waits may be decided by a setting.
                drop(open);
                app.files_said();
            }
            Ok(Outcome::DONE)
        }).needs(&[Right::Files]),
        act(STOP, "Stop file transfer", "Edit", Effect::Risks, sure, |app, _, at, given| {
            let (content, open) = app.files_pane(at, given, |open| !open.desk.running().is_empty())?;
            if given.get("sure").and_then(Value::as_bool) == Some(true) {
                open.desk.stop(None);
                app.windows[at].refresh();
                return Ok(Outcome::DONE);
            }
            let pane = app.session.showing(content).map(|(p, _)| p.id.0);
            let sure = Values::from_iter([("sure".to_string(), json!(true)), ("pane".to_string(), json!(pane))]);
            let item = |title: &str, detail: &str, choice| Item { title: title.into(), detail: detail.into(), keys: String::new(), also: String::new(), choice };
            let items = vec![item("Continue file transfer", "", Choice::Value(Value::Null)), item("Stop file transfer", "Fully received files are kept", Choice::Sure(STOP.into(), sure))];
            app.open_overlay(at, Over::list(Picker::question("Stop the file transfer?", items)), None);
            Ok(Outcome::DONE)
        }).needs(&[Right::Files]),
        act(SHOW, "Open file transfer folder", "Edit", Effect::Arranges, Schema::default(), |app, event_loop, at, _| {
            let folder = app.came.as_ref().map_or_else(|| app.receives_into(), |c| c.folder.clone());
            app.linked(event_loop, Found::Open(app.windows[at].id, Ok((folder, Reading { path: String::new(), line: None, column: None }, What::Folder))));
            Ok(Outcome::DONE)
        }).needs(&[Right::Processes]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wish(files: usize, name: Option<&str>, size: Option<u64>) -> Wish {
        Wish { number: 0, deed: Deed::Take, files, name: name.map(String::from), size, agreed: 0 }
    }

    /// The question and what stands above it, where there is room for all of it.
    fn question(wish: &Wish, listing: Option<&Listing>, running: Option<&str>, folder: &str) -> String {
        let (says, above) = Question::of(wish, listing, running, folder).fitted(f64::MAX, |_, _| 0.0);
        above.into_iter().chain([says]).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_question_fits_into_its_line_and_keeps_both_ends_of_each_name() {
        let mut text = ori_render::text::Text::new(ori_render::text::TextOptions::default(), 2048);
        let mut ruler = Ruler { text: &mut text, scale: 1.0 };
        let mut wide = |text: &str, size: f64| ruler.wide(text, size);
        let room = Picker::question("", Vec::new()).width() - AROUND;
        let (who, folder, name) = ("begins-a-program-of-forty-letters-in-all", "~/begins/a/folder/of/forty/letters/i/all", "begins-a-file-of-forty-letters-in-al.tgz");
        assert!([who, folder, name].iter().all(|n| n.len() == 40));
        for wish in [wish(0, None, None), wish(1, Some(name), Some(3_000_000)), wish(3, None, None), Wish { agreed: 1, ..wish(3, None, None) }, Wish { agreed: 1, ..wish(1, Some(name), Some(3_000_000)) }] {
            let (says, above) = Question::of(&wish, None, Some(who), folder).fitted(room, &mut wide);
            assert!(wide(&says, ASKED) <= room, "{says}");
            let named = [(who, "be", "all"), (folder, "~/b", "all")].into_iter().chain(wish.name.is_some().then_some((name, "be", "tgz")));
            for (whole, begin, end) in named {
                assert!(says.split(' ').any(|word| word.starts_with(begin) && word.trim_end_matches('?').ends_with(end)), "{says}");
                assert!(says.contains(whole) || above.iter().any(|l| l == whole), "{says} {above:?}");
            }
            assert!(above.iter().all(|line| wide(line, ABOVE) <= room), "{above:?}");
            // What is lost is not cut either. It stands beside its answer, with a space between.
            let (title, detail, _) = answers_to_take(&wish, Same::Number, folder).into_iter().find(|a| a.2 == Answer::Replace).unwrap();
            assert!(wide(title, 12.0) + 16.0 + wide(&detail, 11.0) <= room, "{detail}");
            // Short names need none of this.
            let (says, above) = Question::of(&Wish { name: None, files: wish.files.min(3), ..wish }, None, Some("ssh"), "~/Downloads").fitted(room, &mut wide);
            assert!(!says.contains('\u{2026}') && above.len() <= 1, "{says} {above:?}");
        }
        // One that no line has room for stands in several.
        let long = format!("/{}", "deep/".repeat(50));
        let above = Question::of(&wish(0, None, None), None, Some("ssh"), &long).fitted(room, &mut wide).1;
        assert_eq!(above[1..].concat(), long);
    }

    #[test]
    fn the_question_says_who_and_what_and_where() {
        let asks = |wish: &Wish| question(wish, None, Some("ssh"), "~/Downloads");
        assert_eq!(asks(&wish(0, None, None)), "Names and count are unknown until you say yes. Save every file from ssh in ~/Downloads?");
        assert_eq!(asks(&wish(1, Some("a\u{202e}b.txt"), Some(3_000_000))), "Allow ssh to save ab.txt (3.0 MB) in ~/Downloads?");
        assert_eq!(asks(&wish(3, None, None)), "Allow ssh to save 3 files in ~/Downloads?");
        assert_eq!(question(&wish(0, None, None), None, None, "/x"), "Names and count are unknown until you say yes. Save every file from an unknown program in /x?");
        let more = |files, name| asks(&Wish { agreed: 1, ..wish(files, name, None) });
        assert_eq!(more(3, None), "This was not part of what you allowed. Also save 3 files from ssh in ~/Downloads?");
        assert_eq!(more(1, Some("a.txt")), "This was not part of what you allowed. Also save a.txt from ssh in ~/Downloads?");
    }

    #[test]
    fn the_answers_say_what_is_not_known_and_what_stays() {
        let beside = |wish: &Wish, same, answer| answers_to_take(wish, same, "~").into_iter().find(|a| a.2 == answer).unwrap().1;
        let more = Wish { agreed: 1, ..wish(2, None, None) };
        for same in [Same::Number, Same::Replace] {
            assert_eq!(beside(&wish(0, None, None), same, Answer::Replace), "Any file in that folder may be replaced");
            for known in [&wish(1, Some("a"), None), &wish(3, None, None), &more] {
                assert!(!beside(known, same, Answer::Replace).contains("that folder"));
            }
            assert_eq!([beside(&wish(1, Some("a"), None), same, Answer::Refused), beside(&more, same, Answer::Refused)], ["", "Still saves what you allowed; this transfer won't ask again"]);
        }
        assert_eq!(answers_to_take(&more, Same::Replace, "~").len(), 2);
    }

    #[test]
    fn hidden_files_are_named_before_anyone_agrees() {
        let give = Wish { deed: Deed::Give, ..wish(0, None, None) };
        let listing = |asked: &[&str], hidden: &[&str]| {
            let mut listing = Listing::default();
            listing.asked = asked.iter().map(|a| a.to_string()).collect();
            listing.hidden = hidden.iter().map(|a| a.to_string()).collect();
            (listing.files, listing.size) = (2, 1500);
            listing
        };
        let asks = |listing| question(&give, Some(&listing), Some("ssh"), "");
        assert_eq!(asks(listing(&["~/a\n"], &[])), "Allow ssh to read ~/a\\u{a} from this computer (2 files, 1.5 kB)?");
        assert_eq!(asks(listing(&["~", "~/b"], &[".ssh", ".env"])), "Allow ssh to read 2 files and folders from this computer (2 files, 1.5 kB, including hidden: .ssh, .env)?");
    }

    #[test]
    fn what_came_is_told_with_its_place() {
        let end = |files, last: Option<&str>| End { files, bytes: 1, last: last.map(String::from), fault: None, stopped: false };
        let says = |end| came(&end, "~/Downloads");
        assert_eq!([says(end(0, None)), says(end(1, Some("a.txt"))), says(end(3, Some("d")))], [None, Some("Saved a.txt in ~/Downloads — click to open the folder".into()), Some("Saved 3 files in ~/Downloads — click to open the folder".into())]);
    }
}
