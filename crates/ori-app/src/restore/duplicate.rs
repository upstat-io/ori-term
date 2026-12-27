//! A tab once more, beside the first: its splits with new shells, each where the one of the first is
//! now.

pub mod acts;

use super::Was;

/// What a pane passes on. The program that runs in it, its text and what was typed stay its own.
/// `opened` says whether the command is the one that it was opened with, which starts again. Any other
/// waits at the prompt, as nobody asked for it to run twice.
fn passed_on(was: Was, opened: bool) -> Was {
    Was { run: opened && !was.command.is_empty(), text: None, shell: None, beside: false, watches: false, typed: Vec::new(), ..was }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_passes_on_where_it_is_and_nothing_of_what_runs_in_it() {
        let stays = Was { directory: Some("/srv".into()), profile: Some("work".into()), host: Some("box".into()), title: "vim".into(), command: "vim a".into(), with: vec!["fish".into()], text_steps: 2.0, ..Was::default() };
        let was = Was { text: Some("1.txt".into()), shell: Some(7), beside: true, watches: true, typed: b"secret".to_vec(), ..stays.clone() };
        assert_eq!(passed_on(was.clone(), false), stays);
        assert_eq!(passed_on(was.clone(), true), Was { run: true, ..stays.clone() });
        // One that a file had run once does so again only if the pane was opened with it.
        assert_eq!(passed_on(Was { run: true, ..was.clone() }, false), stays);
        assert!(!passed_on(Was { command: String::new(), ..was }, true).run);
    }

    #[test]
    fn a_copy_has_the_variables_of_the_start_and_no_file_does() {
        let theirs = std::sync::Arc::new(ori_pty::Inherited([("THEIRS".into(), "hush".into())].into()));
        let was = passed_on(Was { inherited: Some(theirs.clone()), ..Was::default() }, false);
        assert_eq!(was.inherited, Some(theirs));
        let told = format!("{was:?} {}", serde_json::to_string(&was).unwrap());
        assert!(!told.contains("hush") && !told.contains("THEIRS"), "{told}");
    }
}
