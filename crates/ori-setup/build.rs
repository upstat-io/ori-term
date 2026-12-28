//! Gives a program for Windows its icon, its version and what it asks of the system. The app
//! builds with this as well.

use std::path::PathBuf;
use std::process::Command;

/// What the app is called wherever a person reads its name. The programs have it from here as
/// `env!("ORI_NAME")`. The command, folders and all that other programs go by are `ori-term`.
const NAME: &str = "Oriterm";

pub fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-env=ORI_NAME={NAME}");
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    if var("CARGO_CFG_TARGET_OS") != "windows" || var("CARGO_CFG_TARGET_ENV") != "gnu" {
        return;
    }
    let assets = PathBuf::from(var("CARGO_MANIFEST_DIR")).join("../../assets");
    let (icon, manifest) = (assets.join("icon/ori-term.ico"), assets.join("windows/ori-term.manifest"));
    for file in [&icon, &manifest] {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    let path = |p: &PathBuf| p.display().to_string().replace('\\', "/");
    let version = var("CARGO_PKG_VERSION");
    let numbers = format!("{},{},{},0", var("CARGO_PKG_VERSION_MAJOR"), var("CARGO_PKG_VERSION_MINOR"), var("CARGO_PKG_VERSION_PATCH"));
    // Windows shows this for a program that runs, in its list of them for one.
    let about = if var("CARGO_PKG_NAME") == "ori-setup" { format!("{NAME} Setup") } else { NAME.into() };
    let text = format!(
        "1 ICON \"{}\"\n1 24 \"{}\"\n1 VERSIONINFO\nFILEVERSION {numbers}\nPRODUCTVERSION {numbers}\nBEGIN\nBLOCK \"StringFileInfo\"\nBEGIN\nBLOCK \"040904B0\"\nBEGIN\nVALUE \"FileDescription\", \"{about}\"\nVALUE \"ProductName\", \"{NAME}\"\nVALUE \"CompanyName\", \"Elucid Soft\"\nVALUE \"FileVersion\", \"{version}\"\nVALUE \"ProductVersion\", \"{version}\"\nEND\nEND\nBLOCK \"VarFileInfo\"\nBEGIN\nVALUE \"Translation\", 0x409, 1200\nEND\nEND\n",
        path(&icon),
        path(&manifest)
    );
    let out = PathBuf::from(var("OUT_DIR"));
    let (script, object) = (out.join("about.rc"), out.join("about.o"));
    std::fs::write(&script, text).expect("the folder for this is there");
    let tool = format!("{}-w64-mingw32-windres", var("CARGO_CFG_TARGET_ARCH"));
    let done = Command::new(&tool).arg(&script).arg(&object).status().or_else(|_| Command::new("windres").arg(&script).arg(&object).status());
    assert!(done.is_ok_and(|s| s.success()), "{tool} is needed, which comes with the linker for this system");
    println!("cargo:rustc-link-arg-bins={}", object.display());
}
