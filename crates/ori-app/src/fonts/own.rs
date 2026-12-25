//! The fonts that the system uses itself, for whoever chose none. The first window has the ones
//! that a file remembers, or else those that they most likely are. If there is a doubt, a thread
//! looks through all fonts once and ends, and the next start has no doubt.

#[cfg(target_os = "linux")]
pub mod apart;
pub mod named;

use super::found::{self, Known, Wish};
use named::{Choice, Named};
use ori_render::ori_font::{self, Font, Found};
use ori_render::text::TextOptions;
use std::path::PathBuf;

/// What came of a look for one of them.
#[derive(Debug)]
pub struct Answer {
    font: Font,
    asked: Asked,
    found: Option<Found>,
}

/// What is looked for.
#[derive(Debug, Clone, PartialEq)]
enum Asked {
    /// That of the system, which may name one, for plain and bold text of these weights.
    Own(Option<Wish>, (f32, f32)),
    /// One that the person named, by its place among [`found::NAMES`].
    Chosen(usize, Choice),
}

/// A look through all fonts for one of them, for a thread.
pub struct Look(Font, Asked);

impl Look {
    pub fn run(self) -> Answer {
        let Self(font, asked) = self;
        let found = match &asked {
            Asked::Own(wish, weights) => look(Some(font), &families(wish), *weights),
            Asked::Chosen(_, choice) => look(None, &choice.families, choice.weights),
        };
        Answer { font, asked, found }
    }
}

/// The system's font of a kind, or without one just the first of the families.
fn look(kind: Option<Font>, families: &[String], weights: (f32, f32)) -> Option<Found> {
    #[cfg(target_os = "linux")]
    if let Some(found) = apart::look(kind, families, weights) {
        return found;
    }
    find(kind, families, weights)
}

fn find(kind: Option<Font>, families: &[String], weights: (f32, f32)) -> Option<Found> {
    match kind {
        Some(font) => ori_font::find(font, families, weights),
        None => ori_font::find_named(families, weights),
    }
}

/// What the system says of its fonts.
pub struct Said {
    /// Whether that is only likely, until the desktop itself was asked.
    pub guessed: bool,
    /// Where it is written which font stands for a name such as `monospace`.
    pub rules: Vec<PathBuf>,
    pub wishes: fn() -> [Option<Wish>; 2],
}

/// By `Font` in all of it.
#[derive(Default)]
pub struct Own {
    /// Where they are remembered.
    memory: Option<PathBuf>,
    /// What the fonts that are installed were like, by the memory's own words.
    installed: String,
    /// What the desktop asks for, as far as it is known.
    wishes: [Option<Wish>; 2],
    /// The weights of plain and bold text, as far as the settings say.
    weights: [(f32, f32); 2],
    known: [Option<Known>; 2],
    /// Those that were only guessed, or may be others by now.
    doubted: [bool; 2],
    /// What is looked for now.
    sought: [bool; 2],
    /// One that was found is not in use yet.
    changed: bool,
    /// Those that the person chose instead.
    pub named: Named,
}

const BOTH: [Font; 2] = [Font::Mono, Font::Interface];

/// The weights that are in use for a font: the interface has the desktop's, and those of the
/// terminal's text are settings.
fn weights(at: usize, wish: &Option<Wish>, (plain, bold): (f32, f32)) -> (f32, f32) {
    match wish {
        Some(wish) if at == Font::Interface as usize => (wish.weight, bold.max((wish.weight + 200.0).min(1000.0))),
        _ => (plain, bold),
    }
}

fn families(wish: &Option<Wish>) -> Vec<String> {
    wish.iter().map(|w| w.family.clone()).collect()
}

impl Own {
    /// Has them for the first window. No file of the desktop is read if both are remembered.
    pub fn begin(memory: PathBuf, said: Said) -> Self {
        let folders = ori_font::folders();
        let installed = found::installed(folders.iter().chain(&said.rules));
        let (same, known) = found::read(&memory, &installed);
        let known = known.map(|k| k.filter(|k| k.found.files[0].is_some()));
        let wishes = known.each_ref().map(|k| k.as_ref().and_then(|k| k.wish.clone()));
        let mut own = Self { memory: Some(memory), installed, wishes, known, doubted: [!same; 2], ..Self::default() };
        if own.known.iter().any(Option::is_none) {
            for (at, wish) in (said.wishes)().into_iter().enumerate() {
                if own.known[at].is_some() {
                    continue;
                }
                let found = ori_font::at_hand(BOTH[at], &families(&wish), &folders);
                own.known[at] = found.map(|found| Known { wish: wish.clone(), weights: None, found });
                own.doubted[at] = said.guessed || own.known[at].is_none();
                own.wishes[at] = wish;
            }
        }
        own
    }

    pub fn has_begun(&self) -> bool {
        self.memory.is_some()
    }

    /// Takes over what the desktop said before there was a reason to ask for it.
    pub fn hear(&mut self, before: Self) {
        self.named = before.named;
        for (font, wish) in BOTH.into_iter().zip(before.wishes) {
            if wish.is_some() {
                self.wished(font, wish);
            }
        }
    }

    /// The family that is used for whoever chose none.
    pub fn family(&self, font: Font) -> &str {
        self.known[font as usize].as_ref().map_or(ori_font::BUILT_IN, |k| &k.found.family)
    }

    /// Puts them in the place of what was not chosen.
    pub fn dress(&mut self, text: &mut TextOptions, chosen: [bool; 2]) {
        for (at, options) in [&mut text.font, &mut text.interface].into_iter().enumerate() {
            self.weights[at] = (options.weight, options.bold_weight);
            let Some(known) = self.known[at].as_ref().filter(|_| !chosen[at]) else { continue };
            options.files = known.found.files.clone();
            (options.weight, options.bold_weight) = weights(at, &known.wish, self.weights[at]);
        }
    }

    /// The weights that its files should be for.
    fn wanted(&self, at: usize) -> (f32, f32) {
        weights(at, &self.wishes[at], self.weights[at])
    }

    /// Whether the files are for other weights. Those that are in use stay until others are found.
    fn is_of_other_weights(&self, at: usize) -> bool {
        self.known[at].as_ref().and_then(|k| k.weights).is_some_and(|w| w != self.wanted(at))
    }

    /// What has to be looked for now. If only one is chosen, the system's is looked for in its
    /// place too: both are remembered or none is, and else every start would look.
    pub fn due(&mut self, chosen: [bool; 2]) -> Vec<Look> {
        let mut due = self.named.due();
        if self.memory.is_none() || chosen == [true; 2] {
            return due;
        }
        for (at, font) in BOTH.into_iter().enumerate() {
            if !self.sought[at] && (self.doubted[at] || !chosen[at] && self.is_of_other_weights(at)) {
                self.sought[at] = true;
                due.push(Look(font, Asked::Own(self.wishes[at].clone(), self.wanted(at))));
            }
        }
        due
    }

    /// The desktop says which one it is set to. True if that is news.
    pub fn wished(&mut self, font: Font, wish: Option<Wish>) -> bool {
        let at = font as usize;
        let new = self.wishes[at] != wish;
        self.wishes[at] = wish;
        self.doubted[at] |= new;
        new
    }

    /// Takes in what was found, and says whether something changes now. All are waited for, so
    /// that what is open changes once.
    pub fn answered(&mut self, answer: Answer) -> bool {
        let at = answer.font as usize;
        match answer.asked {
            Asked::Own(wish, weights) => self.own_answered(at, wish, weights, answer.found),
            Asked::Chosen(place, choice) => self.changed |= self.named.answered(place, choice, answer.found),
        }
        self.sought == [false; 2] && !self.named.is_looking() && std::mem::take(&mut self.changed)
    }

    fn own_answered(&mut self, at: usize, wish: Option<Wish>, weights: (f32, f32), found: Option<Found>) {
        self.sought[at] = false;
        // Else the desktop was set to another one meanwhile, and the doubt stays.
        if self.wishes[at] != wish {
            return;
        }
        self.doubted[at] = false;
        // If other weights are wanted by now, these are nearer than those before, and the next
        // look is for them.
        let known = found.map(|found| Known { wish, weights: Some(weights), found });
        let shown = |known: &Option<Known>| known.as_ref().map(|k| (k.wish.clone(), k.found.clone()));
        self.changed |= shown(&self.known[at]) != shown(&known);
        self.known[at] = known;
        if let Some(memory) = self.memory.as_ref().filter(|_| self.doubted == [false; 2]) {
            found::write(memory, &self.installed, &self.known);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wish(family: &str) -> Option<Wish> {
        Some(Wish { family: family.into(), weight: 400.0 })
    }

    /// Before any settings are read, for the terminal and for the interface.
    const NONE: [(f32, f32); 2] = [(0.0, 0.0), (400.0, 600.0)];

    fn answer(font: Font, family: &str) -> Answer {
        Answer { font, asked: Asked::Own(wish(family), NONE[font as usize]), found: Some(Found { family: family.into(), ..Found::default() }) }
    }

    #[test]
    fn a_font_is_looked_for_once_and_only_if_it_is_in_doubt_and_one_is_not_chosen() {
        let mut own = Own { memory: Some(PathBuf::new()), wishes: [wish("A"), wish("B")], doubted: [true, false], ..Own::default() };
        let due = |own: &mut Own, chosen| own.due(chosen).into_iter().map(|Look(font, asked)| (font, asked)).collect::<Vec<_>>();
        let wished = |font, name| [(font, Asked::Own(wish(name), NONE[font as usize]))];
        assert_eq!(due(&mut own, [true, true]), []);
        assert_eq!(due(&mut own, [false, true]), wished(Font::Mono, "A"));
        own.doubted[1] = true;
        assert_eq!(due(&mut own, [false, false]), wished(Font::Interface, "B"), "the first is being looked for");
        assert!(!own.wished(Font::Mono, wish("A")));
        // The desktop is set to another one while the thread runs.
        assert!(own.wished(Font::Interface, wish("C")));
        assert!(!own.answered(answer(Font::Mono, "A")), "the other one is waited for");
        assert!(own.answered(answer(Font::Interface, "B")));
        assert_eq!(own.known[1], None);
        assert_eq!(due(&mut own, [false, false]), wished(Font::Interface, "C"));
        assert!(own.answered(answer(Font::Interface, "C")));
        assert_eq!((own.known[1].as_ref().unwrap().found.family.as_str(), own.doubted), ("C", [false; 2]));
        assert!(due(&mut own, [false, false]).is_empty());
    }

    #[test]
    fn what_the_desktop_said_before_counts_more_than_a_guess() {
        let known = |name| Known { wish: wish(name), weights: None, found: Found { family: name.into(), files: Default::default() } };
        let mut own = Own { memory: Some(PathBuf::new()), wishes: [wish("A"), wish("B")], known: [Some(known("A")), Some(known("B"))], ..Own::default() };
        let mut before = Own::default();
        before.wished(Font::Interface, wish("C"));
        own.hear(before);
        assert_eq!((own.wishes[1].clone(), own.doubted), (wish("C"), [false, true]));
        assert_eq!([own.family(Font::Interface), Own::default().family(Font::Mono)], ["B", ori_font::BUILT_IN]);
    }

    #[test]
    fn a_font_is_remembered_though_the_other_one_is_chosen() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/fonts-own-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (memory, file) = (folder.join("fonts"), folder.join("B-Regular.ttf"));
        std::fs::write(&file, "drawn").unwrap();
        let begin = || Own::begin(memory.clone(), Said { guessed: true, rules: Vec::new(), wishes: || [wish("A"), wish("B")] });
        let mut own = begin();
        assert_eq!(own.due([true, false]).len(), 2);
        for (font, family) in [(Font::Mono, "A"), (Font::Interface, "B")] {
            own.answered(Answer { found: Some(Found { family: family.into(), files: [Some((file.clone(), 0)), None, None, None] }), ..answer(font, family) });
        }
        // Whatever is chosen then, the next start has no doubt.
        for chosen in [[true, false], [false, true], [false, false]] {
            let mut next = begin();
            assert!(next.due(chosen).is_empty(), "{chosen:?}");
            assert_eq!(BOTH.map(|font| next.family(font).to_string()), ["A", "B"]);
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn other_weights_have_other_files_at_once_and_after_a_restart() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/fonts-weights-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let memory = folder.join("memory");
        // A family with a file for each weight.
        let file = |weight: f32| Some((folder.join(format!("{weight}.ttf")), 0));
        for weight in [400.0, 600.0, 700.0, 800.0, 910.0] {
            std::fs::write(file(weight).unwrap().0, "drawn").unwrap();
        }
        let find = |own: &mut Own, chosen| {
            let looks = own.due(chosen);
            let answers: Vec<_> = looks.into_iter().map(|Look(font, asked)| {
                let Asked::Own(_, (plain, bold)) = asked else { panic!("{asked:?}") };
                Answer { font, asked, found: Some(Found { family: "A".into(), files: [file(plain), file(bold), None, None] }) }
            }).collect();
            answers.into_iter().map(|answer| own.answered(answer)).collect::<Vec<_>>()
        };
        let start = || Own::begin(memory.clone(), Said { guessed: true, rules: Vec::new(), wishes: || [wish("A"), Some(Wish { family: "A".into(), weight: 600.0 })] });
        let text = |own: &mut Own, bold| {
            let mut text = TextOptions::default();
            text.font.bold_weight = bold;
            own.dress(&mut text, [false; 2]);
            [text.font.files, text.interface.files].map(|[plain, bold, ..]| [plain, bold])
        };
        let interface = [file(600.0), file(800.0)];

        let mut own = start();
        text(&mut own, 700.0);
        assert_eq!(find(&mut own, [false; 2]), [false, true]);
        assert_eq!(text(&mut own, 700.0), [[file(400.0), file(700.0)], interface.clone()], "the interface has the desktop's");
        assert!(own.due([false; 2]).is_empty());
        // While it is open.
        assert_eq!(text(&mut own, 910.0)[0][1], file(700.0), "until others are found");
        assert!(own.due([true, false]).is_empty(), "nobody sees it");
        assert_eq!(find(&mut own, [false; 2]), [true]);
        assert_eq!(text(&mut own, 910.0), [[file(400.0), file(910.0)], interface.clone()]);
        // The next start has them, and one with other settings finds its own.
        let mut own = start();
        assert_eq!(text(&mut own, 910.0), [[file(400.0), file(910.0)], interface.clone()]);
        assert!(own.due([false; 2]).is_empty());
        text(&mut own, 700.0);
        assert_eq!(find(&mut own, [false; 2]), [true]);
        assert_eq!(text(&mut own, 700.0), [[file(400.0), file(700.0)], interface]);
        // If it is changed again during a look, there is another one.
        text(&mut own, 910.0);
        let late = own.due([false; 2]);
        text(&mut own, 800.0);
        assert!(own.due([false; 2]).is_empty() && late.len() == 1);
        own.answered(Answer { font: Font::Mono, asked: Asked::Own(wish("A"), (400.0, 910.0)), found: Some(Found { family: "A".into(), files: [file(400.0), file(910.0), None, None] }) });
        assert_eq!(find(&mut own, [false; 2]), [true]);
        assert_eq!(text(&mut own, 800.0)[0][1], file(800.0));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_chosen_font_stays_and_the_interface_has_the_weight_of_the_desktop() {
        let files = [Some((PathBuf::from("a.ttf"), 0)), None, None, None];
        let known = || Some(Known { wish: Some(Wish { family: "A".into(), weight: 600.0 }), weights: None, found: Found { family: "A".into(), files: files.clone() } });
        let mut own = Own { known: [known(), known()], ..Own::default() };
        let mut text = TextOptions::default();
        own.dress(&mut text, [true, false]);
        assert_eq!((&text.font, &text.interface.files), (&TextOptions::default().font, &files));
        assert_eq!((text.interface.weight, text.interface.bold_weight), (600.0, 800.0));
        own.dress(&mut text, [false, false]);
        assert_eq!((&text.font.files, text.font.weight), (&files, 400.0));
    }
}
