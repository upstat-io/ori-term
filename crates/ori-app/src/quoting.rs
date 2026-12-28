//! Names and commands written so that the shell of a pane reads each word as it is, and runs
//! nothing that is in one. Each shell has quotes of its own, and what keeps a word together in one
//! ends it in another.

use ori_vt::unseen::is_unseen;
use std::path::Path;

/// Who reads what is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    /// What all of Unix have in common, and no more.
    Posix,
    /// Those that also know characters by their numbers, as in `$'\012'`.
    Ansi,
    Csh,
    Fish,
    Nu,
    Power,
    Cmd,
    /// Any of Unix, or a program that is no shell: one on another machine is known to nobody here.
    Other,
    OtherOfWindows,
    /// A Linux inside Windows, whose shell is not known. Files have other names there.
    Inside,
}

/// What is no quote for a person, and one for PowerShell.
const CURLY: [char; 4] = ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'];
const CURLY_DOUBLE: [char; 3] = ['\u{201c}', '\u{201d}', '\u{201e}'];

impl Shell {
    /// By the name of a program, or the path that it was started by.
    pub fn named(program: &str) -> Self {
        let name = program.rsplit(['/', '\\']).next().unwrap_or(program).trim_start_matches('-').to_lowercase();
        match name.strip_suffix(".exe").unwrap_or(&name) {
            "sh" | "dash" => Self::Posix,
            "bash" | "zsh" | "ksh" | "ksh93" | "mksh" | "ash" => Self::Ansi,
            "csh" | "tcsh" => Self::Csh,
            "fish" => Self::Fish,
            "nu" => Self::Nu,
            "pwsh" | "powershell" => Self::Power,
            "cmd" => Self::Cmd,
            "wsl" | "ubuntu" | "debian" if cfg!(windows) => Self::Inside,
            _ if cfg!(windows) => Self::OtherOfWindows,
            _ => Self::Other,
        }
    }

    /// By what a pane was started with. Without a command it is the person's own.
    pub fn of(command: &[String]) -> Self {
        command.first().map_or_else(|| Self::named(&ori_pty::shell().to_string_lossy()), |program| Self::named(program))
    }

    /// Whether these keep their meaning and stay one word without quotes. The bash of Git, which may
    /// be any other of Windows, drops a backslash that has none.
    fn is_plain(self, text: &str) -> bool {
        let known = |c: char| c.is_alphanumeric() || "_-./:+".contains(c) || c == '\\' && matches!(self, Self::Power | Self::Cmd);
        // PowerShell makes two words of an option with one of these in it.
        let parted = matches!(self, Self::Power | Self::OtherOfWindows) && text.starts_with('-') && text.contains(['.', ':']);
        !text.is_empty() && !parted && text.chars().all(known) && !has_odd(text)
    }

    /// One word that this shell reads as just these bytes. Nothing if there is no form that is sure
    /// to be read so: it must not be typed then.
    pub fn word(self, bytes: &[u8]) -> Option<String> {
        let text = std::str::from_utf8(bytes).ok();
        if let Some(text) = text.filter(|t| self.is_plain(t)) {
            return Some(text.into());
        }
        // Typed as they are, some of these are keys for a shell, and a line break is Enter. With
        // others the name on the screen is not the one that the shell reads.
        let shown = text.filter(|t| !has_odd(t));
        match self {
            Self::Posix => Some(single(shown?, r"'\''")),
            Self::Ansi => Some(shown.map_or_else(|| numbered(bytes), |text| single(text, r"'\''"))),
            // It looks for older commands inside quotes too.
            Self::Csh => shown.filter(|t| !t.contains('!')).map(|text| single(text, r"'\''")),
            Self::Fish => Some(fish(bytes)),
            Self::Nu if text?.contains('\'') || has_odd(text?) => Some(nu(text?)),
            Self::Nu => text.map(|text| format!("'{text}'")),
            Self::Power => shown.map(|text| {
                let twice = |c| std::iter::repeat_n(c, if c == '\'' || CURLY.contains(&c) { 2 } else { 1 });
                format!("'{}'", text.chars().flat_map(twice).collect::<String>())
            }),
            Self::Cmd => shown.filter(|t| !t.contains('"')).map(cmd),
            Self::Other | Self::Inside => {
                let text = shown?;
                // What ends these quotes in one shell or another, and a pair that is one in fish.
                if !text.contains('\'') && !text.contains(CURLY) && !text.contains(r"\\") && !text.ends_with('\\') {
                    return Some(format!("'{text}'"));
                }
                (!text.contains(['$', '`', '"', '\\', '!', '%']) && !text.contains(CURLY_DOUBLE)).then(|| format!("\"{text}\""))
            }
            Self::OtherOfWindows => shown.filter(|t| !t.contains(['$', '`', '"', '!', '%']) && !t.contains(CURLY_DOUBLE) && !t.ends_with('\\')).map(|text| format!("\"{text}\"")),
        }
    }

    /// The name of a file, as a word that no program takes for an option.
    pub fn name(self, path: &Path) -> Option<String> {
        #[cfg(unix)]
        let bytes = std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str());
        // One that is no text would be the name of another file.
        #[cfg(not(unix))]
        let bytes = path.to_str()?.as_bytes();
        if bytes.starts_with(b"-") { self.word(&[b"./", bytes].concat()) } else { self.word(bytes) }
    }

    /// A command as it is typed at a prompt, and whether anything in it had to be changed: what
    /// ends a line would run what stands before it, and what cannot be seen cannot be judged.
    /// Nothing if it cannot be written for this shell.
    pub fn line(self, words: &[String]) -> Option<(String, bool)> {
        let changed = words.iter().any(|w| has_odd(w));
        let blank = |w: &String| with_odd(w).map(|(c, odd)| if odd { ' ' } else { c }).collect::<String>();
        let whole = words.iter().map(blank).map(|w| match self {
            // No file has a quote in its name there, but what a program is told may.
            Self::Cmd if w.contains('"') => Some(cmd(&w)),
            _ => self.word(w.as_bytes()),
        });
        let line = whole.collect::<Option<Vec<_>>>()?.join(" ");
        // Else a word in quotes is only shown again.
        let runs = match self {
            Self::Power if line.starts_with('\'') => "& ",
            Self::Nu if line.starts_with(['\'', '"']) => "^",
            _ => "",
        };
        Some((format!("{runs}{line}"), changed))
    }
}

/// The shell that reads if any of these programs may, the names of a pane's first and of all below
/// it. A chain with a single end does not tell which it is: a shell may have started another one in a
/// window of its own, and still read here.
fn any_of(names: &[String]) -> Shell {
    let mut shells = names.iter().map(|name| Shell::named(name));
    let first = shells.next().unwrap_or(Shell::OtherOfWindows);
    if shells.all(|s| s == first) { first } else { Shell::OtherOfWindows }
}

/// Who reads what is typed for a program and those that it started, if that can be known.
pub fn reads(first: u32) -> Option<Shell> {
    if cfg!(windows) { Some(any_of(&ori_pty::family(first))) } else { in_front(first).map(|name| Shell::named(&name)) }
}

/// Each character, and whether nobody sees it or it turns the others around. Two of those join
/// letters of some scripts and the parts of some pictures, and stay behind one of these.
fn with_odd(text: &str) -> impl Iterator<Item = (char, bool)> {
    text.chars().scan(None, |before: &mut Option<char>, c| {
        let joins = matches!(c, '\u{200c}' | '\u{200d}') && before.is_some_and(|b| !b.is_ascii() && !is_unseen(b));
        *before = Some(c);
        Some((c, is_unseen(c) && !joins))
    })
}

fn has_odd(text: &str) -> bool {
    with_odd(text).any(|(_, odd)| odd)
}

/// Between quotes in which only their end means anything, with what stands for one inside.
fn single(text: &str, quote: &str) -> String {
    format!("'{}'", text.replace('\'', quote))
}

/// All but the plainest by their numbers. A shell that does not know this form reads another name,
/// and still runs nothing.
fn numbered(bytes: &[u8]) -> String {
    let mut word = String::from("$'");
    for part in bytes.utf8_chunks() {
        for (c, odd) in with_odd(part.valid()) {
            if !odd && (c.is_alphanumeric() || " _-./:+".contains(c)) { word.push(c) } else { c.to_string().bytes().for_each(|b| word += &format!("\\{b:03o}")) }
        }
        part.invalid().iter().for_each(|b| word += &format!("\\{b:03o}"));
    }
    word + "'"
}

/// It knows numbers only outside of quotes.
fn fish(bytes: &[u8]) -> String {
    let mut word = String::from("'");
    let number = |b: &u8| format!("'\\X{b:02x}'");
    for part in bytes.utf8_chunks() {
        for (c, odd) in with_odd(part.valid()) {
            match c {
                '\\' | '\'' => word.extend(['\\', c]),
                c if odd => word.extend(c.to_string().bytes().map(|b| number(&b))),
                c => word.push(c),
            }
        }
        word.extend(part.invalid().iter().map(number));
    }
    word + "'"
}

fn nu(text: &str) -> String {
    let one = |(c, odd): (char, bool)| match c {
        '\\' | '"' => format!("\\{c}"),
        c if odd => format!("\\u{{{:x}}}", c as u32),
        c => c.into(),
    };
    format!("\"{}\"", with_odd(text).map(one).collect::<String>())
}

/// It puts the value of a variable in the place of `%NAME%`, within quotes too, and that value may
/// have quotes of its own. A `^` before the sign, which means something only outside of quotes,
/// belongs to the name that it looks for, and no variable is called that.
fn cmd(text: &str) -> String {
    let parts = text.split('%').enumerate().map(|(n, part)| {
        // A program takes a quote behind a backslash for a part of the word.
        let body = part.trim_end_matches('\\');
        let end = &part[body.len()..];
        // What stands behind a colon would choose a piece of the value.
        let plain = body.is_empty() || Shell::Cmd.is_plain(body) && (n == 0 || !body.contains(':'));
        if plain { part.into() } else { format!("\"{}\"{end}", quotes_twice(body)) }
    });
    let word = parts.collect::<Vec<_>>().join("^%");
    if word.is_empty() { "\"\"".into() } else { word }
}

/// A quote inside quotes, and what stands right before it so that it stays what it is.
fn quotes_twice(text: &str) -> String {
    let (mut all, mut slashes) = (String::new(), 0);
    for c in text.chars() {
        if c == '"' {
            all.extend(std::iter::repeat_n('\\', slashes));
            all.push('"');
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        all.push(c);
    }
    all
}

/// The name of what has the terminal of this process now, which may be a shell in a shell. Unlike
/// its command line that is at hand even for one that is stuck.
#[cfg(target_os = "linux")]
pub fn in_front(first: u32) -> Option<String> {
    let of = |pid: &str, what: &str| std::fs::read(format!("/proc/{pid}/{what}")).ok();
    let state = of(&first.to_string(), "stat")?;
    // The name of the program comes before, and may have anything in it.
    let after = &state[state.iter().rposition(|b| *b == b')')? + 1..];
    let front = std::str::from_utf8(after).ok()?.split_whitespace().nth(5)?;
    // It is below zero without a terminal.
    front.parse::<u32>().ok().filter(|p| *p > 0)?;
    Some(String::from_utf8_lossy(&of(front, "comm")?).trim_end().into())
}

#[cfg(target_os = "macos")]
pub fn in_front(first: u32) -> Option<String> {
    let of = |pid: u32| {
        // SAFETY: plain numbers and bytes, for which zeros are valid.
        let mut all: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: the system writes at most `size` bytes, and says how many it did.
        let wrote = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDTBSDINFO, 0, (&raw mut all).cast(), size) };
        (wrote == size).then_some(all)
    };
    let front = of(of(first)?.e_tpgid).filter(|f| f.pbi_pid > 0)?;
    let name: Vec<u8> = front.pbi_comm.iter().map(|c| *c as u8).take_while(|b| *b != 0).collect();
    Some(String::from_utf8_lossy(&name).into_owned())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn in_front(_: u32) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Sender, channel};
    use std::time::Duration;

    struct Out(Sender<()>, ori_pty::Writer);

    impl ori_pty::Sink for Out {
        /// A console of Windows begins with asking where the cursor is and what this is, and waits.
        fn output(&mut self, bytes: &[u8]) {
            for (asked, answer) in [(&b"\x1b[6n"[..], &b"\x1b[1;1R"[..]), (b"\x1b[c", b"\x1b[?62c")] {
                if cfg!(windows) && bytes.windows(asked.len()).any(|w| w == asked) {
                    self.1.answer(answer.to_vec());
                }
            }
        }

        fn exited(&mut self, _: u32) {
            let _ = self.0.send(());
        }
    }

    const ALL: [Shell; 10] = [Shell::Posix, Shell::Ansi, Shell::Csh, Shell::Fish, Shell::Nu, Shell::Power, Shell::Cmd, Shell::Other, Shell::OtherOfWindows, Shell::Inside];

    fn word(shell: Shell, text: &str) -> Option<String> {
        shell.word(text.as_bytes())
    }

    fn line(shell: Shell, words: &[&str]) -> Option<(String, bool)> {
        shell.line(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_shell_is_known_by_its_name_however_it_was_started() {
        for (name, shell) in [("/bin/sh", Shell::Posix), ("-zsh", Shell::Ansi), ("/usr/bin/fish", Shell::Fish), ("nu", Shell::Nu), (r"C:\Windows\System32\cmd.EXE", Shell::Cmd), ("PowerShell.exe", Shell::Power), ("tcsh", Shell::Csh)] {
            assert_eq!(Shell::named(name), shell, "{name}");
        }
        let other = if cfg!(windows) { Shell::OtherOfWindows } else { Shell::Other };
        assert_eq!((Shell::named("vim"), Shell::named("")), (other, other));
    }

    #[test]
    fn where_several_shells_may_read_the_form_is_one_for_all() {
        let of = |names: &[&str]| any_of(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(of(&["cmd"]), Shell::Cmd);
        assert_eq!(of(&["powershell", "pwsh"]), Shell::Power);
        // Git starts its bash by another one.
        assert_eq!(of(&["bash", "bash"]), Shell::Ansi);
        for several in [&["powershell", "cmd", "powershell"][..], &["bash", "bash", "cmd"], &["cmd", "powershell"], &["cmd", "vim", "cmd"], &[]] {
            assert_eq!(of(several), Shell::OtherOfWindows, "{several:?}");
        }
    }

    #[test]
    fn what_needs_no_quotes_has_none_and_nothing_at_all_is_a_word_too() {
        for shell in ALL {
            assert_eq!(word(shell, "/home/a/b-1.txt").as_deref(), Some("/home/a/b-1.txt"), "{shell:?}");
            assert_eq!(word(shell, "/日本").as_deref(), Some("/日本"), "{shell:?}");
            assert!(["''", "\"\""].contains(&word(shell, "").unwrap().as_str()), "{shell:?}");
        }
        for shell in [Shell::Power, Shell::Cmd] {
            assert_eq!(word(shell, r"C:\a\b.txt").as_deref(), Some(r"C:\a\b.txt"));
        }
        assert_eq!(word(Shell::OtherOfWindows, r"C:\a\b.txt").as_deref(), Some("\"C:\\a\\b.txt\""));
    }

    #[test]
    fn each_shell_has_its_own_form() {
        for (shell, text, wanted) in [
            (Shell::Posix, "/it's", Some(r"'/it'\''s'")),
            (Shell::Posix, "/a\nid\n", None),
            (Shell::Ansi, "/$(id)`id`", Some("'/$(id)`id`'")),
            (Shell::Ansi, "/a\nid\n", Some(r"$'/a\012id\012'")),
            (Shell::Ansi, "/a\x1b[201~'\\!", Some(r"$'/a\033\133201\176\047\134\041'")),
            (Shell::Csh, "/a!b", None),
            (Shell::Fish, r"/it's \ a\", Some(r"'/it\'s \\ a\\'")),
            (Shell::Fish, "/a\nb", Some(r"'/a'\X0a'b'")),
            (Shell::Nu, "/a b$x", Some("'/a b$x'")),
            (Shell::Nu, "/it's \\ \"b\"\n", Some(r#""/it's \\ \"b\"\u{a}""#)),
            (Shell::Power, "C:\\it's \u{2019} $x", Some("'C:\\it''s \u{2019}\u{2019} $x'")),
            (Shell::Power, "-a.b", Some("'-a.b'")),
            (Shell::OtherOfWindows, "-a.b", Some("\"-a.b\"")),
            (Shell::Power, "a\nb", None),
            (Shell::Cmd, r"C:\a&b", Some("\"C:\\a&b\"")),
            (Shell::Cmd, r"C:\a b\", Some("\"C:\\a b\"\\")),
            (Shell::Cmd, r"C:\%PATH%", Some(r"C:\^%PATH^%")),
            (Shell::Cmd, r"C:\a b\%PATH% c", Some("\"C:\\a b\"\\^%PATH^%\" c\"")),
            (Shell::Cmd, "%PATH:~0,3%", Some("^%\"PATH:~0,3\"^%")),
            (Shell::Cmd, "a\"b", None),
            (Shell::Other, "/a b$x;", Some("'/a b$x;'")),
            (Shell::Other, "/it's a", Some("\"/it's a\"")),
            (Shell::Other, "/it's $x", None),
            (Shell::Other, "/a \u{2019}b", Some("\"/a \u{2019}b\"")),
            (Shell::Other, r"/a b\", None),
            (Shell::Other, "/a\nb", None),
            (Shell::OtherOfWindows, r"C:\a b&c", Some("\"C:\\a b&c\"")),
            (Shell::OtherOfWindows, r"C:\%a%", None),
            (Shell::OtherOfWindows, r"C:\$x", None),
        ] {
            assert_eq!(word(shell, text).as_deref(), wanted, "{shell:?} {text:?}");
        }
        assert_eq!(Shell::Ansi.word(b"/a\xff").as_deref(), Some(r"$'/a\377'"));
        assert_eq!(Shell::Fish.word(b"/a\xff").as_deref(), Some(r"'/a'\Xff''"));
        for shell in [Shell::Posix, Shell::Csh, Shell::Nu, Shell::Power, Shell::Cmd, Shell::Other, Shell::OtherOfWindows, Shell::Inside] {
            assert_eq!(shell.word(b"/a\xff"), None, "{shell:?}");
        }
    }

    #[test]
    fn nothing_that_is_typed_is_a_key_or_ends_a_line() {
        for shell in ALL {
            for c in (0..0xa0).filter_map(char::from_u32).filter(|c| c.is_control()) {
                assert!(word(shell, &format!("/a{c}b")).is_none_or(|w| !w.contains(char::is_control)), "{shell:?} {c:?}");
            }
        }
    }

    #[test]
    fn what_nobody_sees_is_shown_by_its_number_or_not_typed() {
        for hidden in ["/cod\u{202e}fdp.exe", "/a\u{200b}b", "/a\u{3164}b", "/a\u{200d}b", "/a\u{ad}b"] {
            for shell in ALL {
                let word = word(shell, hidden);
                assert_eq!(word.is_some(), matches!(shell, Shell::Ansi | Shell::Fish | Shell::Nu), "{shell:?} {hidden:?}");
                assert!(word.is_none_or(|w| w.is_ascii()), "{shell:?} {hidden:?}");
            }
        }
        assert_eq!(word(Shell::Ansi, "/a\u{202e}b").as_deref(), Some(r"$'/a\342\200\256b'"));
        assert_eq!(line(Shell::Ansi, &["a\u{202e}b"]), Some(("'a b'".into(), true)));
        // A family is one picture of several, and Persian words have such joints.
        for whole in ["/\u{1f468}\u{200d}\u{1f467}.png", "/می\u{200c}خواهم"] {
            for shell in ALL {
                assert!(word(shell, whole).unwrap().contains(whole), "{shell:?} {whole:?}");
            }
        }
    }

    #[test]
    fn the_name_of_a_file_is_no_option() {
        assert_eq!(Shell::Ansi.name(Path::new("-rf")).as_deref(), Some("./-rf"));
        assert_eq!(Shell::Ansi.name(Path::new("-r f")).as_deref(), Some("'./-r f'"));
        assert_eq!(word(Shell::Ansi, "-d").as_deref(), Some("-d"), "a command may have one");
        assert_eq!(word(Shell::Ansi, "~").as_deref(), Some("'~'"));
    }

    #[test]
    fn a_command_that_is_typed_never_runs_by_itself_and_means_the_same_in_each_shell() {
        let whole = |shell, words: &[&str]| line(shell, words).unwrap();
        assert_eq!(whole(Shell::Ansi, &["vim", "-d", "/srv/a.txt"]), ("vim -d /srv/a.txt".into(), false));
        assert_eq!(whole(Shell::Ansi, &["sh", "-c", "echo 'a'; ls", ""]), (r"sh -c 'echo '\''a'\''; ls' ''".into(), false));
        assert_eq!(whole(Shell::Fish, &["e", r"it's \ $x"]), (r"e 'it\'s \\ $x'".into(), false));
        assert_eq!(whole(Shell::Nu, &["/my things/e", "it's"]), ("^'/my things/e' \"it's\"".into(), false));
        assert_eq!(whole(Shell::Power, &[r"C:\My Tools\e.exe", "it's", "$x"]), (r"& 'C:\My Tools\e.exe' 'it''s' '$x'".into(), false));
        assert_eq!(whole(Shell::Cmd, &[r"C:\e.exe", r#"a "b" & c"#]), (r#"C:\e.exe "a ""b"" & c""#.into(), false));
        for shell in ALL {
            let (line, changed) = whole(shell, &["sh", "-c", "echo one\necho two\r\x1b[201~\u{85}rm x\x03"]);
            assert!(changed && !line.contains(char::is_control), "{shell:?}: {line:?}");
        }
        assert_eq!(line(Shell::Other, &["e", "it's $x"]), None);
    }

    /// The same with those of Windows, of which each has a system.
    #[cfg(windows)]
    #[test]
    fn the_shells_of_windows_read_each_name_back_and_run_nothing_of_it() {
        use std::process::Command;
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/quoting-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let folder = std::path::absolute(&folder).unwrap();
        // Keeps what it was given, and what it found where a variable stood.
        let says = "Add-Type -OutputType ConsoleApplication -OutputAssembly says.exe -TypeDefinition 'public class P { public static void Main(string[] a) { foreach (var s in a) System.IO.File.AppendAllText(\"back\", s + \"\\0\"); } }'";
        assert!(Command::new("powershell").args(["-NoProfile", "-Command", says]).current_dir(&folder).status().unwrap().success());
        let hostile = [
            r"C:\a b", r"C:\a b\", "a & echo x>ran", "a&echo x>ran&", "a|echo x>ran", "a>ran", "%WHAT%", r"C:\%WHAT%\b", "a b%WHAT% c %WHAT", "100% %", "%WHAT:~0,3%", "%WHAT:a=b%", "%CMDCMDLINE%", "^a^^b ^", "!WHAT! !", "(a) (b", "a,b;c=d",
            "'; echo x>ran; '", "it's", "$(echo x>ran)", "$env:WHAT `n", "\u{2019}; echo x>ran; \u{2018}", "\u{201d}; echo x>ran; \u{201c}", "@a #b", "-a.b:c", "日本 é", r"\\server\a b\\c",
        ];
        for (shell, program) in [(Shell::Cmd, "cmd"), (Shell::Power, "powershell"), (Shell::OtherOfWindows, "cmd"), (Shell::OtherOfWindows, "powershell")] {
            // The old PowerShell hands a backslash at the end on so that a program takes it for a
            // part of the quote behind it, however the word was written.
            let hostile = hostile.iter().filter(|name| program == "cmd" || !name.ends_with('\\'));
            let words: Vec<_> = hostile.clone().filter_map(|name| Some((*name, word(shell, name)?))).collect();
            assert!(shell == Shell::OtherOfWindows || words.len() == hostile.count());
            let command: &[&str] = if program == "cmd" { &["cmd", "/d"] } else { &["powershell", "-NoProfile"] };
            let environment = [("WHAT".to_string(), Some("\" & echo x>ran & \"".to_string()))];
            let spec = ori_pty::Spec { command: command.iter().map(|c| c.to_string()).collect(), environment: environment.into(), directory: Some(folder.clone()), ..Default::default() };
            let (sender, ended) = channel();
            let session = ori_pty::Session::spawn(&spec, ori_pty::Size { rows: 30, columns: 200, width: 0, height: 0 }, |w| Out(sender, w)).unwrap();
            for (_, word) in &words {
                session.write(format!(".\\says.exe {word}\r"));
            }
            session.write("exit\r");
            ended.recv_timeout(Duration::from_secs(120)).unwrap();
            let back = std::fs::read_to_string(folder.join("back")).unwrap();
            assert_eq!(back.split_terminator('\0').collect::<Vec<_>>(), words.iter().map(|w| w.0).collect::<Vec<_>>(), "{shell:?} in {program}");
            assert!(!folder.join("ran").exists(), "{shell:?} in {program}");
            std::fs::remove_file(folder.join("back")).unwrap();
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// The shells that are here read each name back as it is, at a prompt as a person has it, and
    /// run nothing of what is in it.
    #[cfg(unix)]
    mod read {
        use super::*;
        use std::path::PathBuf;

        struct Folder(PathBuf);

        impl Folder {
            fn new(name: &str) -> Self {
                let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/quoting-{name}-{}", std::process::id()));
                std::fs::create_dir_all(&path).unwrap();
                Self(path.canonicalize().unwrap())
            }
        }

        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        /// Whatever ran would leave a file behind.
        const HOSTILE: [&[u8]; 24] = [
            b"/a b",
            b"/it's",
            b"/$(touch ran)",
            b"/`touch ran`",
            b"/$HOME ${HOME}",
            b"/a;touch ran;b",
            b"/a&touch ran&",
            b"/a|touch ran",
            b"/a>ran",
            b"/'; touch ran; '",
            b"/\"; touch ran; \"",
            b"/\\'; touch ran; \\'",
            b"/\\\"; touch ran #",
            b"/a!!b !touch !$",
            b"/it's !! a",
            b"/%HOME% %s%n",
            "/\u{2019}; touch ran; \u{2018}".as_bytes(),
            "/\u{201d}; touch ran; \u{201c}".as_bytes(),
            b"/a\\\\b\\",
            b"/*?[a]{b,c}~",
            b"-rf",
            b"/a\ntouch ran\n",
            b"/a\rtouch ran\r\x03\x04",
            b"/\xff\x1b[201~'!! \xc2\x85\t\x7f",
        ];

        /// Types a command with all these words at the prompt of a shell, and gives those that
        /// came through.
        fn read_back(home: &Path, command: &[&str], words: &[String]) -> Vec<Vec<u8>> {
            let environment = [("HOME", home.to_str().unwrap()), ("ENV", ""), ("ZDOTDIR", home.to_str().unwrap()), ("HISTFILE", "")].map(|(n, v)| (n.to_string(), Some(v.to_string())));
            let spec = ori_pty::Spec { command: command.iter().map(|c| c.to_string()).collect(), environment: environment.into(), directory: Some(home.into()), ..Default::default() };
            let (sender, ended) = channel();
            let session = ori_pty::Session::spawn(&spec, ori_pty::Size { rows: 30, columns: 200, width: 0, height: 0 }, |w| Out(sender, w)).unwrap();
            session.write("true an older command\r");
            // One after the other, as a person gives them: a Mac keeps no more than 1024 bytes of
            // what is typed while the shell is busy, and drops the rest.
            let begun = std::time::Instant::now();
            for (before, word) in words.iter().enumerate() {
                session.write(format!("/usr/bin/printf '%s\\0' {word} >>back\r"));
                while std::fs::read(home.join("back")).unwrap_or_default().iter().filter(|b| **b == 0).count() <= before {
                    assert!(begun.elapsed() < Duration::from_secs(60), "{command:?} reads no more at {word}");
                    std::thread::yield_now();
                }
            }
            session.write("exit\r");
            ended.recv_timeout(Duration::from_secs(60)).unwrap();
            let back = std::fs::read(home.join("back")).unwrap_or_default();
            back.strip_suffix(b"\0").unwrap_or(&back).split(|b| *b == 0).map(<[u8]>::to_vec).collect()
        }

        #[test]
        fn shells_read_each_name_back_and_run_nothing_of_it() {
            // With each what there must be a form for, and those that are other shells for us.
            for (at, (command, shell)) in [
                (&["bash", "--norc", "-i"][..], Shell::Ansi),
                (&["bash", "--norc", "-i"], Shell::Posix),
                (&["bash", "--norc", "-i"], Shell::Other),
                (&["zsh", "-f", "-i"], Shell::Ansi),
                (&["zsh", "-f", "-i"], Shell::Other),
                (&["sh", "-i"], Shell::Posix),
                (&["dash", "-i"], Shell::Posix),
                (&["dash", "-i"], Shell::Other),
                (&["ksh", "-i"], Shell::Ansi),
                (&["mksh", "-i"], Shell::Ansi),
                (&["fish", "--no-config", "-i"], Shell::Fish),
                (&["fish", "--no-config", "-i"], Shell::Other),
                (&["tcsh", "-f", "-i"], Shell::Csh),
            ]
            .into_iter()
            .enumerate()
            {
                if !["/bin", "/usr/bin"].iter().any(|d| Path::new(d).join(command[0]).exists()) {
                    eprintln!("there is no {} here", command[0]);
                    continue;
                }
                let home = Folder::new(&format!("{}-{at}", command[0]));
                let (names, words): (Vec<_>, Vec<_>) = HOSTILE.iter().filter_map(|name| Some((name.to_vec(), shell.word(name)?))).unzip();
                assert!(shell != Shell::Ansi && shell != Shell::Fish || names.len() == HOSTILE.len(), "{shell:?}");
                let back = read_back(&home.0, command, &words);
                assert_eq!(back.len(), names.len(), "{command:?} {shell:?}: {:?}", back.iter().map(|b| String::from_utf8_lossy(b)).collect::<Vec<_>>());
                for (name, back) in names.iter().zip(&back) {
                    assert_eq!(String::from_utf8_lossy(back), String::from_utf8_lossy(name), "{command:?} {shell:?}");
                    assert_eq!(back, name);
                }
                assert!(!home.0.join("ran").exists(), "{command:?} {shell:?}");
            }
        }

        #[test]
        fn the_shell_in_a_shell_is_the_one_in_front() {
            let home = Folder::new("front");
            let spec = ori_pty::Spec { command: ["bash", "--norc", "-i"].map(String::from).into(), directory: Some(home.0.clone()), ..Default::default() };
            let (sender, ended) = channel();
            let session = ori_pty::Session::spawn(&spec, ori_pty::Size { rows: 30, columns: 80, width: 0, height: 0 }, |w| Out(sender, w)).unwrap();
            let first = session.pid().unwrap();
            let until = |name: &str| {
                let begun = std::time::Instant::now();
                loop {
                    let front = in_front(first);
                    if front.as_deref() == Some(name) {
                        break;
                    }
                    assert!(begun.elapsed() < Duration::from_secs(60), "{name} never came to the front, where {front:?} is");
                    std::thread::yield_now();
                }
            };
            until("bash");
            session.write("cat\r");
            until("cat");
            session.write("\x04");
            until("bash");
            // The sh of a Mac only starts another shell in its place, and has the name of that one.
            let (inner, name) = if cfg!(target_os = "macos") { ("zsh -f\r", "zsh") } else { ("sh\r", "sh") };
            session.write(inner);
            until(name);
            session.write("exit\r");
            // What is typed before the inner one has ended may be lost with it.
            until("bash");
            session.write("exit\r");
            ended.recv_timeout(Duration::from_secs(60)).unwrap();
        }
    }
}
