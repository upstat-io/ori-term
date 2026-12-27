//! Plays a sound through whichever player the machine has. A sound library of our own would
//! weigh on everybody for what most have turned off, and hold a device open.

use crate::system::{RATE, Sound};
use anyhow::{Context, Result, bail};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::fs::File;
use std::io::{Seek, Write};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

/// A song by mistake, or a player that hangs, must come to an end.
const LONGEST: Duration = Duration::from_secs(60);

/// Each with what it is told before the name of a file, and for bare samples on its input.
/// PulseAudio's works with PipeWire too, and ALSA's where neither runs.
const PLAYERS: [(&str, &[&str], &[&str]); 3] = [
    ("paplay", &[], &["--raw", "--format=s16le", "--channels=1"]),
    ("pw-cat", &["--playback"], &["--playback", "--raw", "--format=s16", "--channels=1", "-"]),
    ("aplay", &["--quiet"], &["--quiet", "--file-type=raw", "--format=S16_LE", "--channels=1"]),
];

/// Returns when it was heard to its end.
pub fn play(sound: &Sound) -> Result<()> {
    let folders: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    play_with(&folders, sound, LONGEST)
}

fn play_with(folders: &[PathBuf], sound: &Sound, longest: Duration) -> Result<()> {
    let end = Instant::now() + longest;
    let mut failed = None;
    for (name, for_file, for_samples) in PLAYERS {
        // A relative folder is whichever one the app was started in.
        let Some(program) = folders.iter().filter(|f| f.is_absolute()).map(|f| f.join(name)).find(|p| p.is_file()) else { continue };
        let mut command = ori_pty::program(program);
        match sound {
            Sound::File(path) => command.args(for_file).arg(path).stdin(Stdio::null()),
            Sound::Samples(samples) => command.arg(format!("--rate={RATE}")).args(for_samples).stdin(input(samples)?),
        };
        let child = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn().with_context(|| format!("sound player {name} could not start"))?;
        if ends_well(child, end)? {
            return Ok(());
        }
        failed = Some(name);
    }
    match failed {
        Some(name) => bail!("sound player {name} reported an error"),
        None => bail!("no sound player is installed. Install paplay, pw-cat, or aplay."),
    }
}

/// In memory, and whole before the player begins: one that does not read holds up nobody.
fn input(samples: &[i16]) -> Result<File> {
    let mut file = File::from(rustix::fs::memfd_create("sound", rustix::fs::MemfdFlags::CLOEXEC)?);
    file.write_all(&samples.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>())?;
    file.rewind()?;
    Ok(file)
}

/// One that is stopped because it takes too long has been heard.
fn ends_well(mut child: Child, end: Instant) -> Result<bool> {
    let handle = pidfd_open(Pid::from_child(&child), PidfdFlags::empty())?;
    let left = end.saturating_duration_since(Instant::now());
    let ended = poll(&mut [PollFd::new(&handle, PollFlags::IN)], Some(&left.try_into()?))? > 0;
    if !ended {
        child.kill()?;
    }
    Ok(child.wait()?.success() || !ended)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Self {
            let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/play-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder.canonicalize().unwrap())
        }

        /// Written by another process: a file that this one had open for writing is busy to
        /// whatever another test starts at that moment, and cannot be run.
        fn program(&self, name: &str, text: &str) {
            let text = format!("#!/bin/sh\ncd '{}'\n{text}", self.0.display());
            let write = std::process::Command::new("/bin/sh").args(["-c", "printf '%s\\n' \"$1\" > \"$0\"; chmod 755 \"$0\""]).arg(self.0.join(name)).arg(text).status();
            assert!(write.unwrap().success());
        }

        fn play(&self, sound: &Sound) -> Result<()> {
            play_with(&[PathBuf::from("."), self.0.clone()], sound, LONGEST)
        }

        fn read(&self, name: &str) -> Vec<u8> {
            std::fs::read(self.0.join(name)).unwrap()
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn samples_go_to_a_player_as_they_are() {
        let place = Place::new("samples");
        place.program("paplay", "echo \"$@\" > told; /usr/bin/cat > heard");
        place.play(&Sound::Samples(vec![1, -2, 300])).unwrap();
        assert_eq!(place.read("heard"), [1, 0, 254, 255, 44, 1]);
        assert_eq!(place.read("told"), b"--rate=22050 --raw --format=s16le --channels=1\n");
    }

    #[test]
    fn the_next_player_is_asked_if_one_cannot() {
        let place = Place::new("next");
        place.program("paplay", "exit 1");
        assert!(place.play(&Sound::File("/a b.oga".into())).unwrap_err().to_string().contains("paplay reported an error"));
        place.program("pw-cat", "printf '%s|' \"$@\" > told");
        place.play(&Sound::File("/a b.oga".into())).unwrap();
        assert_eq!(place.read("told"), b"--playback|/a b.oga|");
    }

    #[test]
    fn one_that_does_not_end_is_stopped() {
        let place = Place::new("endless");
        // Reads from a pipe that it holds open itself.
        place.program("paplay", "/usr/bin/mkfifo wait; exec 3<>wait; read a <&3");
        play_with(std::slice::from_ref(&place.0), &Sound::Samples(vec![0; 100_000]), Duration::from_millis(20)).unwrap();
    }

    #[test]
    fn a_machine_without_a_player_says_what_is_missing() {
        assert!(Place::new("none").play(&Sound::Samples(vec![])).unwrap_err().to_string().contains("paplay"));
    }
}
