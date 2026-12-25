//! For Windows the program carries its icon, version and manifest, as the installer does. For
//! Linux functions that came out alike are in it once.

use std::path::Path;
use std::process::{Command, Stdio};

#[path = "../ori-setup/build.rs"]
mod about;

/// What makes the linker do so. Rust does not promise that two functions have two addresses. The
/// libraries for Lua and for packed data ask whether two are one, only to share an entry or to
/// spare a step. Those that are folded do the same, so both answers are right there.
const FOLD: &str = "-Wl,--icf=all";

fn main() {
    println!("cargo:rerun-if-changed=../ori-setup/build.rs");
    about::main();
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    if var("PROFILE") == "release" && var("CARGO_CFG_TARGET_OS") == "linux" && links_with(FOLD, var) {
        println!("cargo:rustc-link-arg-bins={FOLD}");
    }
}

/// Whether the linker here knows a word. The compiler brings one that does, but whoever builds
/// may have another.
fn links_with(word: &str, var: impl Fn(&str) -> String) -> bool {
    let folder = Path::new(&var("OUT_DIR")).join("links");
    let source = folder.join("empty.rs");
    if std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&source, "fn main() {}")).is_err() {
        return false;
    }
    let (linker, flags) = (var("RUSTC_LINKER"), var("CARGO_ENCODED_RUSTFLAGS"));
    let mut rustc = Command::new(var("RUSTC"));
    rustc.args(["--target", &var("TARGET"), &format!("-Clink-arg={word}")]).args(flags.split('\x1f').filter(|f| !f.is_empty()));
    if !linker.is_empty() {
        rustc.arg(format!("-Clinker={linker}"));
    }
    rustc.arg(&source).arg("-o").arg(folder.join("empty")).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}
