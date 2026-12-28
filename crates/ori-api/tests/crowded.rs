//! Callers when no more files can be open. In a process of its own, as the limit counts for
//! the whole of one.
#![cfg(unix)]

use std::fs::{DirBuilder, File};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// A bound on a broken test, not a wait: what is read ends when the other side lets go.
const LIMIT: Duration = Duration::from_secs(10);
/// Tells this program, run as another process, where its socket is.
const SOCKET: &str = "CROWDED_SOCKET";
/// EMFILE, which is the same on Linux and macOS.
const TOO_MANY: i32 = 24;

#[test]
fn a_caller_is_turned_away_at_the_limit_of_open_files() {
    // The path of a socket has to be short.
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/c{}", std::process::id()));
    std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
    let folder = folder.parent().unwrap().canonicalize().unwrap().join(folder.file_name().unwrap());
    let mut limited = Command::new("sh");
    limited.args(["-c", r#"ulimit -n 40; exec "$0" --exact --nocapture serves"#]).arg(std::env::current_exe().unwrap());
    let done = limited.env(SOCKET, folder.join("s")).output().unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    assert!(done.status.success(), "{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
}

/// Not a test by itself: the other starts this program again, and this is what runs then.
#[test]
fn serves() {
    let Some(socket) = std::env::var_os(SOCKET).map(PathBuf::from) else { return };
    DirBuilder::new().mode(0o700).create(socket.parent().unwrap()).unwrap();
    // A Mac lets go of a caller whom it has no file for, so nobody goes on standing there.
    if cfg!(target_os = "linux") {
        waits_without_a_place(&socket.with_file_name("o"));
    }

    let _server = ori_api::Server::new(&socket, |_, _| (), || ()).unwrap();

    let stat = File::open("/proc/self/stat").ok();
    // Three times, as the place that is kept for this has to be there again.
    for _ in 0..3 {
        let mut open: Vec<File> = std::iter::from_fn(|| File::open("/dev/null").ok()).collect();
        assert!(open.len() < 40, "there is no limit");
        // One who waits for callers may have a place for the next already, so the first are served.
        let mut served = Vec::new();
        while let Some(caller) = answered(&socket, &mut open, stat.as_ref()) {
            served.push(caller);
            assert!(served.len() < 5, "nobody is turned away");
        }
    }
    // Everything is closed again, and the next one is served.
    let mut served = UnixStream::connect(&socket).unwrap();
    // It answers what it does not understand.
    served.write_all(b"nothing\n").unwrap();
    served.set_read_timeout(Some(LIMIT)).unwrap();
    assert!(served.read(&mut [0]).unwrap() > 0);
}

/// With no place kept, as somebody else was quicker, nothing can be done but to wait.
fn waits_without_a_place(socket: &Path) {
    let listener = UnixListener::bind(socket).unwrap();
    let mut open: Vec<File> = std::iter::from_fn(|| File::open("/dev/null").ok()).collect();
    let spare = ori_pty::peer::Spare::new();
    open.pop();
    let _waits = UnixStream::connect(socket).unwrap();
    let began = Instant::now();
    assert!((0..4).all(|_| spare.accept(&listener).is_err()));
    assert!(began.elapsed() >= Duration::from_millis(10 + 20 + 40 + 80), "it asks again at once");
    open.clear();
    assert!(spare.accept(&listener).is_ok());
}

/// A caller who was answered. None if they were turned away.
fn answered(socket: &Path, open: &mut Vec<File>, stat: Option<&File>) -> Option<UnixStream> {
    let mut caller = loop {
        // The caller is in this process too and needs a place.
        open.pop().unwrap();
        match UnixStream::connect(socket) {
            Ok(caller) => break caller,
            // Whoever waits for callers has taken that one for the next.
            Err(why) if why.raw_os_error() == Some(TOO_MANY) => {}
            Err(why) => panic!("{why}"),
        }
    };
    // macOS refuses this for a line that the other side has closed already, and then the read ends at once.
    if let Err(why) = caller.set_read_timeout(Some(LIMIT)) {
        let known = cfg!(target_os = "macos") && why.kind() == ErrorKind::InvalidInput;
        assert!(known, "{why}");
    }
    // It answers what it does not understand. Whoever is turned away may not get this far.
    let _ = caller.write_all(b"nothing\n");
    let (began, used) = (Instant::now(), at_work(stat));
    let heard = caller.read(&mut [0]).map_err(|e| e.kind());
    let used = at_work(stat).zip(used).map(|(now, before)| now - before);
    assert!(matches!(heard, Ok(_) | Err(ErrorKind::ConnectionReset)), "heard {heard:?} after {:?}, with {used:?} hundredths of a second at work", began.elapsed());
    matches!(heard, Ok(1)).then_some(caller)
}

/// How much this process has been at work so far, in hundredths of a second, where that can be
/// read. The file is open from the start, as none can be opened at the limit.
fn at_work(stat: Option<&File>) -> Option<u64> {
    let mut text = [0; 1024];
    let read = stat?.read_at(&mut text, 0).ok()?;
    // The name comes first and may hold anything. The 12th and 13th after it are the time in the
    // program and the time in the system.
    let text = std::str::from_utf8(&text[..read]).ok()?.rsplit(')').next()?;
    let mut spent = text.split_whitespace().skip(11).map(|n| n.parse::<u64>().ok());
    Some(spent.next()?? + spent.next()??)
}
