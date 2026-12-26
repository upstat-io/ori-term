//! Finding a face for what the fonts that are set lack.
//!
//! To look through the system's fonts takes from some milliseconds to a second, by how many
//! there are, and an icon has each of them opened. So a window has it done on a thread, which
//! ends when nothing is left to look for, and what was found is remembered in a file: the next
//! start opens that one font and looks for nothing.

use crate::face::{Face, Variation};
use crate::known::{Known, folders, head};
use crate::library::{Options, Style, significant, wants_color};
use fontique::{
    Attributes, Collection, CollectionOptions, FallbackKey, FontStyle, FontWeight, FontWidth, GenericFamily, QueryFamily, QueryStatus,
    Script as Tag, SourceCache, SourceKind,
};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::SystemTime;
use unicode_script::{Script, UnicodeScript};

/// Every font of the system. All who look for one open the list here.
pub(crate) fn collection() -> Collection {
    let mut all = Collection::new(CollectionOptions { shared: false, system_fonts: true });
    crate::system::fill(&mut all);
    all
}

/// The system's fonts. The list alone takes some megabytes.
pub(crate) struct System {
    pub collection: Collection,
    pub sources: SourceCache,
}

impl System {
    pub(crate) fn new() -> Self {
        Self { collection: collection(), sources: SourceCache::default() }
    }

    /// The face of a family by its name.
    pub(crate) fn named(&mut self, options: &Options, family: &str, style: Style, extra: &[Variation]) -> Option<Face> {
        self.find(options, &[QueryFamily::Named(family)], None, style, "", extra)
    }

    /// The best face among some families that has every character of `text`.
    fn find(&mut self, options: &Options, families: &[QueryFamily<'_>], script: Option<Tag>, style: Style, text: &str, extra: &[Variation]) -> Option<Face> {
        let weight = if style.bold { options.bold_weight } else { options.weight };
        let slant = if style.italic { FontStyle::Italic } else { FontStyle::Normal };
        let mut query = self.collection.query(&mut self.sources);
        query.set_families(families.iter().copied());
        query.set_attributes(Attributes::new(FontWidth::NORMAL, slant, FontWeight::new(weight)));
        if let Some(script) = script {
            query.set_fallbacks(FallbackKey::new(script, None));
        }
        let mut found = None;
        query.matches_with(|font| {
            let covers = font.charmap().is_some_and(|map| significant(text).all(|c| map.map(c).is_some_and(|g| g != 0)));
            if covers {
                found = Face::from_query(font, extra).map(|face| (face, font.family));
            }
            if found.is_some() { QueryStatus::Stop } else { QueryStatus::Continue }
        });
        drop(query);
        let (mut face, (family, at)) = found?;
        if let Some(SourceKind::Path(path)) = self.collection.family(family).and_then(|f| f.fonts().get(at).map(|f| f.source().kind().clone())) {
            face.path = Some(path);
        }
        Some(face)
    }
}

/// The script that a cluster is written in. Signs have none, nor have icons, each of which is
/// looked for by itself.
pub(crate) fn script(cluster: &str) -> Option<Script> {
    if cluster.starts_with(is_own) {
        return None;
    }
    cluster.chars().map(|c| c.script()).find(|s| !matches!(s, Script::Common | Script::Inherited))
}

/// Whether Unicode leaves it to each font what this is.
fn is_own(c: char) -> bool {
    matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{ffffd}' | '\u{100000}'..='\u{10fffd}')
}

/// Whether a face can stand in for a cluster.
pub(crate) fn fits(face: &Face, cluster: &str) -> bool {
    face.color == wants_color(cluster) && significant(cluster).all(|c| face.has(c))
}

/// The same for an icon, which any font may draw as it likes.
pub(crate) fn is_icon(face: &Face, cluster: &str) -> bool {
    cluster.starts_with(is_own) && significant(cluster).all(|c| face.has(c))
}

/// What a face is looked for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Wanted {
    /// A cluster that the asked for one lacks.
    Text(Box<str>),
    /// All that is given to a family by its name.
    Family(Box<str>),
}

/// When something last came into each folder or went.
pub(crate) fn times(folders: &[PathBuf]) -> Vec<Option<SystemTime>> {
    folders.iter().map(|f| f.metadata().and_then(|m| m.modified()).ok()).collect()
}

pub(crate) struct Finder {
    options: Options,
    system: Option<System>,
    /// Where fonts are installed. What is remembered holds until one of them changes.
    pub(crate) folders: Vec<PathBuf>,
    /// From this one on they hold what the system notes when it has read the others.
    pub(crate) notes_from: usize,
    /// How old the folders were when the list was first opened. A font that came later may not be
    /// in it. What was found then stays in use, so a list opened anew has no newer ones.
    pub(crate) seen: Vec<Option<SystemTime>>,
    /// Those in use, the ones of the options first.
    faces: Vec<Arc<Face>>,
    /// The faces found for each script in a style, which its other characters try first.
    scripts: HashMap<(Script, Style), Vec<Arc<Face>>>,
    /// Once it was looked for.
    icons: Option<Vec<Arc<Face>>>,
}

impl Finder {
    pub(crate) fn new(options: Options, system: Option<System>) -> Self {
        let notes_from = crate::system::folders().len();
        Self { options, system, folders: folders(), notes_from, seen: Vec::new(), faces: Vec::new(), scripts: HashMap::new(), icons: None }
    }

    pub(crate) fn system(&mut self) -> &mut System {
        self.open(System::new)
    }

    /// The list, which is read if it is not there.
    pub(crate) fn open(&mut self, read: impl FnOnce() -> System) -> &mut System {
        let system = self.system.take().unwrap_or_else(|| {
            let (fonts, notes) = self.folders.split_at(self.notes_from);
            let mut seen = times(fonts);
            let system = read();
            // To read the fonts may itself have the system note them, which is no change. A font
            // below one of the folders shows in the notes alone, so they count from then on.
            seen.extend(times(notes));
            if self.seen.is_empty() {
                self.seen = seen;
            }
            system
        });
        self.system.insert(system)
    }

    #[cfg(test)]
    pub(crate) fn is_unread(&self) -> bool {
        self.system.is_none()
    }

    /// The face of a family that is asked for by its name.
    pub(crate) fn named(&mut self, options: &Options, family: &str, style: Style, extra: &[Variation]) -> Option<Face> {
        self.system().named(options, family, style, extra)
    }

    /// Takes one into use that is there already.
    pub(crate) fn add(&mut self, script: Option<(Script, Style)>, face: &Arc<Face>) {
        if !self.faces.iter().any(|f| Arc::ptr_eq(f, face)) {
            self.faces.push(face.clone());
        }
        if let Some(script) = script {
            self.scripts.entry(script).or_default().push(face.clone());
        }
    }

    /// The same face for the same font, however it was come by.
    fn share(&mut self, face: Face) -> Arc<Face> {
        if let Some(same) = self.faces.iter().find(|f| f.is_same(&face)) {
            return same.clone();
        }
        let face = Arc::new(face);
        self.faces.push(face.clone());
        face
    }

    /// The fonts of the system that have icons where no character is defined. Fonts of a
    /// script put letters of their own there, so they are known by the signs of Powerline,
    /// which all with icons have. Some for text have those as well, and so few others that they
    /// come after the ones made for icons.
    fn icons(&mut self) -> Vec<Arc<Face>> {
        if let Some(icons) = &self.icons {
            return icons.clone();
        }
        let options = self.options.clone();
        let system = self.system();
        let families: Vec<_> = system.collection.family_ids().collect();
        let found: Vec<_> = families.into_iter().filter_map(|f| system.find(&options, &[QueryFamily::Id(f)], None, Style::default(), "\u{e0b0}", &[])).collect();
        let mut icons: Vec<_> = found.into_iter().map(|f| self.share(f)).collect();
        icons.sort_by_cached_key(|i| std::cmp::Reverse(('\u{e000}'..='\u{f8ff}').filter(|&c| i.has(c)).count()));
        self.icons.insert(icons).clone()
    }

    /// Looks for a sign that means something else in each font: in those the person asked for,
    /// and then where icons are.
    fn search_own(&mut self, cluster: &str, style: Style) -> Option<Arc<Face>> {
        let options = self.options.clone();
        let named: Vec<_> = options.families.iter().map(|f| QueryFamily::Named(f)).collect();
        if let Some(face) = self.system().find(&options, &named, None, style, cluster, &[]) {
            return Some(self.share(face));
        }
        self.icons().into_iter().find(|i| is_icon(i, cluster))
    }

    fn find(&mut self, what: &Wanted, style: Style) -> Option<Arc<Face>> {
        match what {
            Wanted::Text(cluster) => self.search(cluster, style),
            Wanted::Family(name) => {
                let face = self.named(&self.options.clone(), name, style, &[])?;
                // It stands in for nothing but what it is named for, so it is not taken into use.
                Some(self.faces.iter().find(|f| f.is_same(&face)).cloned().unwrap_or_else(|| Arc::new(face)))
            }
        }
    }

    /// The face for a cluster that the one asked for lacks.
    pub(crate) fn search(&mut self, cluster: &str, style: Style) -> Option<Arc<Face>> {
        let own = cluster.starts_with(is_own);
        if own && let Some(face) = self.search_own(cluster, style) {
            return Some(face);
        }
        let script = script(cluster);
        // A face already in use keeps neighbouring characters consistent. It must
        // be one of the same script: a Japanese face has some Chinese characters
        // too, and which came first would decide how all of them look.
        let used = match script {
            Some(script) => self.scripts.get(&(script, style)).and_then(|faces| faces.iter().find(|f| fits(f, cluster))),
            None if own => None,
            None => self.faces.iter().find(|f| fits(f, cluster)),
        };
        if let Some(face) = used {
            return Some(face.clone());
        }
        let options = self.options.clone();
        let mut families: Vec<QueryFamily<'_>> = options.families.iter().map(|f| QueryFamily::Named(f)).collect();
        if wants_color(cluster) {
            families.insert(0, GenericFamily::Emoji.into());
        }
        families.extend([GenericFamily::Monospace, GenericFamily::SansSerif, GenericFamily::Math, GenericFamily::Emoji].map(QueryFamily::from));
        let tag = script.and_then(|s| s.short_name().as_bytes().try_into().ok()).map(Tag::from_bytes);
        let system = self.system();
        let face = system.find(&options, &families, tag, style, cluster, &[]).or_else(|| {
            // Symbols belong to no script, so the last resort is every family.
            let all: Vec<_> = system.collection.family_ids().collect();
            let all: Vec<_> = all.into_iter().map(QueryFamily::Id).collect();
            system.find(&options, &all, None, style, cluster, &[])
        });
        let face = self.share(face?);
        if let Some(script) = script {
            self.scripts.entry((script, style)).or_default().push(face.clone());
        }
        Some(face)
    }
}

/// How to look for fonts beside what is drawn.
#[derive(Clone)]
pub struct Apart {
    /// The file that remembers what was found, if it should be.
    pub memory: Option<PathBuf>,
    /// Called on the thread when it has something for [`Fonts::arrived`](crate::Fonts::arrived).
    pub wake: Arc<dyn Fn() + Send + Sync>,
}

pub(crate) struct Found {
    pub what: Wanted,
    pub style: Style,
    pub face: Option<Arc<Face>>,
}

#[derive(Default)]
struct Work {
    wanted: VecDeque<(Wanted, Style)>,
    found: Vec<Found>,
    /// Whether there is a thread that will see what is wanted.
    running: bool,
}

/// Whatever a thread ends with, who waits for it is told.
struct Ends {
    work: Weak<Mutex<Work>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Drop for Ends {
    fn drop(&mut self) {
        // A font so broken that reading it panics has nothing to offer.
        if std::thread::panicking() && let Some(work) = self.work.upgrade() {
            let mut work = lock(&work);
            let left: Vec<_> = work.wanted.drain(..).map(|(what, style)| Found { what, style, face: None }).collect();
            work.found.extend(left);
            work.running = false;
        }
        (self.wake)();
    }
}

/// Finds what is wanted until nothing is, on a thread of its own.
fn look(finder: &Mutex<Finder>, memory: Option<&Path>, ends: &Ends) {
    let mut finder = lock(finder);
    let mut news = Vec::new();
    // Who changes the options has a search of its own from then on.
    while let Some(work) = ends.work.upgrade() {
        // It stays wanted until it is found.
        let next = lock(&work).wanted.front().cloned();
        if let Some((what, style)) = next {
            let face = finder.find(&what, style);
            // A sign that no font has is looked for again at the next start, but a name in the
            // settings that no font has would have all of them read at each.
            if face.is_some() || matches!(what, Wanted::Family(_)) {
                news.push((what.clone(), style, face.clone()));
            }
            let mut work = lock(&work);
            work.wanted.pop_front();
            work.found.push(Found { what, style, face });
            continue;
        }
        if let Some(memory) = memory {
            let head = head(&finder.options, &finder.folders);
            let news = std::mem::take(&mut news);
            // With a font that came meanwhile another one may be right, so the next start looks
            // again. The times are read after the head, which can then have no newer ones.
            if times(&finder.folders) == finder.seen {
                Known::add(memory, &head, &news);
            }
        }
        // It is rarely needed again, and the list is large.
        finder.system = None;
        let mut work = lock(&work);
        // Something may have been asked for meanwhile.
        if work.wanted.is_empty() {
            work.running = false;
            return;
        }
    }
}

/// Who looks for a face, here or on a thread.
pub(crate) struct Search {
    finder: Arc<Mutex<Finder>>,
    work: Arc<Mutex<Work>>,
    apart: Option<Apart>,
    /// What an earlier run found, once anything was missing.
    known: Option<Known>,
}

/// Nothing here is left half done where it could panic, so what another thread held is fine.
fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Search {
    pub(crate) fn new(finder: Finder, apart: Option<Apart>) -> Self {
        Self { finder: Arc::new(Mutex::new(finder)), work: Arc::default(), apart, known: None }
    }

    pub(crate) fn finder(&self) -> MutexGuard<'_, Finder> {
        lock(&self.finder)
    }

    pub(crate) fn set_apart(&mut self, apart: Apart) {
        self.apart = Some(apart);
    }

    pub(crate) fn apart(&self) -> Option<Apart> {
        self.apart.clone()
    }

    /// The system's fonts for whoever comes after this, if no thread is using them, and the times
    /// that go with them.
    pub(crate) fn into_system(self) -> Option<(System, Vec<Option<SystemTime>>)> {
        let mut finder = self.finder.try_lock().ok()?;
        Some((finder.system.take()?, std::mem::take(&mut finder.seen)))
    }

    /// What an earlier run found, if the font is still the same, or that there is none.
    pub(crate) fn recall(&mut self, what: &Wanted, style: Style) -> Option<Option<Arc<Face>>> {
        let memory = self.apart.as_ref()?.memory.as_ref()?;
        if self.known.is_none() {
            // No thread has the finder yet, as none was started before this.
            let finder = lock(&self.finder);
            let head = head(&finder.options, &finder.folders);
            drop(finder);
            self.known = Some(Known::read(memory, &head));
        }
        self.known.as_ref()?.face(what, style)
    }

    /// Has a remembered face used for what is found later. A thread that is at work knows what it
    /// found itself, and is not waited for.
    pub(crate) fn use_too(&self, cluster: &str, style: Style, face: &Arc<Face>) {
        if let Ok(mut finder) = self.finder.try_lock() {
            finder.add(script(cluster).map(|s| (s, style)), face);
        }
    }

    /// Has whoever draws ask what came, as after a look.
    pub(crate) fn wake(&self) {
        if let Some(apart) = &self.apart {
            (apart.wake)();
        }
    }

    /// What there is, or None for as long as it is looked for.
    pub(crate) fn ask(&self, what: &Wanted, style: Style) -> Option<Found> {
        let Some(apart) = &self.apart else {
            return Some(Found { what: what.clone(), style, face: self.finder().find(what, style) });
        };
        let mut work = lock(&self.work);
        work.wanted.push_back((what.clone(), style));
        if !work.running {
            let ends = Ends { work: Arc::downgrade(&self.work), wake: apart.wake.clone() };
            let (finder, memory) = (self.finder.clone(), apart.memory.clone());
            work.running = std::thread::Builder::new().name("fallback".into()).spawn(move || look(&finder, memory.as_deref(), &ends)).is_ok();
            if !work.running {
                work.wanted.clear();
                return Some(Found { what: what.clone(), style, face: self.finder().find(what, style) });
            }
        }
        None
    }

    pub(crate) fn arrived(&self) -> Vec<Found> {
        std::mem::take(&mut lock(&self.work).found)
    }

    pub(crate) fn is_busy(&self) -> bool {
        let work = lock(&self.work);
        work.running || !work.found.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_waits_is_told_even_if_a_font_breaks_the_thread() {
        let work = Arc::new(Mutex::new(Work { running: true, ..Work::default() }));
        lock(&work).wanted.push_back((Wanted::Text("★".into()), Style::default()));
        let (wake, woken) = std::sync::mpsc::channel();
        let ends = Ends { work: Arc::downgrade(&work), wake: Arc::new(move || _ = wake.send(())) };
        let thread = std::thread::spawn(move || {
            let _ends = ends;
            panic!("as a broken font may have it");
        });
        woken.recv().unwrap();
        assert!(thread.join().is_err());
        let work = lock(&work);
        assert!(!work.running && work.wanted.is_empty());
        assert!(matches!(&work.found[..], [Found { what: Wanted::Text(cluster), face: None, .. }] if &**cluster == "★"));
    }
}
