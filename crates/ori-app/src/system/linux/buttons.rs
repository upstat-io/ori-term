//! What the buttons of windows look like on the desktop at hand. KDE draws those of its
//! window theme into files, for programs that draw their own bar. GNOME has a symbol for
//! each on a disc.

use crate::buttons::{Controls, Face, Faces, Ink, Layer, Order};
use ori_render::ori_font::Drawing;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

/// No drawing of a button is longer.
const LONGEST: u64 = 1 << 16;

/// The buttons as the desktop has them. `told` is the order that it said.
pub fn controls(told: Option<Order>) -> Option<Controls> {
    let folder = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let settings = folder("XDG_CONFIG_HOME").or_else(|| Some(folder("HOME")?.join(".config")))?.join("gtk-3.0");
    let order = told.or_else(|| written(&settings.join("settings.ini")));
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let on = |name: &str| desktop.split(':').any(|d| d.eq_ignore_ascii_case(name));
    let faces = if on("KDE") {
        kde(&settings.join("assets"))
    } else if on("GNOME") {
        let all = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        all.split(':').find_map(|d| gnome(&Path::new(d).join("icons/Adwaita/symbolic/ui")))
    } else {
        None
    };
    (order.is_some() || faces.is_some()).then(|| Controls { order: order.unwrap_or_default(), faces })
}

/// A file as it was when it was read: its time and its length.
type Stamp = (SystemTime, u64);
type Read = (Stamp, Option<Arc<Drawing>>);

fn stamp(path: &Path) -> Option<Stamp> {
    let known = std::fs::metadata(path).ok().filter(|k| k.is_file() && k.len() <= LONGEST)?;
    Some((known.modified().ok()?, known.len()))
}

fn text(path: &Path) -> Option<String> {
    stamp(path)?;
    std::fs::read_to_string(path).ok()
}

/// A drawing, or none if there is none in the file. It is asked for whenever a window may look
/// different, and read again only if the file has changed.
fn drawing(folder: &Path, name: &str) -> Option<Arc<Drawing>> {
    static KNOWN: Mutex<BTreeMap<PathBuf, Read>> = Mutex::new(BTreeMap::new());
    let path = folder.join(name).with_extension("svg");
    let now = stamp(&path)?;
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, drawing)) = known.get(&path).filter(|k| k.0 == now) {
        return drawing.clone();
    }
    let drawing = std::fs::read_to_string(&path).ok().and_then(|text| Drawing::parse(&text)).map(Arc::new);
    known.insert(path, (now, drawing.clone()));
    drawing
}

/// The order as it is written for programs of GTK, which KDE keeps up to date.
fn written(file: &Path) -> Option<Order> {
    let text = text(file)?;
    let value = text.lines().find_map(|l| l.trim().strip_prefix("gtk-decoration-layout")?.trim_start().strip_prefix('='))?;
    Some(Order::parse(value.trim()))
}

fn kde(folder: &Path) -> Option<Faces> {
    let layer = |name: &str, state: &str| Some(vec![Layer { drawing: drawing(folder, &format!("{name}-{state}"))?, side: 20.0, ink: Ink::Own }]);
    let face = |name| Some(Face { plain: layer(name, "normal")?, hovered: layer(name, "hover")?, behind: None });
    Some(Faces { minimize: face("minimize")?, maximize: face("maximize")?, restore: face("maximized")?, close: face("close")?, width: 26.0, margin: 5.0 })
}

fn gnome(folder: &Path) -> Option<Faces> {
    let disc = Arc::new(Drawing::disc());
    let face = |name: &str| {
        let symbol = Layer { drawing: drawing(folder, &format!("window-{name}-symbolic"))?, side: 16.0, ink: Ink::Text(255) };
        // A tenth of the text's colour, and more of it under the pointer.
        let on = |much| vec![Layer { drawing: disc.clone(), side: 24.0, ink: Ink::Text(much) }, symbol.clone()];
        Some(Face { plain: on(26), hovered: on(38), behind: None })
    };
    Some(Faces { minimize: face("minimize")?, maximize: face("maximize")?, restore: face("restore")?, close: face("close")?, width: 37.0, margin: 5.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test").join(format!("{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const SQUARE: &str = "<svg viewBox=\"0 0 50 50\"><path d=\"M0 0h9v9z\"/></svg>";

    #[test]
    fn a_desktop_without_all_of_its_drawings_has_none() {
        let folder = Folder::new("button-drawings");
        for name in ["minimize", "maximize", "maximized", "close"] {
            for state in ["normal", "hover"] {
                assert!(kde(folder.path()).is_none());
                std::fs::write(folder.path().join(format!("{name}-{state}.svg")), SQUARE).unwrap();
            }
        }
        assert!(kde(folder.path()).is_some());
        // Some themes leave empty ones.
        std::fs::write(folder.path().join("close-hover.svg"), "<svg viewBox=\"0 0 50 50\"></svg>").unwrap();
        assert!(kde(folder.path()).is_none());
        std::fs::write(folder.path().join("close-hover.svg"), SQUARE.repeat(5000)).unwrap();
        assert!(kde(folder.path()).is_none());
        for name in ["minimize", "maximize", "restore", "close"] {
            assert!(gnome(folder.path()).is_none());
            std::fs::write(folder.path().join(format!("window-{name}-symbolic.svg")), SQUARE).unwrap();
        }
        assert!(gnome(folder.path()).is_some());
    }

    #[test]
    fn a_drawing_is_read_again_only_if_its_file_has_changed() {
        let folder = Folder::new("button-again");
        let file = folder.path().join("close.svg");
        std::fs::write(&file, SQUARE).unwrap();
        let first = drawing(folder.path(), "close").unwrap();
        assert!(Arc::ptr_eq(&first, &drawing(folder.path(), "close").unwrap()));
        std::fs::write(&file, format!("{SQUARE}\n")).unwrap();
        assert!(!Arc::ptr_eq(&first, &drawing(folder.path(), "close").unwrap()));
        std::fs::remove_file(&file).unwrap();
        assert!(drawing(folder.path(), "close").is_none());
    }

    #[test]
    fn the_order_is_in_the_settings_of_gtk() {
        let folder = Folder::new("button-order");
        let file = folder.path().join("settings.ini");
        assert_eq!(written(&file), None);
        std::fs::write(&file, "[Settings]\ngtk-theme-name=Breeze\n").unwrap();
        assert_eq!(written(&file), None);
        std::fs::write(&file, "[Settings]\ngtk-decoration-layout = close:maximize\n").unwrap();
        assert_eq!(written(&file), Some(Order::parse("close:maximize")));
    }
}
