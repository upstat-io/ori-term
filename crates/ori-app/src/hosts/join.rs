//! The line to another machine. It is the person's own `ssh`, so all that their settings say of
//! the machine holds, and there is one for all of its panes.

use super::ask::Asking;
use super::{News, WORD, copying};
use crate::app::Signal;
use crate::system;
use anyhow::{Context, Error, Result, anyhow, bail};
use ori_daemon::far::{Far, Said, relay};
use ori_pty::{Hear, HearOn, Host, Size, Source, Spec};
use ori_vt::unseen::is_unseen;
use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;

/// How much of what ssh complains about is kept, from the end.
const COMPLAINTS: usize = 4 << 10;

/// How long the last words of ssh are waited for once it has let go of the line: a master of
/// its connections, which stays, may hold on to them.
const LAST_WORDS: Duration = Duration::from_millis(200);

/// How long quitting waits until the machines were told what is to end.
const FAREWELL: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Lines {
    joined: HashMap<String, Line>,
    /// The number of the last one, by which late news of one that is gone is told apart.
    last: u64,
    /// The machines that are looked at or copied to, or for which the person is asked, each with
    /// the number of that.
    copying: HashMap<String, u64>,
    asking: Option<Asking>,
}

struct Line {
    number: u64,
    far: Far,
    ssh: Ssh,
    /// Ends with the line.
    over: Receiver<()>,
    greeted: bool,
    /// It fails rather than asks.
    quiet: bool,
}

type Ssh = Arc<Mutex<Option<Child>>>;

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Drop for Line {
    fn drop(&mut self) {
        // One that is joined ends by itself once nothing is shown over it.
        if !self.greeted && let Some(ssh) = &mut *lock(&self.ssh) {
            let _ = ssh.kill();
        }
    }
}

/// Many a login that runs a command has only the shortest of paths.
fn there() -> String {
    format!("exec sh -c 'PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:/usr/local/bin:/opt/homebrew/bin:$PATH\"; exec ori-term {WORD}'")
}

/// What ssh is started with: the words of the person, and what a line needs. Whether it hands on
/// their keys, their screen or a port is for their own settings to say, and never for us.
fn words(own: &[String], name: &str, quiet: bool, runs: String) -> Vec<String> {
    let quiet: &[&str] = if quiet { &["-o", "BatchMode=yes"] } else { &[] };
    let ours = ["-T", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "--", name];
    own.iter().cloned().chain(quiet.iter().chain(&ours).map(|w| w.to_string())).chain([runs]).collect()
}

/// Why ssh did not even start.
fn unstarted(program: &str, why: std::io::Error) -> Error {
    if why.kind() != ErrorKind::NotFound {
        return Error::new(why).context(format!("Could not start {program}"));
    }
    let advice = if cfg!(windows) { "Turn on the OpenSSH Client optional feature, or install Git, which includes ssh." } else { "Install OpenSSH." };
    anyhow!("could not find {program}. {advice} You can also set `app.ssh` to another program.")
}

/// The last line that ssh said, and whether it is that the app is not there.
fn complaint(said: &[u8]) -> Option<(String, bool)> {
    let text = String::from_utf8_lossy(said);
    let mut lines = text.lines().map(|l| l.chars().filter(|c| !is_unseen(*c)).collect::<String>().trim().to_string());
    let said = lines.rfind(|l| !l.is_empty())?;
    // As the shells there have it, each in its own words.
    let missing = ["ori-term: not found", "ori-term: command not found", "ori-term: No such file or directory"].iter().any(|w| said.ends_with(w));
    Some((if missing { "the app is not installed on the remote host, or not in a login shell's `PATH`".into() } else { said }, missing))
}

impl Lines {
    /// The machine, which is joined first if it is not. A `quiet` try fails where the person would
    /// have to be asked.
    pub fn at(&mut self, name: &str, ssh: &[String], quiet: bool, proxy: &EventLoopProxy<Signal>) -> Result<&dyn Host> {
        // One that has ended, of which the news is still to come, or one that may not ask.
        self.joined.retain(|n, line| n != name || !line.far.is_over() && (quiet || line.greeted || !line.quiet));
        if !self.joined.contains_key(name) {
            let line = self.join(name, ssh, quiet, proxy)?;
            self.joined.insert(name.into(), line);
        }
        Ok(&self.joined.get(name).context("it was just joined")?.far)
    }

    /// Whether there was a line, and it has ended.
    pub fn is_over(&self, name: &str) -> bool {
        self.joined.get(name).is_none_or(|line| line.far.is_over())
    }

    /// The person's ssh with what is to run on the machine, and with its questions coming here.
    fn command(&mut self, name: &str, ssh: &[String], quiet: bool, runs: String, proxy: &EventLoopProxy<Signal>) -> Result<Command> {
        let (program, own) = ssh.split_first().context("no ssh program is set because `app.ssh` is empty. Set one in settings.")?;
        let asking = match &self.asking {
            Some(asking) => asking,
            None => self.asking.insert(Asking::begin(proxy)?),
        };
        let mut command = Command::new(program);
        command.args(words(own, name, quiet, runs)).envs(asking.variables(name)?);
        ori_pty::as_before(&mut command);
        system::silence(&mut command);
        Ok(command)
    }

    /// Looks at a machine for whether the app could be copied to a folder there.
    pub fn see(&mut self, name: &str, ssh: &[String], to: &'static str, proxy: &EventLoopProxy<Signal>) -> Result<()> {
        let command = self.command(name, ssh, false, copying::look(to)?, proxy)?;
        self.copy(name, proxy, move || News::Seen(copying::see(command).map_err(|e| format!("{e:#}"))))
    }

    /// Copies a program there.
    pub fn send(&mut self, name: &str, ssh: &[String], to: &'static str, program: File, proxy: &EventLoopProxy<Signal>) -> Result<()> {
        let runs = copying::put(to, program.metadata()?.len())?;
        let command = self.command(name, ssh, false, runs, proxy)?;
        self.copy(name, proxy, move || News::Sent(copying::send(command, program).map_err(|e| format!("{e:#}"))))
    }

    fn copy(&mut self, name: &str, proxy: &EventLoopProxy<Signal>, what: impl FnOnce() -> News + Send + 'static) -> Result<()> {
        let (number, host, proxy) = (self.numbered(name), name.to_string(), proxy.clone());
        thread::Builder::new().name("ssh-copy".into()).stack_size(256 << 10).spawn(move || drop(proxy.send_event(Signal::Host(host, number, what()))))?;
        Ok(())
    }

    /// The number under which the next news of a copy to a machine has to come.
    pub fn numbered(&mut self, name: &str) -> u64 {
        self.last += 1;
        self.copying.insert(name.into(), self.last);
        self.last
    }

    fn join(&mut self, name: &str, ssh: &[String], quiet: bool, proxy: &EventLoopProxy<Signal>) -> Result<Line> {
        let mut command = self.command(name, ssh, quiet, there(), proxy)?;
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|why| unstarted(&command.get_program().to_string_lossy(), why))?;
        let (to, from) = (child.stdin.take().context("no input")?, child.stdout.take().context("no output")?);
        let mut complains = child.stderr.take().context("no errors")?;
        let ssh: Ssh = Arc::new(Mutex::new(Some(child)));
        let complaints = Arc::new(Mutex::new(Vec::new()));
        let (complained, all_said) = channel::<()>();
        let kept = complaints.clone();
        thread::Builder::new().name("ssh-errors".into()).stack_size(128 << 10).spawn(move || {
            let _until_the_end = complained;
            let mut piece = [0; 1024];
            while let Ok(read @ 1..) = complains.read(&mut piece) {
                let mut kept = lock(&kept);
                kept.extend(&piece[..read]);
                let more = kept.len().saturating_sub(COMPLAINTS);
                kept.drain(..more);
            }
        })?;
        self.last += 1;
        let (number, own, proxy, host) = (self.last, ssh.clone(), proxy.clone(), name.to_string());
        let (ends, over) = channel::<()>();
        let (strange, unlike) = (Mutex::new(None), Mutex::new(None));
        let far = Far::over(from, to, move |said| {
            let _until_the_end = &ends;
            let news = match said {
                Said::Hello(_) => News::Joined,
                Said::Left { shells, kept } => News::Left { shells, kept },
                Said::Strange(why) => {
                    *lock(&strange) = Some(why);
                    return;
                }
                Said::Unlike(why) => {
                    *lock(&unlike) = Some(why);
                    return;
                }
                Said::Gone => {
                    let _ = all_said.recv_timeout(LAST_WORDS);
                    let child = lock(&own).take();
                    child.into_iter().for_each(|mut child| {
                        let _ = child.kill();
                        let _ = child.wait();
                    });
                    // What ssh said may be no more than a warning, and has nothing to do with versions.
                    let known = |why: String| (why, false);
                    let why = lock(&unlike).take().map(known).or_else(|| complaint(&lock(&complaints))).or_else(|| lock(&strange).take().map(known));
                    let (why, missing) = why.unwrap_or_else(|| known("the connection was closed".into()));
                    News::Lost { why, missing }
                }
            };
            let _ = proxy.send_event(Signal::Host(host.clone(), number, news));
        })?;
        Ok(Line { number, far, ssh, over, greeted: false, quiet })
    }

    /// Takes the news in. False if it is of a line that another took the place of.
    pub fn said(&mut self, name: &str, number: u64, news: &News) -> bool {
        if matches!(news, News::Seen(_) | News::Allowed(_) | News::Sent(_)) {
            let of_now = self.copying.get(name) == Some(&number);
            if of_now {
                self.copying.remove(name);
            }
            return of_now;
        }
        let Some(line) = self.joined.get_mut(name).filter(|l| l.number == number) else { return false };
        match news {
            News::Joined => line.greeted = true,
            News::Lost { .. } => drop(self.joined.remove(name)),
            _ => {}
        }
        true
    }

    /// Asks a machine that was joined for what runs there without a window.
    pub fn list(&self, name: &str) -> Result<()> {
        self.joined.get(name).context("The remote host is not connected. Connect to it and try again.")?.far.list()
    }

    /// The machines to which there is a line, or one is coming about.
    pub fn all(&self) -> impl Iterator<Item = (&str, &dyn Host)> {
        self.joined.iter().map(|(name, line)| (name.as_str(), &line.far as &dyn Host))
    }

    pub fn is_empty(&self) -> bool {
        self.joined.is_empty() && self.asking.is_none()
    }

    pub fn keep_only(&mut self, shown: impl Fn(&str) -> bool) {
        self.joined.retain(|name, _| shown(name));
        // A look or a copy may still need a password.
        if self.joined.is_empty() && self.copying.is_empty() {
            self.asking = None;
        }
    }

    pub fn finish(&mut self) {
        let end = Instant::now() + FAREWELL;
        // The line is let go of first, and ends when all that was said has arrived.
        let overs: Vec<_> = self.joined.drain().filter(|l| l.1.greeted).map(|(_, mut line)| std::mem::replace(&mut line.over, channel().1)).collect();
        for over in overs {
            let _ = over.recv_timeout(end.saturating_duration_since(Instant::now()));
        }
        self.asking = None;
    }
}

/// Serves the shells of this machine to whoever started this, over the standard streams.
pub fn serve(settings: &Path) -> Result<()> {
    if cfg!(windows) {
        bail!("Windows computers are not yet supported as remote hosts");
    }
    let host = crate::owner::begin(settings, true, |problem| eprintln!("ori-term: {problem}"));
    relay(&Near(host), std::io::stdin().lock(), std::io::stdout())
}

/// The shells of this machine for one who cannot reach its files: finds the folder, and has the
/// shells mark their prompts.
struct Near(Box<dyn Host>);

impl Host for Near {
    fn start(&self, spec: &Spec, size: Size, hear: Hear) -> Result<Box<dyn Source>> {
        let directory = spec.directory.clone().filter(|d| d.is_dir()).or_else(crate::settings::home);
        let spec = Spec { directory, ..spec.clone() };
        let marked = spec.marks.then(|| crate::shells::marked(&spec, &crate::control::home()).ok()).flatten();
        self.0.start(marked.as_ref().unwrap_or(&spec), size, hear)
    }

    fn take(&self, number: u64, hear: HearOn) -> Result<Box<dyn Source>> {
        self.0.take(number, hear)
    }

    fn yields(&self, wanted: Box<dyn Fn(u64) + Send>) {
        self.0.yields(wanted);
    }

    fn left(&self) -> Vec<u64> {
        self.0.left()
    }

    fn kept(&self) -> Vec<String> {
        self.0.kept()
    }

    fn keep(&self, windows: &str) {
        self.0.keep(windows);
    }

    fn set_down(&self, windows: &str, programs: &[u64]) {
        self.0.set_down(windows, programs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_hands_on_no_keys_screen_or_port_unless_the_person_says_so() {
        for quiet in [false, true] {
            let all = words(&["-p".into(), "2222".into()], "-A", quiet, there());
            assert_eq!(all[..2], ["-p", "2222"]);
            let end = all.iter().position(|w| w == "--").unwrap();
            // A name cannot be an option, whatever it looks like.
            assert_eq!(all[end + 1..], ["-A".to_string(), there()]);
            let mut ours = all[2..end].iter();
            while let Some(word) = ours.next() {
                match word.as_str() {
                    "-T" => {}
                    "-o" => {
                        let set = ours.next().unwrap().split('=').next().unwrap();
                        assert!(["BatchMode", "ServerAliveInterval", "ServerAliveCountMax"].contains(&set), "{set}");
                    }
                    other => panic!("{other}"),
                }
            }
        }
    }

    #[test]
    fn the_last_that_ssh_said_is_the_reason() {
        assert_eq!(complaint(b"** WARNING **\r\nme@host: Permission denied (publickey).\x07\r\n\r\n"), Some(("me@host: Permission denied (publickey).".into(), false)));
        assert_eq!(complaint(b""), None);
        assert_eq!(complaint("no\u{202e} \u{ad}way\n\u{200b}\n".as_bytes()), Some(("no way".into(), false)));
        for shell in ["sh: line 1: exec: ori-term: not found", "sh: 1: exec: ori-term: not found", "sh: ori-term: No such file or directory"] {
            assert!(complaint(shell.as_bytes()).unwrap().1, "{shell}");
        }
        // One that is there and cannot run is another matter, and the reason must show.
        let old = "ori-term: /lib64/libm.so.6: version `GLIBC_2.44' not found (required by ori-term)";
        assert_eq!(complaint(old.as_bytes()), Some((old.into(), false)));
    }
}
