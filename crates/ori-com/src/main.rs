//! On Windows a shell neither waits for a program with windows nor hears how it ended.
//! So this lies beside `ori-term.exe` as `ori-term.com`, which shells look for first: it
//! starts the app with the same words and, where the app answers instead of opening a
//! window, waits and ends as that does. A shortcut or a file goes to the app itself, so
//! no console flashes up. Elsewhere there is no need for it.

use std::process::{Command, ExitCode};

#[path = "../../ori-app/src/arguments.rs"]
mod arguments;

use arguments::Asked;

/// Whether what the app was asked for is an answer. Words it does not know get one too.
fn answers(words: &[String]) -> bool {
    !matches!(arguments::read(words), Asked::Window(_))
}

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let app = std::env::current_exe().map(|own| own.with_file_name("ori-term.exe"));
    let started = app.and_then(|app| Command::new(&app).args(&words).spawn().map_err(|e| std::io::Error::other(format!("{}: {e}", app.display()))));
    let ended = started.and_then(|mut child| if answers(&words) { child.wait().map(Some) } else { Ok(None) });
    match ended {
        // Numbers there have 32 bits; what does not fit is a failure all the same.
        Ok(Some(status)) => ExitCode::from(status.code().map_or(1, |code| u8::try_from(code).unwrap_or(1))),
        Ok(None) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("ori-term: {problem}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::answers;

    #[test]
    fn a_shell_waits_for_answers_and_not_for_windows() {
        let of = |line: &str| answers(&line.split_whitespace().map(String::from).collect::<Vec<_>>());
        assert!(of("do app.state") && of("mcp") && of("--help") && of("--version") && of("--nonsense"));
        assert!(!of("") && !of("--control") && !of("--settings a.toml") && !of("-e vim") && !of("--workspace w") && !of("--dropdown"));
    }
}
