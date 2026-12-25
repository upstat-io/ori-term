//! The fonts that a system uses itself, by the files they are in, so that a later start can
//! open them without looking for any.
//!
//! There are two ways to one. By the names of the files it costs next to nothing and is right
//! wherever fonts are named as usual, so the very first window can have it. The system's own
//! answer has every font looked at, some hundred times the work, and is for a thread.

use crate::face::Face;
use crate::library::{Font, Options, Style, known};
use crate::search::{System, collection};
use fontique::{Collection, FamilyInfo, FontStyle, FontWeight, FontWidth, GenericFamily, SourceKind};
use std::path::{Path, PathBuf};

/// A family, with the file of each style that it has of its own, by `Style::index`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub family: String,
    pub files: [Option<(PathBuf, u32)>; 4],
}

/// The usual ones, for a desktop that does not say which it uses. Where it leaves the choice to
/// others, DejaVu is what they mostly give for the terminal.
const INTERFACE: [&str; 7] = ["Adwaita Sans", "Cantarell", "Ubuntu", "Noto Sans", "DejaVu Sans", "Liberation Sans", "Open Sans"];
const MONO: [&str; 7] = ["DejaVu Sans Mono", "Adwaita Mono", "Noto Sans Mono", "Ubuntu Mono", "Liberation Mono", "Hack", "Source Code Pro"];

/// A family of a system that always has it, with its file for each style by `Style::index` and
/// the number of the font in that.
type Own = (Font, &'static str, [Option<(&'static str, u32)>; 4]);

/// The first of each kind that is there is the system's font. None of these files has the name
/// of its family, and the ones of macOS cannot be asked for by a name at all.
const WINDOWS: [Own; 3] = [
    (Font::Interface, "Segoe UI", [Some(("segoeui.ttf", 0)), Some(("segoeuib.ttf", 0)), Some(("segoeuii.ttf", 0)), Some(("segoeuiz.ttf", 0))]),
    (Font::Mono, "Cascadia Mono", [Some(("CascadiaMono.ttf", 0)); 4]),
    (Font::Mono, "Consolas", [Some(("consola.ttf", 0)), Some(("consolab.ttf", 0)), Some(("consolai.ttf", 0)), Some(("consolaz.ttf", 0))]),
];
const MACOS: [Own; 3] = [
    (Font::Interface, "SF Pro", [Some(("SFNS.ttf", 0)), Some(("SFNS.ttf", 0)), Some(("SFNSItalic.ttf", 0)), Some(("SFNSItalic.ttf", 0))]),
    (Font::Mono, "SF Mono", [Some(("SFNSMono.ttf", 0)), Some(("SFNSMono.ttf", 0)), Some(("SFNSMonoItalic.ttf", 0)), Some(("SFNSMonoItalic.ttf", 0))]),
    (Font::Mono, "Menlo", [Some(("Menlo.ttc", 0)), Some(("Menlo.ttc", 1)), Some(("Menlo.ttc", 2)), Some(("Menlo.ttc", 3))]),
];

fn usual(font: Font) -> [&'static str; 7] {
    match font {
        Font::Mono => MONO,
        Font::Interface => INTERFACE,
    }
}

/// Whether a font can be used for such text: in a terminal all letters are as wide.
fn suits(font: Font, found: &Found) -> bool {
    let Some((path, index)) = &found.files[0] else { return false };
    font == Font::Interface || Face::open(path, *index, Vec::new()).is_some_and(|f| f.is_monospaced())
}

/// Whether each file of it is there and a font, and the whole fit for such text. For one that is
/// known only from what somebody said.
pub fn is_usable(font: Font, found: &Found) -> bool {
    let opens = |(path, index): &(PathBuf, u32)| path.is_absolute() && path.is_file() && Face::open(path, *index, Vec::new()).is_some();
    found.files.iter().flatten().all(opens) && suits(font, found)
}

/// The first of some families that is installed, and else what the system takes for such text.
/// To look through all fonts takes a while, so this is for a thread.
pub fn find(font: Font, families: &[String], (weight, bold): (f32, f32)) -> Option<Found> {
    let mut all = collection();
    let kinds = match font {
        Font::Mono => &[GenericFamily::Monospace][..],
        // On Linux only the plain kind is what the person's system is set to: a font is given for
        // the other by its name alone, whichever desktop runs.
        Font::Interface if cfg!(target_os = "linux") => &[GenericFamily::SansSerif],
        Font::Interface => &[GenericFamily::SystemUi, GenericFamily::SansSerif],
    };
    let named: Vec<_> = families.iter().filter_map(|f| all.family_id(f)).collect();
    let own: Vec<_> = kinds.iter().flat_map(|k| all.generic_families(*k).collect::<Vec<_>>()).collect();
    let usual: Vec<_> = usual(font).iter().filter_map(|f| all.family_id(f)).collect();
    named.into_iter().chain(own).chain(usual).find_map(|id| {
        let family = all.family(id)?;
        let files = Style::ALL.map(|s| file(&family, s, if s.bold { bold } else { weight }));
        Some(Found { files, family: family.name().into() }).filter(|f| suits(font, f))
    })
}

/// The first of some families that is installed, for whoever asks for it by name. It has no files
/// if they alone would not give in each style what the name does. To look through all fonts
/// takes a while, so this is for a thread.
pub fn find_named(families: &[String], weights: (f32, f32)) -> Option<Found> {
    named_in(&mut System::new(), families, weights)
}

fn named_in(system: &mut System, families: &[String], (weight, bold_weight): (f32, f32)) -> Option<Found> {
    let id = families.iter().find_map(|f| system.collection.family_id(f))?;
    let family = system.collection.family(id)?;
    let files = Style::ALL.map(|s| file(&family, s, if s.bold { bold_weight } else { weight }));
    let options = Options { files, weight, bold_weight, ..Options::default() };
    let same = |s| known(&options, &options.files, s, &[]).zip(system.named(&options, family.name(), s, &[])).is_some_and(|(a, b)| are_alike(&a, &b));
    let same = Style::ALL.into_iter().all(same);
    Some(Found { family: family.name().into(), files: if same { options.files } else { Default::default() } })
}

/// Whether two faces of files draw the same, however each was asked for: an axis may be set to
/// where it is anyway, or be none that the font has.
fn are_alike(a: &Face, b: &Face) -> bool {
    let place = |face: &Face| {
        let settings = face.variations.iter().map(|v| (swash::tag_from_bytes(&v.axis), v.value));
        face.swash().map(|f| f.variations().normalized_coords(settings).collect::<Vec<_>>())
    };
    let made = |face: &Face| (face.index & 0xffff, face.embolden, face.skew);
    a.path.is_some() && a.path == b.path && made(a) == made(b) && place(a) == place(b)
}

/// Where a family has a style, if nothing has to be made up for it but the weight, which a font
/// may have as a scale.
fn file(family: &FamilyInfo, style: Style, weight: f32) -> Option<(PathBuf, u32)> {
    let (width, weight) = (FontWidth::NORMAL, FontWeight::new(weight));
    let slant = if style.italic { FontStyle::Italic } else { FontStyle::Normal };
    let font = family.match_font(width, slant, weight, false)?;
    let made = font.synthesis(width, slant, weight);
    // The heaviest that there is will do for plain text. For bold text a light one is thickened,
    // and one that is bold itself is nearer than that.
    let too_light = made.embolden() && style.bold && font.weight().value() < 600.0;
    if too_light || made.skew().is_some() || made.variation_settings().iter().any(|(tag, _)| tag.into_bytes() != *b"wght") {
        return None;
    }
    // The upper half of the number is a named place on the scales of the font.
    if let SourceKind::Path(path) = font.source().kind() { Some((path.to_path_buf(), font.index() & 0xffff)) } else { None }
}

/// The same by the names of files alone, in the folders of fonts: the first of some families
/// that has one, and else the usual one of the system. On Linux it is a guess, since any name may
/// be on a file; the other systems have theirs in one place.
pub fn at_hand(font: Font, families: &[String], folders: &[PathBuf]) -> Option<Found> {
    if cfg!(windows) {
        own(font, families, &WINDOWS, folders)
    } else if cfg!(target_os = "macos") {
        own(font, families, &MACOS, folders)
    } else {
        named(font, families, folders)
    }
}

/// None if another one is asked for: to look for that is for a thread.
fn own(font: Font, families: &[String], all: &[Own], folders: &[PathBuf]) -> Option<Found> {
    let wanted = |name: &str| families.first().is_none_or(|f| f.eq_ignore_ascii_case(name));
    all.iter().filter(|o| o.0 == font && wanted(o.1)).find_map(|(_, family, files)| {
        let place = |name: &str| folders.iter().map(|f| f.join(name)).find(|p| p.is_file());
        let files = files.map(|f| f.and_then(|(name, index)| Some((place(name)?, index))));
        Some(Found { family: family.to_string(), files }).filter(|f| suits(font, f))
    })
}

fn named(font: Font, families: &[String], folders: &[PathBuf]) -> Option<Found> {
    let mut all: Vec<Found> =
        families.iter().map(String::as_str).chain(usual(font)).map(|f| Found { family: f.into(), ..Found::default() }).collect();
    let short: Vec<String> = all.iter().map(|f| f.family.replace(' ', "")).collect();
    for folder in folders {
        // Deeper than any package puts them, and an end if a link leads back up.
        walk(folder, 4, &mut |name, path| {
            for (found, short) in all.iter_mut().zip(&short) {
                for style in styles(name, short) {
                    // One in a later folder is the person's own.
                    found.files[style.index()] = Some((path.into(), 0));
                }
            }
        });
    }
    all.into_iter().find(|f| suits(font, f))
}

/// The styles that a file has by its name, if that is one of a family. A font with a scale of
/// weights is bold too.
fn styles(name: &str, family: &str) -> Vec<Style> {
    let Some((stem, "ttf" | "otf")) = name.rsplit_once('.') else { return Vec::new() };
    let Some(rest) = stem.strip_prefix(family) else { return Vec::new() };
    let (rest, scale) = match rest.split_once('[') {
        Some((rest, axes)) => (rest, axes.contains("wght")),
        None => (rest.trim_end_matches("-VF"), rest.ends_with("-VF")),
    };
    let (bold, italic) = match rest {
        "" | "-Regular" | "-R" => (false, false),
        "-Bold" | "-B" => (true, false),
        "-Italic" | "-Oblique" | "-RI" => (false, true),
        "-BoldItalic" | "-BoldOblique" | "-BI" => (true, true),
        _ => return Vec::new(),
    };
    Style::ALL.into_iter().filter(|s| s.italic == italic && (s.bold == bold || scale)).collect()
}

fn walk(folder: &Path, depth: u32, tell: &mut impl FnMut(&str, &Path)) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() || kind.is_symlink() && path.is_dir() {
            if depth > 0 {
                walk(&path, depth - 1, tell);
            }
        } else if let Some(name) = entry.file_name().to_str() {
            tell(name, &path);
        }
    }
}

/// Has a collection that knows of no font read the folders that they are usually in. On Linux it
/// asks a library for them that need not be installed.
pub(crate) fn fill(all: &mut Collection) {
    if all.family_ids().next().is_none() {
        all.load_fonts_from_paths(folders());
    }
}

/// Where fonts are installed, the person's own last. A folder that is not there may come later.
pub fn folders() -> Vec<PathBuf> {
    let set = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let home = std::env::home_dir();
    let at = |place: &str| home.as_ref().map(|h| h.join(place));
    if cfg!(windows) {
        [set("SystemRoot").map(|p| p.join("Fonts")), set("LOCALAPPDATA").map(|p| p.join("Microsoft/Windows/Fonts"))].into_iter().flatten().collect()
    } else if cfg!(target_os = "macos") {
        ["/Library/Fonts", "/System/Library/Fonts"].map(PathBuf::from).into_iter().chain(at("Library/Fonts")).collect()
    } else {
        let mine = set("XDG_DATA_HOME").or_else(|| at(".local/share")).map(|p| p.join("fonts"));
        ["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from).into_iter().chain(at(".fonts")).chain(mine).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        /// A folder with some fonts, each under a name.
        fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
            let folder = Self(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test").join(format!("system-{name}-{}", std::process::id())));
            for (path, data) in files {
                let path = folder.0.join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, data).unwrap();
            }
            folder
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_file_says_its_styles_by_its_name() {
        let of = |name, family| styles(name, family).into_iter().map(|s| (s.bold, s.italic)).collect::<Vec<_>>();
        assert_eq!(of("DejaVuSans.ttf", "DejaVuSans"), [(false, false)]);
        assert_eq!(of("DejaVuSans-BoldOblique.ttf", "DejaVuSans"), [(true, true)]);
        let mut scale = of("NotoSans-Italic[wdth,wght].ttf", "NotoSans");
        scale.sort();
        assert_eq!(scale, [(false, true), (true, true)]);
        assert_eq!(of("Cantarell-VF.otf", "Cantarell").len(), 2);
        assert_eq!([of("Ubuntu-R.ttf", "Ubuntu"), of("UbuntuMono-BI.ttf", "UbuntuMono")], [[(false, false)], [(true, true)]]);
        // Another family, another width, no font.
        for (name, family) in [("NotoSansMono-Regular.ttf", "NotoSans"), ("NotoSans-Condensed.ttf", "NotoSans"), ("NotoSans-Regular.txt", "NotoSans"), ("NotoSans", "NotoSans")] {
            assert_eq!(of(name, family), [], "{name}");
        }
    }

    #[test]
    fn a_font_is_found_by_the_names_of_files_and_a_terminal_gets_none_of_uneven_width() {
        let mono: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexMono-Regular.ttf");
        let uneven: &[u8] = include_bytes!("../tests/fonts/optical.ttf");
        let folder = Folder::new("names", &[("a/SomeMono-Regular.ttf", mono), ("a/b/SomeMono-Bold.ttf", mono), ("Uneven-Regular.ttf", uneven)]);
        let folders = [folder.0.clone(), folder.0.join("none")];
        let look = |font, names: &[&str]| named(font, &names.iter().map(|n| n.to_string()).collect::<Vec<_>>(), &folders);
        let found = look(Font::Mono, &["Not There", "Uneven", "Some Mono"]).unwrap();
        assert_eq!(found.family, "Some Mono");
        assert_eq!(found.files, [Some((folder.0.join("a/SomeMono-Regular.ttf"), 0)), Some((folder.0.join("a/b/SomeMono-Bold.ttf"), 0)), None, None]);
        assert_eq!(look(Font::Interface, &["Not There", "Uneven", "Some Mono"]).unwrap().family, "Uneven");
        assert_eq!(look(Font::Mono, &["Uneven"]), None);
    }

    #[test]
    fn a_font_asked_for_by_name_is_the_same_by_its_files_and_no_list_is_read_for_it() {
        let plex: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexMono-Regular.ttf");
        let bold: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexMono-Bold.ttf");
        let scale: &[u8] = include_bytes!("../tests/fonts/optical.ttf");
        let folder = Folder::new("named", &[("one.ttf", plex), ("two.ttf", bold), ("three.ttf", scale)]);
        let mut collection = Collection::new(fontique::CollectionOptions { shared: false, system_fonts: false });
        collection.load_fonts_from_paths([&folder.0]);
        let mut system = System { collection, sources: Default::default() };
        let other = system.collection.family_names().find(|n| *n != "IBM Plex Mono").unwrap().to_string();
        for (family, weights) in [("ibm plex mono", (400.0, 700.0)), (&other, (400.0, 700.0)), (&other, (300.0, 850.0))] {
            let found = named_in(&mut system, &["Not There".into(), family.into()], weights).unwrap();
            assert!(found.family.eq_ignore_ascii_case(family) && found.files[0].is_some(), "{found:?}");
            let options = || crate::Options { families: vec![family.into()], files: found.files.clone(), weight: weights.0, bold_weight: weights.1, ..Default::default() };
            let mut fonts = crate::Fonts::new(options(), options());
            for (font, style) in [Font::Mono, Font::Interface].into_iter().flat_map(|f| Style::ALL.map(|s| (f, s))) {
                let mut glyphs = Vec::new();
                fonts.shape("a", (font, style), false, &mut glyphs);
                let path = fonts.face(glyphs[0].face).path.clone();
                assert!(found.files.iter().flatten().any(|f| Some(f.0.as_path()) == path.as_deref()), "{path:?}");
            }
            assert!(fonts.has_read_no_list());
        }
        assert_eq!(named_in(&mut system, &["Not There".into()], (400.0, 700.0)), None);
    }

    #[test]
    fn a_weight_that_a_family_does_not_have_takes_its_heaviest() {
        let plex: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexMono-Regular.ttf");
        let bold: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexMono-Bold.ttf");
        let folder = Folder::new("heavy", &[("both/one.ttf", plex), ("both/two.ttf", bold), ("light/one.ttf", plex)]);
        let of = |name: &str, weight, is_bold| {
            let mut all = Collection::new(fontique::CollectionOptions { shared: false, system_fonts: false });
            all.load_fonts_from_paths([folder.0.join(name)]);
            let family = all.family_by_name("IBM Plex Mono").unwrap();
            file(&family, Style { bold: is_bold, italic: false }, weight).map(|f| f.0.file_name().unwrap().to_str().unwrap().to_string())
        };
        for (weight, is_bold, both, light) in [
            (400.0, false, "one.ttf", Some("one.ttf")), (700.0, true, "two.ttf", None),
            (950.0, false, "two.ttf", Some("one.ttf")), (950.0, true, "two.ttf", None),
        ] {
            assert_eq!((of("both", weight, is_bold).as_deref(), of("light", weight, is_bold).as_deref()), (Some(both), light), "{weight}");
        }
    }

    #[test]
    fn a_system_that_always_has_its_fonts_in_one_place_has_no_other_guessed() {
        let mono: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexMono-Regular.ttf");
        let folder = Folder::new("own", &[("segoeui.ttf", mono), ("consola.ttf", mono), ("consolab.ttf", mono), ("SFNSMono.ttf", mono), ("Menlo.ttc", mono)]);
        let folders = [folder.0.join("none"), folder.0.clone()];
        let look = |font, names: &[&str], all: &[Own]| own(font, &names.iter().map(|n| n.to_string()).collect::<Vec<_>>(), all, &folders);
        let found = look(Font::Mono, &[], &WINDOWS).unwrap();
        assert_eq!(found.family, "Consolas", "the newer one is not there");
        assert_eq!(found.files, [Some((folder.0.join("consola.ttf"), 0)), Some((folder.0.join("consolab.ttf"), 0)), None, None]);
        assert_eq!(look(Font::Interface, &["segoe ui"], &WINDOWS).unwrap().family, "Segoe UI");
        assert_eq!(look(Font::Interface, &["Tahoma"], &WINDOWS), None);
        assert_eq!((look(Font::Mono, &[], &MACOS).unwrap().family, look(Font::Interface, &[], &MACOS)), ("SF Mono".into(), None));
        // With none of its files there is none, and text has the font that comes with the app.
        let bare = [folder.0.join("none")];
        for (all, font) in [&WINDOWS, &MACOS].into_iter().flat_map(|all| [(all, Font::Mono), (all, Font::Interface)]) {
            assert_eq!(own(font, &[], all, &bare), None);
        }
        let mut fonts = crate::Fonts::new(crate::Options::default(), crate::Options::default());
        for font in [Font::Mono, Font::Interface] {
            let mut glyphs = Vec::new();
            fonts.shape("a", (font, Style::default()), false, &mut glyphs);
            assert!(glyphs[0].id != 0 && fonts.face(glyphs[0].face).path.is_none(), "{font:?}");
        }
    }
}
