//! Sounds on macOS. The system's own player reads every format that the system knows, and
//! nothing of ours holds a device open.

use crate::sounding::{Sound, wave};
use anyhow::{Context, Result, ensure};
use objc2_app_kit::NSBeep;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use winit::window::Window;

/// The alert that the person chose, as loud as they have it. It always has one.
pub fn ring(_: &Window) -> Option<PathBuf> {
    NSBeep();
    None
}

/// Returns when it was heard to its end, or after a minute.
pub fn play(sound: &Sound) -> Result<()> {
    match sound {
        Sound::File(path) => heard(path),
        Sound::Samples(samples) => {
            // The player reads files only. This folder is the person's own.
            let path = std::env::temp_dir().join(format!("ori-term-tune-{}.wav", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
            let result = file.write_all(&wave(samples)).map_err(Into::into).and_then(|()| heard(&path));
            let _ = std::fs::remove_file(&path);
            result
        }
    }
}

fn heard(path: &Path) -> Result<()> {
    let mut player = Command::new("/usr/bin/afplay");
    let status = player.args(["--time", "60"]).arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().context("sound player afplay could not start")?;
    ensure!(status.success(), "sound player afplay reported an error: {}", path.display());
    Ok(())
}
