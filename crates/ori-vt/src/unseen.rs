//! Letters that are there without being seen.

/// Whether a letter shows nothing or changes how those around it stand, so that a text reads as
/// another: `cod\u{202e}fdp.exe` looks like `codexe.pdf`. For whatever a person decides by. Some
/// belong in ordinary text, such as the joiners in emoji and the fillers in old Hangul, so a
/// title keeps them, and what a program prints is none of this.
pub fn is_unseen(c: char) -> bool {
    c.is_control() || matches!(c, '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Terminal;
    use crate::grid::Size;

    #[test]
    fn letters_that_show_are_no_such() {
        assert!("aü日ع \u{301}🙂\u{fe0f}\u{202f}\u{fffd}".chars().all(|c| !is_unseen(c)));
    }

    #[test]
    fn what_is_printed_keeps_its_letters() {
        let mut t = Terminal::new(Size { rows: 2, columns: 20 }, 0);
        for text in ["\u{115f}\u{1161}\u{11ab}", "\u{1112}\u{1160}\u{11ab}", "a\u{200d}b", "x\u{3164}"] {
            assert!(text.chars().any(is_unseen));
            t.advance(format!("\r\x1b[2K{text}").as_bytes());
            let row = t.grid().line(0).unwrap();
            assert_eq!(row.text(0..row.used()), text);
        }
    }
}
