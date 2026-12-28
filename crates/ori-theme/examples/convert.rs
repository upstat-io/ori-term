//! Prints the color schemes in files of any terminal in our format, each on a line of its own:
//!
//! ```text
//! cargo run -p ori-theme --example convert -- <file> <file> …
//! ```
//!
//! What was missing or guessed in a file is told on the other output. It ends at the first file
//! without a scheme.

use std::process::ExitCode;

fn main() -> ExitCode {
    for path in std::env::args_os().skip(1).map(std::path::PathBuf::from) {
        let name = path.file_name().map(|n| n.to_string_lossy());
        let read = std::fs::read(&path).map_err(|e| e.to_string());
        let schemes = match read.and_then(|bytes| ori_theme::import(name.as_deref(), &bytes).map_err(|e| e.to_string())) {
            Ok(schemes) => schemes,
            Err(why) => {
                eprintln!("{}: {why}", path.display());
                return ExitCode::FAILURE;
            }
        };
        for scheme in schemes {
            // No text in it has a line break of its own.
            println!("{}", ori_theme::export_set(&scheme).lines().map(str::trim).collect::<String>());
            for note in &scheme.notes {
                eprintln!("{}: {note}", scheme.name);
            }
        }
    }
    ExitCode::SUCCESS
}
