//! Which fonts the desktop is set to: one for interfaces, and one whose letters are all as wide.

use crate::fonts::found::Wish;
use std::path::PathBuf;

/// It is not sure of them until the desktop itself was asked.
pub const GUESSES_FONTS: bool = true;

/// Those for terminals and for interfaces, as far as the desktop says.
type Wishes = [Option<Wish>; 2];

/// What Plasma takes when no file says any: its library has these names in it.
const PLASMA: [&str; 2] = ["Hack", "Noto Sans"];

/// By what the desktop has in its files.
pub fn fonts() -> Wishes {
    from_files(&folders(), &schemas(), &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
}

/// Where it is written which font stands for a name such as `monospace`.
pub fn font_rules() -> Vec<PathBuf> {
    let own = folders().into_iter().next().map(|f| f.join("fontconfig"));
    let own = own.iter().flat_map(|f| [f.join("fonts.conf"), f.join("conf.d")]);
    ["/etc/fonts/conf.d", "/etc/fonts/local.conf"].into_iter().map(PathBuf::from).chain(own).collect()
}

/// A font as the desktop itself says it. A name such as `Monospace` leaves it to others.
pub fn wish(text: &str) -> Option<Wish> {
    pango(text).filter(|w| !matches!(w.family.to_lowercase().as_str(), "monospace" | "sans" | "sans-serif" | "system-ui"))
}

/// As Qt writes a font: `Noto Sans,10,-1,5,400,0,…`. Its version 5 counts weights to 99.
fn qt(text: &str) -> Option<Wish> {
    let fields: Vec<&str> = text.split(',').map(str::trim).collect();
    let family = fields.first().filter(|f| !f.is_empty())?.to_string();
    let given: Option<f32> = fields.get(4).and_then(|w| w.parse().ok());
    let weight = match given {
        // The version that counts to 1000 writes more fields.
        Some(w) if fields.len() < 16 && w < 100.0 => match w as u32 {
            0..=12 => 200.0,
            13..=30 => 300.0,
            31..=54 => 400.0,
            55..=60 => 500.0,
            61..=69 => 600.0,
            70..=78 => 700.0,
            _ => 800.0,
        },
        Some(w) => w.clamp(1.0, 1000.0),
        None => 400.0,
    };
    Some(Wish { family, weight })
}

/// As GTK writes a font: `Cantarell Semi-Bold 11`.
fn pango(text: &str) -> Option<Wish> {
    const WEIGHTS: [(&str, f32); 14] = [
        ("thin", 100.0), ("ultra-light", 200.0), ("extra-light", 200.0), ("light", 300.0), ("semi-light", 350.0), ("book", 380.0), ("regular", 400.0),
        ("medium", 500.0), ("semi-bold", 600.0), ("demi-bold", 600.0), ("bold", 700.0), ("ultra-bold", 800.0), ("extra-bold", 800.0), ("black", 900.0),
    ];
    let mut words: Vec<&str> = text.split_whitespace().collect();
    words.pop_if(|w| w.trim_end_matches("px").parse::<f32>().is_ok());
    let mut weight = 400.0;
    // A family of one word that is also a weight stays a family.
    while words.len() > 1 && let Some(last) = words.last() {
        let last = last.trim_end_matches(',').to_lowercase();
        if let Some((_, w)) = WEIGHTS.iter().find(|w| w.0 == last || w.0.replace('-', "") == last) {
            weight = *w;
        } else if !matches!(last.as_str(), "normal" | "roman" | "italic" | "oblique" | "condensed" | "semi-condensed") {
            break;
        }
        words.pop();
    }
    let family = words.join(" ").trim_end_matches(',').to_string();
    (!family.is_empty()).then_some(Wish { family, weight })
}

/// What a file of groups in brackets says for a name in one of them.
fn said<'a>(text: &'a str, group: &str, name: &str) -> Option<&'a str> {
    let mut lines = text.lines().map(str::trim).skip_while(|l| l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) != Some(group)).skip(1);
    lines.by_ref().take_while(|l| !l.starts_with('[')).filter_map(|l| l.split_once('=')).find(|(n, _)| n.trim() == name).map(|(_, value)| value.trim())
}

/// The folders of settings, the person's first and then those of the desktop and distribution,
/// where Plasma has the fonts that it takes when nobody chose any.
fn folders() -> Vec<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let own = set("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".config")));
    let shared = set("XDG_CONFIG_DIRS").unwrap_or_else(|| "/etc/xdg".into());
    own.into_iter().chain(std::env::split_paths(&shared)).filter(|p| p.is_absolute()).collect()
}

/// The folders where programs have what GNOME takes when nobody chose anything.
fn schemas() -> Vec<PathBuf> {
    let shared = std::env::var_os("XDG_DATA_DIRS").filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    std::env::split_paths(&shared).filter(|p| p.is_absolute()).map(|p| p.join("glib-2.0/schemas")).collect()
}

/// A value in quotes, if it is the name of a font.
fn quoted(text: &str) -> Option<Wish> {
    let text = text.trim();
    let inner = ['\'', '"'].into_iter().find_map(|q| text.strip_prefix(q)?.strip_suffix(q))?;
    wish(inner)
}

/// What GNOME takes when nobody chose a font: what the distribution puts over its own words, for
/// this desktop before any, the last file first, and else those words.
fn unchosen(folders: &[PathBuf], desktop: &str, name: &str) -> Option<Wish> {
    const OF: &str = "org.gnome.desktop.interface";
    let mut groups: Vec<String> = desktop.split(':').filter(|d| !d.is_empty()).map(|d| format!("{OF}:{d}")).collect();
    groups.push(OF.into());
    let mut files: Vec<PathBuf> = folders.iter().flat_map(|f| std::fs::read_dir(f).into_iter().flatten().flatten()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "override")).collect();
    files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    let texts: Vec<String> = files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
    let over = groups.iter().find_map(|g| texts.iter().find_map(|t| said(t, g, name)));
    if let Some(over) = over {
        return quoted(over);
    }
    let own = folders.iter().find_map(|f| std::fs::read_to_string(f.join(format!("{OF}.gschema.xml"))).ok())?;
    let (_, after) = own.split_once(&format!("<key name=\"{name}\""))?;
    let (_, after) = after.split_once("<default>")?;
    quoted(after.split_once("</default>")?.0)
}

/// What the files of the desktop say, for a start that has nothing to go by yet. `desktop` is
/// what the session calls itself. What was chosen in GNOME is in none that can be read simply.
fn from_files(folders: &[PathBuf], schemas: &[PathBuf], desktop: &str) -> Wishes {
    let first = |file: &str, group: &str, name: &str, read: fn(&str) -> Option<Wish>| {
        folders.iter().find_map(|f| read(said(&std::fs::read_to_string(f.join(file)).ok()?, group, name)?))
    };
    if desktop.split(':').any(|d| d.eq_ignore_ascii_case("kde")) {
        let [fixed, interface] = PLASMA.map(|family| Some(Wish { family: family.into(), weight: 400.0 }));
        return [first("kdeglobals", "General", "fixed", qt).or(fixed), first("kdeglobals", "General", "font", qt).or(interface)];
    }
    let gtk = |file| first(file, "Settings", "gtk-font-name", pango);
    let interface = gtk("gtk-4.0/settings.ini").or_else(|| gtk("gtk-3.0/settings.ini")).or_else(|| unchosen(schemas, desktop, "font-name"));
    [unchosen(schemas, desktop, "monospace-font-name"), interface]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(family: &str, weight: f32) -> Option<Wish> {
        Some(Wish { family: family.into(), weight })
    }

    #[test]
    fn fonts_are_read_as_qt_writes_them() {
        assert_eq!(qt("Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1"), named("Noto Sans", 400.0));
        assert_eq!(qt("Inter,10,-1,5,600,0,0,0,0,0,0,0,0,0,0,1,Semi Bold"), named("Inter", 600.0));
        assert_eq!([qt("Hack,10,-1,5,50,0,0,0,0,0"), qt("Hack,10,-1,5,75,0,0,0,0,0,Bold")], [named("Hack", 400.0), named("Hack", 700.0)]);
        assert_eq!((qt("Hack"), qt(""), qt(",10")), (named("Hack", 400.0), None, None));
    }

    #[test]
    fn fonts_are_read_as_gtk_writes_them() {
        assert_eq!(pango("Cantarell 11"), named("Cantarell", 400.0));
        assert_eq!(pango("Adwaita Sans Semi-Bold Italic 11.5"), named("Adwaita Sans", 600.0));
        assert_eq!([pango("Open Sans, Medium 10"), pango("Black 12"), pango("Source Code Pro 14px")], [named("Open Sans", 500.0), named("Black", 400.0), named("Source Code Pro", 400.0)]);
        // As the portal of Plasma and its file for GTK have it.
        assert_eq!([pango("Noto Sans  10"), pango("Noto Sans,  10")], [named("Noto Sans", 400.0), named("Noto Sans", 400.0)]);
        assert_eq!([pango(""), pango("11")], [None, None]);
    }

    struct Home(PathBuf);

    impl Home {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let home = Self(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test").join(format!("fonts-{name}-{}", std::process::id())));
            for (path, text) in files {
                let path = home.0.join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            home
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_files_of_a_desktop_say_only_what_was_chosen() {
        let kde = "[Colors]\nfont=No,1\n[General]\nfont=Inter,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1\n[KDE]\nfixed=No,1\n";
        let set = Home::new("kde", &[("own/kdeglobals", kde), ("shared/kdeglobals", "[General]\nfont=Noto Sans,10\nfixed=Fira Code,10\n")]);
        let folders = ["own", "none", "shared"].map(|f| set.0.join(f));
        assert_eq!(from_files(&folders, &[], "KDE"), [named("Fira Code", 400.0), named("Inter", 400.0)]);
        assert_eq!(from_files(&folders[2..], &[], "KDE"), [named("Fira Code", 400.0), named("Noto Sans", 400.0)]);
        let gtk = Home::new("gtk", &[("gtk-3.0/settings.ini", "[Settings]\ngtk-font-name=Cantarell Bold 11\n")]);
        assert_eq!(from_files(std::slice::from_ref(&gtk.0), &[], "ubuntu:GNOME"), [None, named("Cantarell", 700.0)]);
        assert_eq!(from_files(&folders, &[], "sway"), [None, None]);
    }

    #[test]
    fn a_distribution_has_the_last_word_on_the_fonts_of_gnome_and_first_for_its_own_desktop() {
        let own = "<key name=\"font-name\" type=\"s\">\n <default>'Adwaita Sans 11'</default>\n</key><key name=\"monospace-font-name\" type=\"s\">\n <default>'Adwaita Mono 11'</default>";
        let of = "[org.gnome.desktop.interface";
        let home = Home::new("schemas", &[
            ("plain/org.gnome.desktop.interface.gschema.xml", own),
            ("over/org.gnome.desktop.interface.gschema.xml", own),
            ("over/10_a.gschema.override", &format!("{of}]\nmonospace-font-name = 'Monospace 11'\n")),
            ("over/20_b.gschema.override", &format!("{of}]\nfont-name='Other 9'\n{of}:ubuntu]\nfont-name = \"Ubuntu Sans 11\"\n")),
        ]);
        let of = |folder, desktop| from_files(&[], &[home.0.join(folder)], desktop);
        assert_eq!(of("plain", "GNOME"), [named("Adwaita Mono", 400.0), named("Adwaita Sans", 400.0)]);
        // It leaves the terminal's to fontconfig.
        assert_eq!(of("over", "ubuntu:GNOME"), [None, named("Ubuntu Sans", 400.0)]);
        assert_eq!(of("over", "GNOME"), [None, named("Other", 400.0)]);
    }

    /// How a distribution comes: its name, what its session calls itself, the fonts that its
    /// files name for terminals and interfaces, the fonts that it has, and the two that the
    /// desktop itself takes.
    type Fresh = (&'static str, &'static str, Files, &'static str, [&'static str; 2]);

    enum Files {
        /// Of GNOME's own words, and those the distribution puts over them.
        Gnome([&'static str; 2], [&'static str; 2]),
        Plasma([&'static str; 2]),
    }
    use Files::{Gnome, Plasma};

    const ADWAITA: [&str; 2] = ["Adwaita Mono 11", "Adwaita Sans 11"];
    const OLDER: [&str; 2] = ["Source Code Pro 10", "Cantarell 11"];

    const FRESH: [Fresh; 12] = [
        ("Arch, GNOME", "GNOME", Gnome(ADWAITA, ["", ""]), "AdwaitaMono-Regular.ttf AdwaitaSans-Regular.ttf", ["Adwaita Mono", "Adwaita Sans"]),
        ("Arch, Plasma", "KDE", Plasma(["", ""]), "AdwaitaMono-Regular.ttf AdwaitaSans-Regular.ttf Hack-Regular.ttf NotoSansMono-Regular.ttf NotoSans-Regular.ttf", ["Hack", "Noto Sans"]),
        ("Debian 11, GNOME", "GNOME", Gnome(OLDER, ["Monospace 11", ""]), "Cantarell-Regular.otf DejaVuSansMono.ttf DejaVuSans.ttf LiberationMono-Regular.ttf LiberationSans-Regular.ttf NotoSansMono-Regular.ttf", ["DejaVu Sans Mono", "Cantarell"]),
        ("Debian 11, Plasma", "KDE", Plasma(["", ""]), "DejaVuSansMono.ttf DejaVuSans.ttf Hack-Regular.ttf LiberationMono-Regular.ttf LiberationSans-Regular.ttf NotoSansMono-Regular.ttf NotoSans-Regular.ttf", ["Hack", "Noto Sans"]),
        ("Fedora 44, GNOME", "GNOME", Gnome(ADWAITA, ["", ""]), "AdwaitaMono-Regular.ttf AdwaitaSans-Regular.ttf Cantarell-Regular.otf Cantarell-VF.otf NotoSansMono[wght].ttf NotoSans[wght].ttf OpenSans-Regular.ttf SourceCodePro-Regular.otf", ["Adwaita Mono", "Adwaita Sans"]),
        ("Fedora 44, Plasma", "KDE", Plasma(["Noto Sans Mono", "Noto Sans"]), "AdwaitaMono-Regular.ttf AdwaitaSans-Regular.ttf Cantarell-VF.otf Hack-Regular.ttf NotoSansMono-Regular.ttf NotoSansMono[wght].ttf NotoSans-Regular.ttf NotoSans[wght].ttf OpenSans-Regular.ttf", ["Noto Sans Mono", "Noto Sans"]),
        // It names a font that it does not have. Its own choice for that is only known to fontconfig, so this one is put right later.
        ("openSUSE Leap 15, GNOME", "GNOME", Gnome(OLDER, ["", ""]), "DejaVuSansMono.ttf DejaVuSans.ttf NotoSans-Regular.ttf SourceCodePro-Regular.otf", ["Source Code Pro", "Noto Sans"]),
        ("openSUSE Leap 15, Plasma", "KDE", Plasma(["", ""]), "DejaVuSansMono.ttf DejaVuSans.ttf Hack-Regular.ttf NotoSans-Regular.ttf SourceCodePro-Regular.otf", ["Hack", "Noto Sans"]),
        ("Ubuntu 20.04, GNOME", "ubuntu:GNOME", Gnome(OLDER, ["Ubuntu Mono 13", "Ubuntu 11"]), "Cantarell-Regular.otf DejaVuSansMono.ttf DejaVuSans.ttf LiberationMono-Regular.ttf LiberationSans-Regular.ttf UbuntuMono-R.ttf Ubuntu-R.ttf", ["Ubuntu Mono", "Ubuntu"]),
        ("Ubuntu 20.04, Plasma", "KDE", Plasma(["", ""]), "DejaVuSansMono.ttf DejaVuSans.ttf Hack-Regular.ttf LiberationMono-Regular.ttf LiberationSans-Regular.ttf NotoSansMono-Regular.ttf NotoSans-Regular.ttf UbuntuMono-R.ttf Ubuntu-R.ttf", ["Hack", "Noto Sans"]),
        ("Ubuntu 24.04, GNOME", "ubuntu:GNOME", Gnome(OLDER, ["Ubuntu Sans Mono 13", "Ubuntu Sans 11"]), "DejaVuSansMono.ttf DejaVuSans.ttf LiberationMono-Regular.ttf NotoSansMono-Regular.ttf NotoSans-Regular.ttf UbuntuMono-R.ttf Ubuntu-R.ttf UbuntuSansMono[wght].ttf UbuntuSans[wdth,wght].ttf", ["Ubuntu Sans Mono", "Ubuntu Sans"]),
        ("Ubuntu 24.04, Plasma", "KDE", Plasma(["", ""]), "DejaVuSansMono.ttf DejaVuSans.ttf Hack-Regular.ttf LiberationMono-Regular.ttf NotoSansMono-Regular.ttf NotoSans-Regular.ttf UbuntuMono-R.ttf Ubuntu-R.ttf UbuntuSansMono[wght].ttf UbuntuSans[wdth,wght].ttf", ["Hack", "Noto Sans"]),
    ];

    /// The files were read in fresh installations of each, in December 2026.
    #[test]
    fn the_first_window_of_a_fresh_desktop_has_its_fonts() {
        use ori_render::ori_font::{Font, at_hand};
        const NAMES: [&str; 2] = ["monospace-font-name", "font-name"];
        let font = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts/IBMPlexMono-Regular.ttf").canonicalize().unwrap();
        for (n, (name, desktop, says, has, takes)) in FRESH.into_iter().enumerate() {
            let home = match says {
                Gnome(own, over) => {
                    let lines = |of: [&str; 2], line: fn(&str, &str) -> String| NAMES.iter().zip(of).filter(|(_, f)| !f.is_empty()).map(|(n, f)| line(n, f)).collect::<String>();
                    let own = lines(own, |n, f| format!("<key name=\"{n}\" type=\"s\">\n <default>'{f}'</default>\n</key>\n"));
                    let over = format!("[org.gnome.desktop.interface]\n{}", lines(over, |n, f| format!("{n} = '{f}'\n")));
                    Home::new(&format!("fresh-{n}"), &[("schemas/org.gnome.desktop.interface.gschema.xml", &own), ("schemas/10_a.gschema.override", &over)])
                }
                Plasma([fixed, plain]) => {
                    let line = |name: &str, font: &str| if font.is_empty() { String::new() } else { format!("{name}={font},10,-1,5,50,0,0,0,0,0\n") };
                    Home::new(&format!("fresh-{n}"), &[("config/kdeglobals", &format!("[General]\n{}{}", line("fixed", fixed), line("font", plain)))])
                }
            };
            let fonts = home.0.join("fonts");
            std::fs::create_dir_all(&fonts).unwrap();
            has.split(' ').for_each(|file| std::os::unix::fs::symlink(&font, fonts.join(file)).unwrap());
            let wishes = from_files(&[home.0.join("config")], &[home.0.join("schemas")], desktop);
            for ((kind, wish), takes) in [Font::Mono, Font::Interface].into_iter().zip(wishes).zip(takes) {
                let families: Vec<_> = wish.into_iter().map(|w| w.family).collect();
                let found = at_hand(kind, &families, std::slice::from_ref(&fonts)).map(|f| f.family);
                assert_eq!(found.as_deref(), Some(takes), "{name}, {kind:?}");
            }
        }
    }
}
