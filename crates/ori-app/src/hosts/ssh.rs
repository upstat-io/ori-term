//! The person's ssh while it runs, and what it complains about.

use std::io::{Error, Read, Result};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

/// How much of what ssh complains about is kept, from the end.
const KEPT: usize = 4 << 10;

/// How long the last words of ssh are waited for once it has let go of the line: a master of
/// its connections, which stays, may hold on to them.
const LAST_WORDS: Duration = Duration::from_millis(200);

#[derive(Debug)]
pub struct Running {
    pub to: ChildStdin,
    pub from: ChildStdout,
    pub child: Child,
    pub complaints: Complaints,
}

#[derive(Debug)]
pub struct Complaints {
    kept: Arc<Mutex<Vec<u8>>>,
    /// Ends with them.
    over: Receiver<()>,
}

impl Running {
    pub fn begin(command: &mut Command) -> Result<Self> {
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let (Some(to), Some(from), Some(mut complains)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else { return Err(Error::other("no way to talk to it")) };
        let kept = Arc::new(Mutex::new(Vec::new()));
        let (ends, over) = channel::<()>();
        let keeps = kept.clone();
        thread::Builder::new().name("ssh-errors".into()).stack_size(128 << 10).spawn(move || {
            let _until_the_end = ends;
            let mut piece = [0; 1024];
            while let Ok(read @ 1..) = complains.read(&mut piece) {
                let mut kept = keeps.lock().unwrap_or_else(PoisonError::into_inner);
                kept.extend(&piece[..read]);
                let more = kept.len().saturating_sub(KEPT);
                kept.drain(..more);
            }
        })?;
        Ok(Self { to, from, child, complaints: Complaints { kept, over } })
    }
}

pub fn end(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

impl Complaints {
    /// The last of them, for when ssh has let go of the line.
    pub fn last(&self) -> String {
        let _ = self.over.recv_timeout(LAST_WORDS);
        String::from_utf8_lossy(&self.kept.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
    }
}
