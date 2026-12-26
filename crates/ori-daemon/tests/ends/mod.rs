//! What every test of a daemon does when it fails.

use ori_daemon::Daemon;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;

/// A bound for a daemon that no longer answers.
const LIMIT: Duration = Duration::from_secs(60);

/// Ends what a daemon still keeps, and with that the daemon. It would keep it for good. Nothing
/// that goes wrong here may hide why the test failed or hold it up for long, so it is done beside it.
pub fn end_all(socket: PathBuf) {
    let (tell, told) = channel();
    std::thread::spawn(move || {
        // If none runs there any more, none is to begin: this one never says that it is ready.
        if let Ok(daemon) = Daemon::connect(&socket, || Command::new("false"))
            && let Ok((shells, _)) = daemon.list()
        {
            for pid in shells.iter().filter_map(|s| s.pid) {
                let (program, how) = if cfg!(windows) { ("taskkill", ["/F", "/PID"].as_slice()) } else { ("kill", ["-9"].as_slice()) };
                let _ = Command::new(program).args(how).arg(pid.to_string()).stdout(Stdio::null()).stderr(Stdio::null()).status();
            }
        }
        let _ = tell.send(());
    });
    let _ = told.recv_timeout(LIMIT);
}
