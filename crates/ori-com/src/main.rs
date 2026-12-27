//! On Windows a shell neither waits for a program with windows nor hears how it ended.
//! So this lies beside `ori-term.exe` as `ori-term.com`, which shells look for first: it
//! starts the app with the same words and, where the app answers or runs a command, waits
//! and ends as that does. For a window alone it does not wait, so that the shell is free. A
//! shortcut or a file goes to the app itself, so no console flashes up. Elsewhere there is
//! no need for it.

use std::process::Command;

#[path = "../../ori-app/src/arguments.rs"]
mod arguments;

use arguments::Asked;

/// Whether whoever asked wants to hear how it ends: an answer, or a command, in whichever
/// window it runs. Words that the app does not know get an answer too.
fn waits(words: &[String]) -> bool {
    !matches!(arguments::read(words), Asked::Window(start) if start.command.is_empty())
}

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let app = std::env::current_exe().map(|own| own.with_file_name("ori-term.exe"));
    let started = app.and_then(|app| Command::new(&app).args(&words).spawn().map_err(|e| std::io::Error::other(format!("{}: {e}", app.display()))));
    let ended = started.and_then(|mut child| if waits(&words) { child.wait().map(Some) } else { Ok(None) });
    let code = match ended {
        // All 32 bits of it, as a program that crashed has a number far beyond a byte.
        Ok(Some(status)) => status.code().unwrap_or(1),
        Ok(None) => 0,
        Err(problem) => {
            eprintln!("ori-term: {problem}");
            1
        }
    };
    std::process::exit(code)
}

#[cfg(test)]
mod tests {
    use super::waits;

    fn of(line: &str) -> bool {
        waits(&line.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn a_shell_waits_for_answers_and_not_for_windows() {
        for line in ["do app.state", "mcp", "--help", "--version", "--nonsense", "-e"] {
            assert!(of(line), "{line}");
        }
        for line in ["", "--control", "--settings a.toml", "-d C:\\a", "--directory=C:\\a", "--new-window", "--workspace w", "--dropdown"] {
            assert!(!of(line), "{line}");
        }
    }

    #[test]
    fn a_shell_waits_for_a_command_whatever_stands_before_it() {
        for line in ["-e vim", "-x vim", "-- vim", "-d C:\\a -e vim", "--directory=C:\\a -e vim", "--new-window -e vim", "--settings a.toml -e vim", "--control -e vim", "-e vim --control"] {
            assert!(of(line), "{line}");
        }
    }
}
