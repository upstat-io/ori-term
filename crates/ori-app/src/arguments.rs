//! What the program can be started with. The table is the only place that knows the words:
//! they are read by it, and `--help` prints it.
//!
//! On Windows the small program beside the app is built from this file as well, as it has to
//! know whether a shell waits for an answer. So it uses nothing but the standard library.

use std::path::PathBuf;

/// What was asked for.
#[derive(Debug, PartialEq)]
pub enum Asked {
    Window(Box<Start>),
    /// `do` and what follows, for one that runs.
    Do(Vec<String>),
    /// `mcp` and what follows.
    Mcp(Vec<String>),
    Help,
    Version,
    /// Why it cannot be done.
    Wrong(String),
}

/// How a window begins.
#[derive(Debug, Default, PartialEq)]
pub struct Start {
    pub control: bool,
    pub settings: Option<PathBuf>,
    pub workspace: Option<String>,
    pub directory: Option<PathBuf>,
    pub dropdown: bool,
    pub hidden: bool,
    pub new_window: bool,
    pub command: Vec<String>,
}

enum Then {
    /// Goes on with the next word.
    Set(fn(&mut Start)),
    /// Takes the next word, which the help calls by this name.
    Take(&'static str, fn(&mut Start, String)),
    /// Takes all that is left, which has to be something.
    Rest(&'static str, fn(&mut Start, Vec<String>)),
    /// Is all there is to do.
    Answer(fn() -> Asked),
}

struct Word {
    names: &'static [&'static str],
    then: Then,
    help: &'static str,
}

const WORDS: &[Word] = &[
    // MATE puts `-x` before a command, whatever terminal was chosen there.
    Word { names: &["-e", "-x", "--"], then: Then::Rest("command", |s, all| s.command = all), help: "Run a program, not the shell. Everything after goes to that program." },
    Word { names: &["-d", "--directory", "--working-directory"], then: Then::Take("folder", |s, v| s.directory = Some(v.into())), help: "Start the shell in this folder instead of the current one" },
    Word { names: &["--workspace"], then: Then::Take("name", |s, v| s.workspace = Some(v)), help: "Open this saved workspace instead of the windows from last time" },
    Word { names: &["--new-window"], then: Then::Set(|s| s.new_window = true), help: "Open a new window this time instead of a tab if the app is running" },
    Word { names: &["--dropdown"], then: Then::Set(|s| s.dropdown = true), help: "Show or hide the quick terminal, starting the app if needed" },
    Word { names: &["--hidden"], then: Then::Set(|s| s.hidden = true), help: "Start in the background; use only with --dropdown, such as at login" },
    Word { names: &["--settings"], then: Then::Take("file", |s, v| s.settings = Some(v.into())), help: "Read from this settings file instead of the default" },
    Word { names: &["--control"], then: Then::Set(|s| s.control = true), help: "Give your programs full access, even typing, until this app quits" },
    Word { names: &["-h", "--help"], then: Then::Answer(|| Asked::Help), help: "Show this list of options" },
    Word { names: &["-V", "--version"], then: Then::Answer(|| Asked::Version), help: "Show the version number" },
];

const OTHERS: &[(&str, &str)] = &[
    ("do <command> [name=text] [name:=json]", "Run an action in the open app. List IDs with ori-term do app.commands."),
    ("mcp [--allow <reading|arranging|everything>]", "Let an AI use the open app over MCP. Read-only without --allow."),
];

/// Reads the words after the program's own name.
pub fn read(words: &[String]) -> Asked {
    let mut start = Start::default();
    let mut rest = words;
    while let Some((word, more)) = rest.split_first() {
        // Programs that drive a window go by its settings, never by a new one.
        match word.as_str() {
            "do" if !start.control => return Asked::Do(more.to_vec()),
            "mcp" if !start.control => return Asked::Mcp(more.to_vec()),
            _ => {}
        }
        // `--directory=folder` is the same as `--directory folder`.
        let (name, joined) = match word.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (word.as_str(), None),
        };
        let Some(known) = WORDS.iter().find(|w| w.names.contains(&name)) else {
            return Asked::Wrong(format!("{word} is not recognized. Check the spelling or remove it."));
        };
        rest = more;
        match (&known.then, joined) {
            (Then::Take(_, take), Some(value)) => take(&mut start, value),
            (_, Some(_)) => return Asked::Wrong(format!("{name} does not take a value. Remove the equals sign and its value.")),
            (Then::Set(set), None) => set(&mut start),
            (Then::Answer(answer), None) => return answer(),
            (Then::Take(what, take), None) => {
                let Some((value, more)) = rest.split_first() else {
                    return Asked::Wrong(format!("No {what} was given after {name}. Add one after it."));
                };
                take(&mut start, value.clone());
                rest = more;
            }
            (Then::Rest(what, take), None) => {
                if rest.is_empty() {
                    return Asked::Wrong(format!("No {what} was given after {name}. Add one after it."));
                }
                take(&mut start, std::mem::take(&mut rest).to_vec());
            }
        }
    }
    if start.hidden && !start.dropdown {
        return Asked::Wrong("--hidden only works with --dropdown. Add --dropdown or remove --hidden.".into());
    }
    Asked::Window(Box::new(start))
}

/// What `--help` prints.
#[cfg_attr(not(test), allow(dead_code))]
pub fn help() -> String {
    let mut lines: Vec<(String, &str)> = WORDS.iter().map(|word| {
        let value = match word.then {
            Then::Take(what, _) => format!(" <{what}>"),
            Then::Rest(what, _) => format!(" <{what}> [arguments...]"),
            Then::Set(_) | Then::Answer(_) => String::new(),
        };
        (word.names.join(", ") + &value, word.help)
    }).collect();
    let options = lines.len();
    lines.extend(OTHERS.iter().map(|&(words, help)| (words.to_string(), help)));
    let mut text = String::from("Usage: ori-term [options]\n");
    for (n, (words, help)) in lines.iter().enumerate() {
        if n == options {
            text += "\nCommands:\n";
        }
        text += &format!("  {words}\n      {help}\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(line: &str) -> Asked {
        read(&line.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    fn window(start: Start) -> Asked {
        Asked::Window(Box::new(start))
    }

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn a_window_begins_as_it_was_asked_to() {
        assert_eq!(of(""), window(Start::default()));
        let asked = window(Start { control: true, settings: Some("a.toml".into()), command: words("vim -d --help"), ..Start::default() });
        assert_eq!(of("--control --settings a.toml -e vim -d --help"), asked, "what follows -e is the command's own");
        for line in ["-d /srv", "--directory /srv", "--directory=/srv", "--working-directory /srv"] {
            assert_eq!(of(line), window(Start { directory: Some("/srv".into()), ..Start::default() }), "{line}");
        }
        assert_eq!(of("--new-window -e top"), window(Start { new_window: true, command: words("top"), ..Start::default() }));
        assert_eq!(of("--dropdown --hidden"), of("--hidden --dropdown"));
        for word in ["--", "-x"] {
            assert_eq!(of(&format!("{word} top -x -d 2")), window(Start { command: words("top -x -d 2"), ..Start::default() }), "{word}");
        }
    }

    #[test]
    fn what_answers_opens_no_window() {
        assert_eq!((of("--help"), of("-h"), of("--version"), of("-V")), (Asked::Help, Asked::Help, Asked::Version, Asked::Version));
        assert_eq!(of("do tab.new --help"), Asked::Do(words("tab.new --help")));
        assert_eq!(of("--settings a.toml do app.state"), Asked::Do(words("app.state")));
        assert_eq!(of("mcp --allow reading"), Asked::Mcp(words("--allow reading")));
    }

    #[test]
    fn what_is_wrong_is_named() {
        for (line, named) in [("--nonsense", "--nonsense"), ("file.txt", "file.txt"), ("-e", "command"), ("--directory", "folder"), ("--settings", "file"), ("--hidden", "--dropdown"), ("--control=yes", "--control"), ("--control do x", "do")] {
            let Asked::Wrong(why) = of(line) else { panic!("{line} was taken") };
            assert!(why.contains(named), "{line}: {why}");
        }
    }

    #[test]
    fn the_help_names_every_word_once() {
        let help = help();
        for name in WORDS.iter().flat_map(|w| w.names) {
            assert_eq!(help.lines().filter(|l| l.starts_with("  -") && l.split([',', ' ']).any(|w| w == *name)).count(), 1, "{name}");
        }
        assert!(help.lines().all(|l| l.len() <= 80), "a line is wider than a small terminal");
    }
}
