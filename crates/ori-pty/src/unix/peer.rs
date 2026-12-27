//! Who is at the other end of a socket, by the word of the system and not by theirs.

mod spare;

pub use self::spare::Spare;
use std::io::Result;
use std::os::fd::{AsFd, AsRawFd};

/// The user there, and the process where the system says it. For whoever came it is the one that
/// came, and for whoever was reached the one that listens.
#[cfg(target_os = "linux")]
fn known(line: &impl AsFd) -> Result<(libc::uid_t, Option<libc::pid_t>)> {
    let mut who = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut length = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the socket is open, and there is room for as many bytes as it is told.
    let done = unsafe { libc::getsockopt(line.as_fd().as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut who).cast(), &mut length) };
    if done == 0 { Ok((who.uid, Some(who.pid))) } else { Err(std::io::Error::last_os_error()) }
}

#[cfg(not(target_os = "linux"))]
fn known(line: &impl AsFd) -> Result<(libc::uid_t, Option<libc::pid_t>)> {
    let (mut user, mut group) = (0, 0);
    // SAFETY: the socket is open, and both numbers are written to where it says.
    let done = unsafe { libc::getpeereid(line.as_fd().as_raw_fd(), &mut user, &mut group) };
    if done == 0 { Ok((user, None)) } else { Err(std::io::Error::last_os_error()) }
}

/// Whether it is a process of this user.
pub fn is_ours(line: &impl AsFd) -> bool {
    known(line).is_ok_and(|(user, _)| user == rustix::process::geteuid().as_raw())
}

/// Whether it is also bound by the same as this process, so that neither gains or loses anything
/// by what the other does for it. Where the system cannot say what binds it, only the user counts.
pub fn is_alike(line: &impl AsFd) -> bool {
    #[cfg(target_os = "linux")]
    let bound = known(line).is_ok_and(|(_, process)| process.is_some_and(|p| bounds(&p.to_string()).is_ok_and(|b| bounds("self").is_ok_and(|own| own == b))));
    #[cfg(not(target_os = "linux"))]
    let bound = true;
    is_ours(line) && bound
}

/// What a process sees of the system and may do in it: another one in a container or a sandbox.
#[cfg(target_os = "linux")]
fn bounds(process: &str) -> Result<Vec<String>> {
    let folder = std::path::Path::new("/proc").join(process);
    let mut all = Vec::new();
    for space in ["user", "mnt", "pid", "net", "ipc", "uts"] {
        all.push(std::fs::read_link(folder.join("ns").join(space))?.to_string_lossy().into_owned());
    }
    let status = std::fs::read_to_string(folder.join("status"))?;
    all.extend(status.lines().filter(|l| ["CapEff:", "NoNewPrivs:", "Seccomp"].iter().any(|s| l.starts_with(s))).map(String::from));
    // Not every system has such names.
    all.push(std::fs::read_to_string(folder.join("attr/current")).unwrap_or_default());
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    #[test]
    fn a_process_of_this_user_is_known() {
        let (one, other) = UnixStream::pair().unwrap();
        assert!(is_ours(&one) && is_ours(&other));
        assert!(is_alike(&one) && is_alike(&other));
    }

    #[test]
    fn what_is_no_line_is_nobody() {
        let file = std::fs::File::open("/dev/null").unwrap();
        assert!(!is_ours(&file) && !is_alike(&file));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_binds_a_process_is_read_or_nothing_is_said() {
        let own = bounds("self").unwrap();
        assert_eq!(own, bounds(&std::process::id().to_string()).unwrap());
        for part in ["mnt:[", "net:[", "CapEff:", "NoNewPrivs:", "Seccomp:"] {
            assert!(own.iter().any(|o| o.starts_with(part)), "{part} in {own:?}");
        }
        // No process has this number.
        assert!(bounds("0").is_err());
    }
}
