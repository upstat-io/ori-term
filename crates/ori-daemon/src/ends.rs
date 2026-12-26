//! Waits for programs to end. On Linux one thread does so for all of them; elsewhere, and
//! where the system is too old for that, each has one.

use ori_pty::Program;
use std::io::Result;
use std::thread;

/// What is to be done once a program has ended, with what it ended with.
type Then = Box<dyn FnOnce(u32) + Send>;

#[derive(Default)]
pub struct Ends {
    #[cfg(target_os = "linux")]
    together: together::Together,
}

impl Ends {
    pub fn wait(&self, program: Program, then: impl FnOnce(u32) + Send + 'static) -> Result<()> {
        let then: Then = Box::new(then);
        #[cfg(target_os = "linux")]
        let Some((program, then)) = self.together.wait(program, then) else { return Ok(()) };
        alone(program, then)
    }
}

fn alone(program: Program, then: Then) -> Result<()> {
    thread::Builder::new().name("shell".into()).stack_size(128 << 10).spawn(move || then(program.wait()))?;
    Ok(())
}

#[cfg(target_os = "linux")]
mod together {
    use super::{Then, alone};
    use ori_pty::Program;
    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::process::{Pid, PidfdFlags, pidfd_open};
    use std::io::{Read, Write};
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread;

    struct One {
        /// Can be read once the program has ended.
        end: OwnedFd,
        program: Program,
        then: Then,
    }

    type New = Arc<Mutex<Vec<One>>>;

    /// The thread begins with the first program, and is there for as long as the daemon.
    #[derive(Default)]
    pub struct Together(Mutex<Option<(New, UnixStream)>>);

    impl Together {
        /// Gives both back if this one cannot be waited for here.
        pub fn wait(&self, program: Program, then: Then) -> Option<(Program, Then)> {
            let pid = program.pid().and_then(|p| Pid::from_raw(p.try_into().ok()?));
            let Some(end) = pid.and_then(|p| pidfd_open(p, PidfdFlags::empty()).ok()) else { return Some((program, then)) };
            let mut thread = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if thread.is_none() {
                *thread = begin().ok();
            }
            let Some((new, waker)) = &mut *thread else { return Some((program, then)) };
            new.lock().unwrap_or_else(PoisonError::into_inner).push(One { end, program, then });
            // If it is full, the thread is about to look anyway.
            let _ = waker.write(&[0]);
            None
        }
    }

    fn begin() -> std::io::Result<(New, UnixStream)> {
        let (waker, woken) = UnixStream::pair()?;
        waker.set_nonblocking(true)?;
        woken.set_nonblocking(true)?;
        let new = New::default();
        let shared = new.clone();
        thread::Builder::new().name("shells".into()).stack_size(128 << 10).spawn(move || work(&shared, &woken))?;
        Ok((new, waker))
    }

    fn work(new: &New, mut woken: &UnixStream) {
        let mut all: Vec<One> = Vec::new();
        loop {
            all.append(&mut new.lock().unwrap_or_else(PoisonError::into_inner));
            let mut fds: Vec<_> = std::iter::once(PollFd::new(woken, PollFlags::IN)).chain(all.iter().map(|o| PollFd::new(&o.end, PollFlags::IN))).collect();
            if rustix::io::retry_on_intr(|| poll(&mut fds, None)).is_err() {
                // The system has no room to look at all of them at once.
                drop(fds);
                for one in all.drain(..) {
                    let _ = alone(one.program, one.then);
                }
                continue;
            }
            let ended: Vec<bool> = fds[1..].iter().map(|f| !f.revents().is_empty()).collect();
            drop(fds);
            let over = loop {
                match woken.read(&mut [0; 64]) {
                    Ok(0) => break true,
                    Ok(_) => {}
                    Err(_) => break false,
                }
            };
            let mut ended = ended.into_iter();
            for one in all.extract_if(.., |_| ended.next() == Some(true)) {
                (one.then)(one.program.wait());
            }
            if over {
                // Nobody adds one any more, and to look on here would never wait.
                all.append(&mut new.lock().unwrap_or_else(PoisonError::into_inner));
                for one in all {
                    let _ = alone(one.program, one.then);
                }
                return;
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::super::Ends;
        use ori_pty::{Program, Size, Spec};
        use std::cell::RefCell;
        use std::collections::HashSet;
        use std::sync::mpsc::{Sender, channel};
        use std::time::Duration;

        #[test]
        fn one_thread_hears_how_each_program_ended() {
            let ends = Ends::default();
            let (tell, told) = channel();
            let mut open = Vec::new();
            for code in 0..20_u32 {
                let spec = Spec { command: ["/bin/sh".into(), "-c".into(), format!("read a; exit {code}")].into(), ..Spec::default() };
                let (program, terminal) = Program::start(&spec, Size { rows: 24, columns: 80, width: 0, height: 0 }, None).unwrap();
                let tell = tell.clone();
                let then = move |ended| tell.send((code, ended, std::thread::current().id())).unwrap();
                assert!(ends.together.wait(program, Box::new(then)).is_none(), "this system cannot do that");
                open.push((code, terminal));
            }
            // Not in the order in which they began.
            let mut threads = HashSet::new();
            for (code, terminal) in open.iter().rev() {
                rustix::io::write(terminal, b"\n").unwrap();
                let (which, ended, thread) = told.recv_timeout(Duration::from_secs(60)).unwrap();
                assert_eq!((which, ended), (*code, *code));
                threads.insert(thread);
            }
            assert_eq!(threads.len(), 1);
        }

        /// Says that its thread has ended.
        struct Last(Sender<u32>);

        impl Drop for Last {
            fn drop(&mut self) {
                let _ = self.0.send(u32::MAX);
            }
        }

        thread_local!(static LAST: RefCell<Option<Last>> = const { RefCell::new(None) });

        #[test]
        fn the_thread_ends_with_whoever_asked_and_forgets_no_program() {
            let ends = Ends::default();
            let (tell, told) = channel();
            let [ended, runs] = [3_u32, 4].map(|code| {
                let spec = Spec { command: ["/bin/sh".into(), "-c".into(), format!("read a; exit {code}")].into(), ..Spec::default() };
                let (program, terminal) = Program::start(&spec, Size { rows: 24, columns: 80, width: 0, height: 0 }, None).unwrap();
                let tell = tell.clone();
                let then = move |ended| {
                    if code == 3 {
                        LAST.set(Some(Last(tell.clone())));
                    }
                    tell.send(ended).unwrap();
                };
                assert!(ends.together.wait(program, Box::new(then)).is_none(), "this system cannot do that");
                terminal
            });
            let hear = |what| assert_eq!(told.recv_timeout(Duration::from_secs(60)), Ok(what));
            rustix::io::write(&ended, b"\n").unwrap();
            hear(3);
            drop(ends);
            hear(u32::MAX);
            rustix::io::write(&runs, b"\n").unwrap();
            hear(4);
        }
    }
}
