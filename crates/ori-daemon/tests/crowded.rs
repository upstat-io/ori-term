//! Windows that come to the daemon when no more files can be open. In a process of its own, as the limit counts for
//! the whole of one.
#![cfg(unix)]

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// A bound on a broken test, not a wait: what is read ends when the other side lets go.
const LIMIT: Duration = Duration::from_secs(10);
/// Tells this program, run as another process, where its socket is.
const SOCKET: &str = "CROWDED_SOCKET";

#[test]
fn a_caller_is_turned_away_at_the_limit_of_open_files() {
    // The path of a socket has to be short.
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/w{}", std::process::id()));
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
    let (ready, is_ready) = std::sync::mpsc::channel();
    let its = socket.clone();
    std::thread::spawn(move || {
        ori_daemon::serve(&its, || Ok(ready.send(())?)).unwrap();
    });
    is_ready.recv_timeout(LIMIT).unwrap();

    let stat = File::open("/proc/self/stat").ok();
    // Three times, as the place that is kept for this has to be there again.
    for _ in 0..3 {
        let mut open: Vec<File> = std::iter::from_fn(|| File::open("/dev/null").ok()).collect();
        assert!(open.len() < 40, "there is no limit");
        // The caller is in this process too and needs one.
        open.pop();
        let mut turned_away = UnixStream::connect(&socket).unwrap();
        // macOS refuses this for a line that the other side has closed already, and then the read ends at once.
        if let Err(why) = turned_away.set_read_timeout(Some(LIMIT)) {
            let known = cfg!(target_os = "macos") && why.kind() == ErrorKind::InvalidInput;
            assert!(known, "{why}");
        }
        let (began, used) = (Instant::now(), at_work(stat.as_ref()));
        let heard = turned_away.read(&mut [0]).map_err(|e| e.kind());
        let used = at_work(stat.as_ref()).zip(used).map(|(now, before)| now - before);
        assert!(matches!(heard, Ok(0) | Err(ErrorKind::ConnectionReset)), "heard {heard:?} after {:?}, with {used:?} hundredths of a second at work", began.elapsed());
    }
    // Everything is closed again, and the next one is served.
    let window = ori_daemon::Daemon::connect(&socket, || unreachable!("a daemon is there")).unwrap();
    assert!(ori_pty::Host::left(&window).is_empty());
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
