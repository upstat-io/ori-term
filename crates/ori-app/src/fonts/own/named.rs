//! The fonts that the person named in the settings. To find one by its name has the list of all
//! fonts read, on the thread that opens the window. So a file remembers what was found for a
//! name, and only one that is new is found that way.

use super::{Asked, Look};
use crate::fonts::found::{self, Known, Wish};
use ori_render::ori_font::{self, BUILT_IN, Families, Files, Font, Found};
use ori_render::text::TextOptions;
use serde_json::json;
use std::path::PathBuf;

/// What a font hangs on: the names in the order they are tried, and the weights of plain and
/// bold text, since each may have a file of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub families: Vec<String>,
    pub weights: (f32, f32),
}

impl Choice {
    /// None if the one that comes with the app is the first.
    fn of(families: &[String], weights: (f32, f32)) -> Option<Self> {
        let families: Vec<_> = families.iter().take_while(|f| !f.eq_ignore_ascii_case(BUILT_IN)).cloned().collect();
        (!families.is_empty()).then_some(Self { families, weights })
    }

    /// The same as the memory has it, in one line.
    fn wish(&self) -> Wish {
        Wish { family: json!([self.families, self.weights.1]).to_string(), weight: self.weights.0 }
    }
}

/// Which of the texts is meant, in the order of the memory: the terminal's, the interface's, and
/// in the terminal what is bold and what is slanted.
const PLACES: usize = found::NAMES.len();

/// The families of each and their files, and the weights that hold for it.
fn places(text: &mut TextOptions) -> [(&mut Families, &mut Files, (f32, f32)); PLACES] {
    let (font, interface) = (&mut text.font, &mut text.interface);
    let weights = (font.weight, font.bold_weight);
    [
        (&mut font.families, &mut font.files, weights),
        (&mut interface.families, &mut interface.files, (interface.weight, interface.bold_weight)),
        (&mut font.bold.families, &mut font.bold.files, weights),
        (&mut font.slanted.families, &mut font.slanted.files, weights),
    ]
}

/// By `places` in all of it.
#[derive(Default)]
pub struct Named {
    memory: Option<PathBuf>,
    /// What changes when a font comes or goes, and what that was like, by the memory's own words.
    places: Vec<PathBuf>,
    installed: String,
    /// One that is not installed has no family, and one that is not the same by its files alone
    /// has no files.
    known: [Option<Known>; PLACES],
    choices: [Option<Choice>; PLACES],
    /// The choices that the app began with. Only for them is anything looked for, or each font
    /// that is tried in a list would have all of them looked through.
    first: Option<[Option<Choice>; PLACES]>,
    /// Those that may be others by now.
    doubted: [bool; PLACES],
    sought: [bool; PLACES],
}

impl Named {
    /// Reads what is remembered, once.
    pub fn begin(&mut self, memory: PathBuf, rules: fn() -> Vec<PathBuf>) {
        if self.memory.is_some() {
            return;
        }
        self.places = ori_font::places().into_iter().chain(rules()).collect();
        self.installed = found::installed(self.places.iter());
        let (same, known) = found::read(&memory, &self.installed);
        (self.memory, self.known, self.doubted) = (Some(memory), known, [!same; PLACES]);
    }

    /// Has the files of those that are known opened, and no name looked up that is not there.
    pub fn dress(&mut self, text: &mut TextOptions) {
        self.choices = places(text).map(|(families, _, weights)| Choice::of(families, weights));
        self.first.get_or_insert_with(|| self.choices.clone());
        for (at, (families, files, _)) in places(text).into_iter().enumerate() {
            let Some(known) = self.remembered(at) else { continue };
            if known.found.files[0].is_some() {
                *files = known.found.files.clone();
            } else if known.found.family.is_empty() && !self.doubted[at] {
                // It may have been installed since the app began.
                let installed = found::installed(self.places.iter());
                if installed == self.installed {
                    // Bold and slanted text then have what the rest has.
                    *families = if at < 2 { vec![BUILT_IN.into()] } else { Vec::new() };
                } else {
                    (self.installed, self.doubted) = (installed, [true; PLACES]);
                }
            }
        }
    }

    /// What is known of the one that is chosen now.
    fn remembered(&self, at: usize) -> Option<&Known> {
        let wish = self.choices[at].as_ref()?.wish();
        self.known[at].as_ref().filter(|k| k.wish.as_ref() == Some(&wish))
    }

    pub(super) fn due(&mut self) -> Vec<Look> {
        let mut due = Vec::new();
        let Some(first) = self.first.as_ref().filter(|_| self.memory.is_some()).cloned() else { return due };
        for (at, first) in first.into_iter().enumerate() {
            let Some(choice) = first.filter(|_| !self.sought[at]) else { continue };
            if self.choices[at].as_ref() == Some(&choice) && (self.doubted[at] || self.remembered(at).is_none()) {
                self.sought[at] = true;
                let font = if at == Font::Interface as usize { Font::Interface } else { Font::Mono };
                due.push(Look(font, Asked::Chosen(at, choice)));
            }
        }
        due
    }

    pub(super) fn is_looking(&self) -> bool {
        self.sought != [false; PLACES]
    }

    /// Takes in what was found, and says whether it is another one than what is in use.
    pub(super) fn answered(&mut self, at: usize, choice: Choice, found: Option<Found>) -> bool {
        self.sought[at] = false;
        // Else another one was chosen meanwhile.
        if self.choices[at].as_ref() != Some(&choice) {
            return false;
        }
        let found = found.unwrap_or_default();
        // One that was not known was found by its name, and is the same.
        let changed = self.remembered(at).is_some_and(|k| k.found != found);
        self.known[at] = Some(Known { wish: Some(choice.wish()), weights: None, found });
        self.doubted[at] = false;
        for at in 0..PLACES {
            if self.doubted[at] && self.choices[at].is_none() {
                (self.known[at], self.doubted[at]) = (None, false);
            }
        }
        if let Some(memory) = self.memory.as_ref().filter(|_| self.doubted == [false; PLACES]) {
            found::write(memory, &self.installed, &self.known);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Has a folder changed so that its time shows it. That moves in steps, and what is done within
    /// one of them leaves it as it was.
    fn at_a_later_time(folder: &Path, change: impl FnOnce()) {
        let time = || std::fs::metadata(folder).unwrap().modified().unwrap();
        let before = time();
        change();
        while time() == before {
            let passing = folder.join("passing");
            std::fs::write(&passing, "").unwrap();
            std::fs::remove_file(&passing).unwrap();
        }
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test").join(format!("named-{name}-{}", std::process::id()));
            std::fs::create_dir_all(path.join("fonts")).unwrap();
            Self(path)
        }

        /// A start of the app, with a folder of its own for the system's.
        fn start(&self, text: &mut TextOptions) -> Named {
            let places = vec![self.0.join("fonts")];
            let memory = self.0.join("chosen");
            let installed = found::installed(places.iter());
            let (same, known) = found::read(&memory, &installed);
            let mut named = Named { memory: Some(memory), places, installed, known, doubted: [!same; PLACES], ..Named::default() };
            named.dress(text);
            named
        }

        fn font(&self, family: &str) -> Found {
            let path = self.0.join(format!("{family}.ttf"));
            std::fs::write(&path, family).unwrap();
            Found { family: family.into(), files: [Some((path, 0)), None, None, None] }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn asks(terminal: &str, interface: &str) -> TextOptions {
        let mut text = TextOptions::default();
        text.font.families.insert(0, terminal.into());
        text.interface.families.insert(0, interface.into());
        text
    }

    /// Answers all that is looked for, and says whether something changes.
    fn answer(named: &mut Named, with: impl Fn(&Choice) -> Option<Found>) -> Vec<bool> {
        named.due().into_iter().map(|Look(_, asked)| {
            let Asked::Chosen(at, choice) = asked else { panic!("{asked:?}") };
            let found = with(&choice);
            named.answered(at, choice, found)
        }).collect()
    }

    #[test]
    fn a_second_start_has_the_files_of_both_and_looks_for_nothing() {
        let folder = Folder::new("second");
        let fonts = ["Some Mono", "Some Sans"].map(|f| folder.font(f));
        let found = |choice: &Choice| fonts.iter().find(|f| f.family == choice.families[0]).cloned();
        let mut text = asks("Some Mono", "Some Sans");
        let mut first = folder.start(&mut text);
        assert_eq!(text, asks("Some Mono", "Some Sans"), "they are found by their names");
        assert_eq!(answer(&mut first, found), [false, false], "what is shown is right already");
        assert!(first.due().is_empty());

        let mut second = folder.start(&mut text);
        assert_eq!([&text.font.files, &text.interface.files], [&fonts[0].files, &fonts[1].files]);
        assert!(second.due().is_empty());

        // A package replaced one of them.
        std::fs::write(folder.0.join("Some Sans.ttf"), "drawn anew").unwrap();
        let mut text = asks("Some Mono", "Some Sans");
        let mut third = folder.start(&mut text);
        assert_eq!((&text.font.files, &text.interface), (&fonts[0].files, &asks("Some Mono", "Some Sans").interface));
        assert_eq!(third.due().len(), 1);
    }

    #[test]
    fn only_what_was_chosen_is_taken_from_the_memory() {
        let folder = Folder::new("only");
        let fonts = ["Some Mono", "Some Sans"].map(|f| folder.font(f));
        let found = |choice: &Choice| fonts.iter().find(|f| f.family == choice.families[0]).cloned();
        let mut text = asks("Some Mono", "Some Sans");
        answer(&mut folder.start(&mut text), found);
        type Change = fn(&mut TextOptions);
        let changes: [(Change, [bool; 2]); 6] = [
            (|_| {}, [true, true]),
            (|text| text.font.families[0] = "Other Mono".into(), [false, true]),
            (|text| text.font.families.insert(0, "Other Mono".into()), [false, true]),
            (|text| text.font.weight = 500.0, [false, true]),
            (|text| text.interface.bold_weight = 800.0, [true, false]),
            (|text| drop(text.font.families.remove(0)), [false, true]),
        ];
        for (change, known) in changes {
            let mut text = asks("Some Mono", "Some Sans");
            change(&mut text);
            let chosen = text.font.families.len() > 1;
            let mut named = folder.start(&mut text);
            assert_eq!([&text.font, &text.interface].map(|o| o.files[0].is_some()), known);
            assert_eq!(named.due().len(), known.iter().filter(|k| !**k).count() - !chosen as usize);
        }
    }

    #[test]
    fn a_font_that_came_changes_what_is_shown_after_the_start() {
        let folder = Folder::new("came");
        let (old, new) = (folder.font("Old"), folder.font("New"));
        answer(&mut folder.start(&mut asks("Mono", "Mono")), |_| Some(old.clone()));
        // Another font folder within, as a package brings it.
        at_a_later_time(&folder.0.join("fonts"), || std::fs::create_dir(folder.0.join("fonts/new")).unwrap());
        let mut text = asks("Mono", "Mono");
        let mut named = folder.start(&mut text);
        assert_eq!(text.font.files, old.files, "the start does not wait for it");
        assert_eq!(answer(&mut named, |_| Some(new.clone())), [true, true]);
        named.dress(&mut text);
        assert_eq!(text.font.files, new.files);
    }

    #[test]
    fn a_name_that_is_not_installed_is_not_looked_up_again_until_a_font_comes() {
        let folder = Folder::new("none");
        let mut text = asks("Nowhere", "Nowhere");
        assert_eq!(answer(&mut folder.start(&mut text), |_| None), [false, false]);
        assert_eq!(text.font.families[0], "Nowhere");
        let mut named = folder.start(&mut text);
        assert_eq!([&text.font.families, &text.interface.families], [&vec![BUILT_IN.to_string()]; 2]);
        assert!(named.due().is_empty());

        at_a_later_time(&folder.0.join("fonts"), || std::fs::create_dir(folder.0.join("fonts/new")).unwrap());
        let mut text = asks("Nowhere", "Nowhere");
        named.dress(&mut text);
        assert_eq!(text, asks("Nowhere", "Nowhere"), "the settings were read again, and it may be there now");
        assert_eq!(named.due().len(), 2);
        folder.start(&mut text);
        assert_eq!(text, asks("Nowhere", "Nowhere"), "so it may at the next start");
    }

    #[test]
    fn one_that_is_only_right_by_its_name_goes_on_by_it_and_is_not_looked_for_each_time() {
        let folder = Folder::new("name");
        answer(&mut folder.start(&mut asks("Odd", "Odd")), |_| Some(Found { family: "Odd".into(), ..Found::default() }));
        let mut text = asks("Odd", "Odd");
        assert!(folder.start(&mut text).due().is_empty());
        assert_eq!(text, asks("Odd", "Odd"));
    }

    #[test]
    fn bold_and_slanted_text_have_what_is_named_for_them_from_the_second_start_on() {
        let folder = Folder::new("styles");
        let fonts = ["Some Mono", "Heavy", "Script"].map(|f| folder.font(f));
        let found = |choice: &Choice| fonts.iter().find(|f| f.family == choice.families[0]).cloned();
        let asks = |bold: &str, slanted: &str| {
            let mut text = asks("Some Mono", BUILT_IN);
            text.font.bold.families = vec![bold.into()];
            text.font.slanted.families = vec![slanted.into()];
            text
        };
        assert_eq!(answer(&mut folder.start(&mut asks("Heavy", "Script")), found), [false; 3]);
        let mut text = asks("Heavy", "Script");
        assert!(folder.start(&mut text).due().is_empty());
        assert_eq!([&text.font.files, &text.font.bold.files, &text.font.slanted.files], [0, 1, 2].map(|n| &fonts[n].files));
        assert_eq!(text.interface.files, <[_; 4]>::default());

        // One that is not installed leaves such text as the rest is, and is not looked for each time.
        let mut text = asks("Nowhere", "Script");
        assert_eq!(answer(&mut folder.start(&mut text), found), [false]);
        let mut named = folder.start(&mut text);
        assert!(named.due().is_empty() && text.font.bold.families.is_empty());
        assert_eq!(text.font.slanted.files, fonts[2].files);
    }

    #[test]
    fn a_font_that_is_tried_meanwhile_is_not_looked_for() {
        let folder = Folder::new("late");
        let mut named = folder.start(&mut asks("Old", BUILT_IN));
        let Some(Look(Font::Mono, Asked::Chosen(0, old))) = named.due().pop() else { panic!("the interface has none to look for") };
        assert!(named.due().is_empty() && named.is_looking());
        named.dress(&mut asks("Tried", BUILT_IN));
        assert!(!named.answered(0, old, Some(folder.font("Old"))));
        assert_eq!((named.known[0].clone(), named.due().len()), (None, 0));
        named.dress(&mut asks("Old", BUILT_IN));
        assert_eq!(named.due().len(), 1);
    }
}
