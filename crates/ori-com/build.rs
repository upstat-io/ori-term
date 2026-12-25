//! For Windows the program carries its icon, version and manifest, as the installer does.

#[path = "../ori-setup/build.rs"]
mod about;

fn main() {
    println!("cargo:rerun-if-changed=../ori-setup/build.rs");
    about::main();
}
