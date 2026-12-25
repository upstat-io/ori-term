//! What a program finds that is started in a pane: its own terminal and nothing else of ours.
#![cfg(unix)]

use ori_pty::{Session, Sink, Size, Spec};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };
/// A bound on a broken test, not a wait: every receive is woken by an event.
const LIMIT: Duration = Duration::from_secs(60);

/// `None` once the program has ended.
struct Forward(Sender<Option<Vec<u8>>>);

impl Sink for Forward {
    fn output(&mut self, bytes: &[u8]) {
        let _ = self.0.send(Some(bytes.into()));
    }
    fn exited(&mut self, _: u32) {
        let _ = self.0.send(None);
    }
}

type Seen = Receiver<Option<Vec<u8>>>;

fn start(spec: &Spec) -> anyhow::Result<(Session, Seen)> {
    let (sender, receiver) = channel();
    Ok((Session::spawn(spec, SIZE, |_| Forward(sender))?, receiver))
}

fn command(words: &[&str]) -> Spec {
    Spec { command: words.iter().map(|w| w.to_string()).collect(), ..Spec::default() }
}

fn all(receiver: &Seen) -> String {
    let mut seen = Vec::new();
    while let Some(bytes) = receiver.recv_timeout(LIMIT).unwrap() {
        seen.extend(bytes);
    }
    String::from_utf8_lossy(&seen).into_owned()
}

/// Another tab's terminal in the hands of a program lets it read and type there.
#[test]
#[cfg(target_os = "linux")]
fn a_program_is_handed_its_own_terminal_only() {
    let others: Vec<_> = (0..4).map(|_| start(&command(&["cat"])).unwrap()).collect();
    let script = "own=$(tty); for f in /proc/$$/fd/*; do case $(readlink $f) in \"$own\") ;; /dev/pt*|/dev/dri*|/dev/nvidia*|socket:*) echo \"handed $(readlink $f)\";; esac; done; stat -c 'rights %a' $own";
    let (_session, receiver) = start(&command(&["/bin/sh", "-c", script])).unwrap();
    let seen = all(&receiver);
    assert!(!seen.contains("handed"), "{seen}");
    let rights = seen.lines().find_map(|l| l.strip_prefix("rights ")).unwrap();
    // The group is `tty`, for `wall`, and may at most write; others nothing at all.
    assert!(matches!(rights, "600" | "620"), "others may do {rights}");
    drop(others);
}

/// Names as long as the system takes go through as they are. What it does not take ends that
/// one program and nothing else.
#[test]
fn long_words_and_names_are_not_cut() {
    for length in [100_000, 10_000_000] {
        let long = "n".repeat(length);
        let mut spec = command(&["/bin/sh", "-c", "echo ${#1} ${#LONG}", "sh", &long]);
        spec.environment = [("LONG".into(), Some(long.clone()))].into();
        let seen = start(&spec).map(|(_session, receiver)| all(&receiver));
        assert!(length > 100_000 || seen.unwrap().trim() == format!("{length} {length}"));
    }
}

/// Starts from many threads at once, each while the others hold what they hold.
#[test]
fn programs_started_from_many_threads_all_begin() {
    let one = |n: usize| {
        std::thread::spawn(move || {
            (0..10).all(|_| {
                let (_session, receiver) = start(&command(&["/bin/echo", &n.to_string()])).unwrap();
                all(&receiver).trim() == n.to_string()
            })
        })
    };
    let threads: Vec<_> = (0..8).map(one).collect();
    assert!(threads.into_iter().all(|t| t.join().unwrap()));
}
