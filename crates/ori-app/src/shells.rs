//! Has the usual shells mark their prompts, from which the terminal knows commands and
//! what they printed. None of the person's files is touched: a shell is started so that it
//! reads a few lines of ours beside them.

use ori_config::file::{self, How, replace};
use ori_pty::Spec;
use std::io;
use std::path::Path;

const BASH: &str = include_str!("../../../assets/shell/ori.bash");
/// What it needs besides on Windows.
const INSIDE: &str = include_str!("../../../assets/shell/ori-inside.bash");
/// For the small ones.
const SH: &str = include_str!("../../../assets/shell/ori.sh");
const ZSH: &str = include_str!("../../../assets/shell/ori.zsh");
const FISH: &str = include_str!("../../../assets/shell/ori.fish");
const POWERSHELL: &str = include_str!("../../../assets/shell/ori.ps1");
/// What cmd shows as its prompt, if the person has no other.
const CMD: &str = "$P$G";

/// The same with a shell that marks its prompts, if it is one that is known and was not
/// told more than that it is a login shell: others are meant to run something.
pub fn marked(spec: &Spec, home: &Path) -> io::Result<Spec> {
    // A new version may say other things while the old one runs.
    let folder = &home.join(concat!("shell-", env!("CARGO_PKG_VERSION")));
    let shell;
    let (program, arguments) = match spec.command.split_first() {
        Some((program, arguments)) => (program.as_str(), arguments),
        None => {
            shell = ori_pty::shell().to_string_lossy().into_owned();
            (shell.as_str(), [].as_slice())
        }
    };
    let name = Path::new(program).file_stem().map_or(String::new(), |n| n.to_string_lossy().to_lowercase());
    let plain = |known: &[&str]| arguments.iter().all(|a| known.contains(&a.to_lowercase().as_str()));
    let known = |name: &str| spec.variable(name);
    let mut marked = spec.clone();
    // What a pane runs without being told is a login shell where there are such.
    let login = (spec.command.is_empty() && cfg!(unix)).then(|| "-l".to_string());
    let mut run = |before: &[&str], after: &[&str]| {
        let text = |all: &[&str]| all.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        marked.command = [vec![program.to_string()], text(before), login.clone().into_iter().collect(), arguments.to_vec(), text(after)].concat();
    };
    match name.as_str() {
        "bash" if cfg!(unix) && plain(&["-l", "--login", "-i"]) && !is_of_macos(program, known("PATH").as_deref()) => {
            let script = not_run(placed(home, folder, "ori.bash", BASH)?)?;
            run(&["--posix"], &[]);
            marked.environment.insert("ORI_ENV".into(), known("ENV"));
            marked.environment.insert("ENV".into(), Some(script));
        }
        // The bash of Git, and not the one of Windows, which starts WSL. It reads paths with
        // these slashes, and takes the others for quotes.
        "bash" if cfg!(windows) && plain(&["-l", "--login", "-i"]) && is_of_git(program) => {
            let script = not_run(placed(home, &std::path::absolute(folder)?, "ori.bash", &format!("{BASH}\n{INSIDE}"))?)?;
            run(&["--posix"], &[]);
            marked.environment.insert("ORI_ENV".into(), known("ENV"));
            marked.environment.insert("ENV".into(), Some(script.replace('\\', "/")));
        }
        "wsl" if cfg!(windows) && !spec.command.iter().any(|a| a == "-e" || a == "--exec" || a == "--") => within_wsl(&mut marked),
        "zsh" if cfg!(unix) && plain(&["-l", "--login", "-i"]) => {
            placed(home, &folder.join("zsh"), ".zshenv", ZSH)?;
            marked.environment.insert("ORI_ZDOTDIR".into(), known("ZDOTDIR"));
            marked.environment.insert("ZDOTDIR".into(), Some(folder.join("zsh").to_string_lossy().into_owned()));
        }
        "fish" if cfg!(unix) && plain(&["-l", "--login", "-i"]) => {
            let script = placed(home, folder, "ori.fish", FISH)?;
            run(&[], &["-C", &format!("source '{}'", script.replace('\\', "\\\\").replace('\'', "\\'"))]);
        }
        // As a login shell each reads files of its own besides, which are left to it.
        "sh" | "dash" | "ash" | "ksh" | "ksh93" | "mksh" if cfg!(unix) && !spec.command.is_empty() && plain(&["-i"]) => {
            let script = placed(home, folder, "ori.sh", SH)?;
            // They put in what stands for a variable in it, and some run what looks like a command.
            if !script.contains(['$', '`']) {
                marked.environment.insert("ORI_ENV".into(), known("ENV"));
                marked.environment.insert("ENV".into(), Some(script));
            }
        }
        "pwsh" | "powershell" if plain(&["-nologo", "-noprofile", "-login", "-l"]) => run(&[], &["-NoExit", "-Command", &code(POWERSHELL)]),
        "cmd" if plain(&[]) => {
            let own = known("PROMPT").unwrap_or_else(|| CMD.into());
            if !own.contains("133;A") {
                marked.environment.insert("PROMPT".into(), Some(format!(r"$e]133;D$e\$e]9;9;$P$e\$e]133;A;redraw=0$e\{own}$e]133;B$e\")));
            }
        }
        _ => {}
    }
    Ok(marked)
}

/// The place of a script for bash, which puts in what stands for a variable in it, and runs what
/// looks like a command.
fn not_run(script: String) -> io::Result<String> {
    if script.contains(['$', '`']) {
        return Err(io::Error::other("shell script folder location contains a dollar sign or backtick, which bash would run"));
    }
    Ok(script)
}

/// Whether a name leads to the bash that comes with macOS. It is so old that it reads nothing of
/// ours, and started as for ours it would not read the person's own files either.
fn is_of_macos(program: &str, path: Option<&str>) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let first = || std::env::split_paths(path?).map(|d| d.join(program)).find(|p| p.is_file());
    let file = if program.contains('/') { Some(program.into()) } else { first() };
    file.and_then(|f| f.canonicalize().ok()).is_some_and(|f| f == Path::new("/bin/bash"))
}

pub fn is_of_git(program: &str) -> bool {
    let path = program.to_lowercase().replace('/', "\\");
    path.ends_with(r"\bin\bash.exe") && !path.contains(r"\system32\")
}

/// Has the bash of a system in WSL mark its prompts. Which shell the person has there is not
/// known, so its command stays as it is: bash finds this in its environment, and to the
/// others it means nothing.
fn within_wsl(spec: &mut Spec) {
    // From the comment on, which is left out whole.
    let prompt = &BASH[BASH.find(PROMPT).expect("a test looks for it")..];
    // The first prompt is being made while this is read, and what was just added waits for the next.
    let script = [&code(INSIDE), &code(prompt), "__ori_prompt", "__ori_where"].join("\n");
    spec.environment.insert("PROMPT_COMMAND".into(), Some(FIRST.into()));
    spec.environment.insert("ORI_INSIDE".into(), Some(script));
    share(spec, &["PROMPT_COMMAND", "ORI_INSIDE"]);
}

/// Where the part of our lines for bash begins that is about its prompt.
const PROMPT: &str = "# Runs before each prompt";
const FIRST: &str = "eval \"$ORI_INSIDE\"";

/// Has WSL hand these variables on to its systems, beside those that the person shares.
pub fn share(spec: &mut Spec, names: &[&str]) {
    let own = spec.variable("WSLENV");
    let names = names.iter().map(|n| format!("{n}/u"));
    let all: Vec<_> = own.filter(|o| !o.is_empty()).into_iter().chain(names).collect();
    spec.environment.insert("WSLENV".into(), Some(all.join(":")));
}

/// Without what only people read, as it all stands in the command line.
fn code(script: &str) -> String {
    script.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect::<Vec<_>>().join("\n")
}

/// Puts a script where only this user can change it, unless it is there already.
fn placed(home: &Path, folder: &Path, name: &str, script: &str) -> io::Result<String> {
    if cfg!(windows) {
        // It lies where the app keeps things, which nobody makes again. Without it the shell starts
        // as it is.
        if !file::folder(folder)? {
            return Err(io::ErrorKind::NotFound.into());
        }
    } else {
        // Who may change the folder above could put another in its place.
        ori_api::private(home)?;
        ori_api::private(folder)?;
    }
    let path = folder.join(name);
    if std::fs::read(&path).ok().as_deref() != Some(script.as_bytes()) {
        // Another terminal may be reading it.
        replace(&path, script.as_bytes(), How::default())?;
    }
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(command: &[&str]) -> Spec {
        Spec { command: command.iter().map(|c| c.to_string()).collect(), environment: [("ENV", None), ("ZDOTDIR", None), ("PROMPT", None)].map(|(n, v)| (n.to_string(), v)).into(), ..Spec::default() }
    }

    #[test]
    fn what_runs_something_else_is_left_as_it_is() {
        let nowhere = Path::new("/nowhere/at/all");
        for command in [&["bash", "-c", "ls"][..], &["zsh", "-f"], &["vim"], &["powershell", "-File", "a.ps1"], &["cmd", "/c", "dir"], &["bash", "--norc"]] {
            assert_eq!(marked(&spec(command), nowhere).unwrap(), spec(command));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_bash_of_macos_is_left_alone_by_any_name_and_a_newer_one_is_not() {
        let home = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/newer-{}", std::process::id()));
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::write(home.join("bin/bash"), "").unwrap();
        std::fs::create_dir(home.join("linked")).unwrap();
        std::os::unix::fs::symlink("/bin/bash", home.join("linked/bash")).unwrap();
        let named = |name: &str, path: String| {
            let mut spec = spec(&[name, "-l"]);
            spec.environment.insert("PATH".into(), Some(path));
            marked(&spec, &home.join("run")).unwrap().command.len() > 2
        };
        let newer = home.join("bin").to_string_lossy().into_owned();
        let linked = home.join("linked/bash").to_string_lossy().into_owned();
        assert_eq!(["/bin/bash", "bash", &linked].map(|n| named(n, "/usr/bin:/bin".into())), [false; 3]);
        assert!(named("bash", format!("{newer}:/bin")) && !named("bash", format!("/bin:{newer}")));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn shells_of_windows_get_all_of_it_in_their_command_or_prompt() {
        let nowhere = Path::new("/nowhere/at/all");
        let shell = marked(&spec(&["pwsh.exe", "-NoLogo"]), nowhere).unwrap().command;
        assert_eq!(shell[..4], ["pwsh.exe", "-NoLogo", "-NoExit", "-Command"]);
        // One that would need quoting could end in the middle.
        assert!(!shell[4].contains(['"', '#']) && shell[4].contains("133;A"));
        let own = |own: Option<&str>| {
            let mut spec = spec(&["cmd.exe"]);
            spec.environment.insert("PROMPT".into(), own.map(String::from));
            marked(&spec, nowhere).unwrap().environment["PROMPT"].clone().unwrap()
        };
        assert_eq!(own(None), r"$e]133;D$e\$e]9;9;$P$e\$e]133;A;redraw=0$e\$P$G$e]133;B$e\");
        assert!(own(Some("$T$G")).contains(r"A;redraw=0$e\$T$G$e]"));
        assert_eq!(own(Some(&own(None))), own(None));
    }

    #[cfg(windows)]
    #[test]
    fn the_bash_of_git_finds_the_file_it_is_told_of() {
        let home = |name: &str| Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/{name}-{}", std::process::id()));
        let given = spec(&[r"C:\Program Files\Git\bin\bash.exe", "--login", "-i"]);
        let (good, bad) = (home("shells of git"), home("shells $(calc)"));
        assert!(marked(&given, &good).is_err() && !good.exists(), "what was taken away is back");
        std::fs::create_dir_all(&good).unwrap();
        std::fs::create_dir_all(&bad).unwrap();
        let told = marked(&given, &good).unwrap();
        assert_eq!(told.command[1..], ["--posix", "--login", "-i"]);
        let file = told.environment["ENV"].clone().unwrap();
        assert!(!file.contains('\\') && std::fs::read_to_string(&file).unwrap().contains("__ori_where"), "{file}");
        assert!(marked(&given, &bad).is_err());
        for home in [good, bad] {
            std::fs::remove_dir_all(home).unwrap();
        }
    }

    #[test]
    fn only_the_bash_of_git_is_told_to_read_a_file() {
        assert!(is_of_git(r"C:\Program Files\Git\bin\bash.exe") && is_of_git("D:/git/usr/bin/bash.exe"));
        assert!(!is_of_git(r"C:\Windows\System32\bash.exe") && !is_of_git("bash.exe") && !is_of_git("bash"));
        assert!(BASH.contains(PROMPT));
    }

    #[cfg(unix)]
    mod run {
        use super::*;
        use ori_vt::Terminal;
        use ori_vt::grid::Size;
        use std::sync::mpsc::{Receiver, Sender, channel};
        use std::time::Duration;

        struct Home(std::path::PathBuf);

        impl Home {
            fn new(name: &str, files: &[(&str, &str)]) -> Self {
                let place = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/shells-{name}-{}", std::process::id()));
                std::fs::create_dir_all(place.join("a$(echo bad)`echo bad`\\e]0;bad\\a%n")).unwrap();
                files.iter().for_each(|(name, text)| std::fs::write(place.join(name), text).unwrap());
                Self(place.canonicalize().unwrap())
            }
        }

        impl Drop for Home {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        struct Out(Sender<Vec<u8>>);

        impl ori_pty::Sink for Out {
            fn output(&mut self, bytes: &[u8]) {
                let _ = self.0.send(bytes.to_vec());
            }

            fn exited(&mut self, _: u32) {}
        }

        /// Types lines at a shell's prompts, one after the other, and gives all it wrote.
        fn talk(home: &Home, command: &[&str], lines: &[&str]) -> Option<(Terminal, String)> {
            talk_as(home, spec(command), lines)
        }

        fn talk_as(home: &Home, mut spec: Spec, lines: &[&str]) -> Option<(Terminal, String)> {
            if !["/bin", "/usr/bin"].iter().any(|d| Path::new(d).join(&spec.command[0]).exists()) {
                eprintln!("there is no {} here", spec.command[0]);
                return None;
            }
            if is_of_macos(&spec.command[0], std::env::var("PATH").ok().as_deref()) {
                eprintln!("skipped: the bash of macOS reads nothing of ours");
                return None;
            }
            spec.environment.insert("HOME".into(), Some(home.0.to_string_lossy().into_owned()));
            spec.environment.insert("HISTFILE".into(), None);
            spec.directory = Some(home.0.clone());
            let spec = if spec.environment.contains_key("ORI_INSIDE") { spec } else { marked(&spec, &home.0.join("run")).unwrap() };
            let (sender, receiver): (_, Receiver<Vec<u8>>) = channel();
            let session = ori_pty::Session::spawn(&spec, ori_pty::Size { rows: 30, columns: 100, width: 0, height: 0 }, |_| Out(sender)).unwrap();
            let (mut terminal, mut all) = (Terminal::new(Size { rows: 30, columns: 100 }, 100), Vec::new());
            for (n, line) in std::iter::once(None).chain(lines.iter().map(Some)).enumerate() {
                if let Some(line) = line {
                    session.write(format!("{line}\r"));
                }
                // The next prompt is there once it has ended.
                while String::from_utf8_lossy(&all).matches("]133;B").count() < n + 1 {
                    let bytes = receiver.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| panic!("no prompt after {line:?}: {:?}", String::from_utf8_lossy(&all)));
                    terminal.advance(&bytes);
                    session.write(terminal.take_replies());
                    all.extend(bytes);
                }
            }
            // A shell that still ends would write its history into the folder while that is removed.
            session.write("\x04");
            while receiver.recv_timeout(Duration::from_secs(20)).is_ok() {}
            Some((terminal, String::from_utf8_lossy(&all).into_owned()))
        }

        fn commands(t: &Terminal) -> Vec<(String, i32)> {
            let mut all: Vec<_> = crate::marks::ran(t, t.grid().numbers().end).filter_map(|r| Some((r.text(t.grid(), crate::marks::What::Command)?, r.exit?))).collect();
            all.reverse();
            all
        }

        /// As WSL starts it: a login shell that is told nothing, and whose environment has more.
        #[test]
        fn bash_marks_its_prompts_when_only_its_environment_says_so() {
            let rcs = [
                "PS1='$ '\n",
                "PS1='$ '\nPROMPT_COMMAND=\"${PROMPT_COMMAND:+$PROMPT_COMMAND; }hook\"\nhook() { printf '<own>'; }\n",
                "PS1='$ '\nhook() { printf '<own>'; }\nPROMPT_COMMAND=(\"${PROMPT_COMMAND[@]}\" hook)\n",
            ];
            for (n, rc) in rcs.iter().enumerate() {
                let home = Home::new(&format!("inside-{n}"), &[(".bash_profile", rc)]);
                let mut spec = spec(&["bash", "-l"]);
                spec.environment.insert("WSLENV".into(), Some("MINE/p".into()));
                // Cargo hands on to a test what the build was given, and the shell counts ours.
                spec.environment.insert("ORI_NAME".into(), None);
                within_wsl(&mut spec);
                assert_eq!(spec.environment["WSLENV"].as_deref(), Some("MINE/p:PROMPT_COMMAND/u:ORI_INSIDE/u"));
                let lines = ["false", "cd a*", "env | grep -c -e ^ORI_ -e ^PROMPT_COMMAND", "bash -ic 'echo in it' 2>&1 | grep -v ioctl"];
                let Some((t, all)) = talk_as(&home, spec, &lines) else { return };
                assert_eq!(commands(&t).iter().map(|r| r.1).collect::<Vec<_>>(), [1, 0, 1, 0], "{all:?}");
                assert_eq!((all.matches("133;A").count(), all.matches("133;C").count()), (5, 4), "{all:?}");
                assert_eq!(all.matches("<own>").count(), if n == 0 { 0 } else { 5 }, "{all:?}");
                // Where it is comes with each prompt, and nothing of a folder's name is run or obeyed.
                let place = format!("\x1b]7;file://localhost{}\x07", home.0.display());
                assert_eq!(all.matches(&place).count(), 2, "{all:?}");
                assert!(all.contains("bad\\a%25n\x07") && !all.contains("command not found"), "{all:?}");
            }
        }

        const LINES: [&str; 5] = ["false", " echo secret", "echo H=$HISTCONTROL=$(hook)=$ENV$ZDOTDIR=", "cd a*", "echo in it"];

        fn check(talked: Option<(Terminal, String)>, hooks: usize) {
            let Some((t, all)) = talked else { return };
            let ran = commands(&t);
            assert_eq!(ran.iter().map(|r| r.1).collect::<Vec<_>>(), [1, 0, 0, 0, 0], "{all:?}");
            assert_eq!((ran[0].0.as_str(), ran[4].0.as_str()), ("false", "echo in it"));
            assert!(all.contains("H=ignoreboth=kept=="), "{all:?}");
            // Once for each prompt, and what was theirs still runs.
            assert_eq!((all.matches("133;A").count(), all.matches("133;C").count(), all.matches("<own>").count()), (6, 5, hooks), "{all:?}");
            assert!(!all.contains("\x1b]0;"), "the name of a folder is no sequence: {all:?}");
        }

        #[test]
        fn bash_reads_its_own_files_and_keeps_what_they_set() {
            let rc = "HISTCONTROL=ignoreboth\nhook() { echo kept; }\nPROMPT_COMMAND='printf \"<own>\";'\nPS1='\\w \\$ '\n";
            let home = Home::new("bash", &[(".bashrc", rc), (".bash_profile", ". ~/.bashrc; login=yes")]);
            check(talk(&home, &["bash"], &LINES), 6);
            check(talk(&home, &["bash", "-l"], &LINES), 6);
            if let Some((t, all)) = talk(&home, &["bash", "-l"], &["echo $login $(shopt -q login_shell && echo so) $(shopt -qo posix || echo usual) $HISTFILE"]) {
                assert!(all.contains("yes so usual") && all.contains(".bash_history"), "{all:?}");
                assert_eq!(commands(&t).len(), 1);
            }
        }

        #[test]
        fn no_shell_runs_what_the_place_of_our_lines_looks_like() {
            let home = Home::new("names", &[]);
            for name in ["$(echo bad)", "`echo bad`", "$HOME"] {
                let refused = marked(&spec(&["/opt/new/bash", "-l"]), &home.0.join(name)).unwrap_err().to_string();
                assert!(refused.contains("which bash would run"), "{name}: {refused}");
            }
        }

        #[test]
        fn a_prompt_that_is_made_anew_each_time_is_marked_each_time() {
            let home = Home::new("anew", &[(".bashrc", "HISTCONTROL=ignoreboth\nhook() { echo kept; }\nmake() { printf '<own>'; PS1=\"$? \\w> \"; }\nPROMPT_COMMAND=(make)\n")]);
            check(talk(&home, &["bash"], &LINES), 6);
        }

        #[test]
        fn small_shells_tell_how_a_command_ended_and_keep_what_their_file_sets() {
            for shell in ["sh", "dash", "ash", "ksh", "mksh"] {
                let home = Home::new(&format!("small-{shell}"), &[("own", "mine=yes\nPS1='own> '\n")]);
                let mut spec = spec(&[shell]);
                spec.environment.insert("ENV".into(), Some("$HOME/own".into()));
                let Some((_, all)) = talk_as(&home, spec, &["false", "echo =$mine=$ENV="]) else { continue };
                assert_eq!((all.matches("133;D;1;").count(), all.matches("133;D;0;").count()), (1, 2), "{shell}: {all:?}");
                assert!(all.contains("own> ") && all.contains("=yes=$HOME/own=") && !all.contains("\\["), "{shell}: {all:?}");
            }
        }

        #[test]
        fn small_shells_that_log_in_or_run_something_are_left_as_they_are() {
            let nowhere = Path::new("/nowhere/at/all");
            for command in [["sh", "-l"].as_slice(), &["dash", "-c", "true"], &["ksh", "a file"]] {
                assert_eq!(marked(&spec(command), nowhere).unwrap(), spec(command));
            }
        }

        #[test]
        fn zsh_reads_its_own_files_and_keeps_what_they_set() {
            let rc = "HISTCONTROL=ignoreboth\nhook() { echo kept }\nmine() { print -n '<own>'; PS1='%~ %# ' }\nprecmd_functions+=(mine)\nzle-line-init() { print -n '\\e]99;<init>\\a' }\nzle -N zle-line-init\nunsetopt prompt_sp\n";
            let home = Home::new("zsh", &[(".zshrc", rc), (".zshenv", "seen=yes\n")]);
            check(talk(&home, &["zsh"], &LINES), 6);
            check(talk(&home, &["zsh", "-l"], &LINES), 6);
            if let Some((_, all)) = talk(&home, &["zsh"], &["echo \"=$seen=\"", "true"]) {
                assert!(all.contains("=yes="), "{all:?}");
                // The widget that marked the first prompt is theirs again.
                assert!(all.matches("<init>").count() >= 2, "{all:?}");
            }
        }
    }
}
