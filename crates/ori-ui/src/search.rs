//! Finds things by a few typed letters. Letters count where they stand in a row,
//! and where they begin words. Letters scattered through a text are no match:
//! people take them for a mistake.

use std::collections::HashMap;

/// How well something fits, and which characters of its title did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Fit {
    pub score: i32,
    pub marks: Vec<usize>,
}

const LETTER: i32 = 10;
/// For each letter that follows the one before it.
const RUN: i32 = 6;
/// The text begins with what was typed.
const START: i32 = 12;
/// Within a word.
const INSIDE: i32 = -15;
/// Found in what stands beside the title.
const ASIDE: i32 = -8;
/// More is not typed by hand, and the time taken grows with it.
const MOST: usize = 64;

fn folded(text: &str) -> Vec<char> {
    // One for one, so that places stay what they are.
    text.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

fn word_starts(text: &str) -> Vec<usize> {
    let mut before = ' ';
    let mut starts = Vec::new();
    for (i, c) in text.chars().enumerate() {
        let begins = c.is_alphanumeric() && (!before.is_alphanumeric() || (c.is_uppercase() && before.is_lowercase()));
        if begins {
            starts.push(i);
        }
        before = c;
    }
    starts
}

struct Search<'a> {
    typed: &'a [char],
    text: &'a [char],
    starts: &'a [usize],
    known: HashMap<(usize, usize), Option<Fit>>,
}

impl Search<'_> {
    /// The best way to place the letters from `i` on at words from `from` on.
    fn words(&mut self, i: usize, from: usize) -> Option<Fit> {
        if i == self.typed.len() {
            return Some(Fit::default());
        }
        if let Some(known) = self.known.get(&(i, from)) {
            return known.clone();
        }
        let mut best: Option<Fit> = None;
        for &start in self.starts.iter().filter(|s| **s >= from) {
            let row = self.typed[i..].iter().zip(&self.text[start..]).take_while(|(a, b)| a == b).count();
            for length in 1..=row {
                let Some(rest) = self.words(i + length, start + length) else { continue };
                let score = rest.score + LETTER * length as i32 + RUN * (length as i32 - 1) + if start == 0 { START } else { 0 };
                if best.as_ref().is_none_or(|b| score > b.score) {
                    best = Some(Fit { score, marks: (start..start + length).chain(rest.marks).collect() });
                }
            }
        }
        self.known.insert((i, from), best.clone());
        best
    }
}

fn word(typed: &[char], text: &str) -> Option<Fit> {
    let (letters, starts) = (folded(text), word_starts(text));
    let found = Search { typed, text: &letters, starts: &starts, known: HashMap::new() }.words(0, 0);
    found.or_else(|| {
        let at = letters.windows(typed.len()).position(|w| w == typed)?;
        let length = typed.len() as i32;
        Some(Fit { score: LETTER * length + RUN * (length - 1) + INSIDE, marks: (at..at + typed.len()).collect() })
    })
}

/// Fits what was typed to a title and to what else is known of the thing. Every
/// word has to be found somewhere, in any order.
pub fn find(typed: &str, title: &str, others: &[&str]) -> Option<Fit> {
    let mut whole = Fit::default();
    for typed in typed.split_whitespace() {
        let typed: Vec<char> = folded(typed).into_iter().take(MOST).collect();
        let aside = others.iter().filter_map(|o| word(&typed, o)).map(|f| f.score + ASIDE).max();
        let own = word(&typed, title);
        whole.score += own.as_ref().map(|f| f.score).max(aside)?;
        // Whatever fits better, what can be seen to fit is marked.
        whole.marks.extend(own.into_iter().flat_map(|f| f.marks));
    }
    whole.marks.sort_unstable();
    whole.marks.dedup();
    Some(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The titles that fit, the best first.
    fn order<'a>(typed: &str, titles: &[&'a str]) -> Vec<&'a str> {
        let mut found: Vec<_> = titles.iter().filter_map(|t| Some((find(typed, t, &[])?.score, *t))).collect();
        found.sort_by_key(|(score, title)| (-score, title.len()));
        found.into_iter().map(|f| f.1).collect()
    }

    #[test]
    fn letters_in_a_row_and_beginnings_of_words_are_found_and_scattered_ones_are_not() {
        assert_eq!(order("sp anta", &["Split pane, split: horizontal", "Split pane, profile: SSH: Antares"]), ["Split pane, profile: SSH: Antares"]);
        assert_eq!(order("spr", &["Split the pane: right", "Spread out", "Show a pane, rather"]), ["Spread out", "Split the pane: right", "Show a pane, rather"]);
        assert_eq!(order("screen", &["Scroll one screen", "Toggle full screen", "Screens", "Scroll even"]), ["Screens", "Scroll one screen", "Toggle full screen"]);
        assert_eq!(order("creen", &["Toggle full screen", "Close"]), ["Toggle full screen"]);
        assert!(order("zz", &["Toggle"]).is_empty());
    }

    #[test]
    fn words_come_in_any_order_and_from_any_column() {
        assert!(find("pane split", "Split the pane", &[]).is_some());
        let fit = find("scroll oben", "Nach oben rollen", &["view.scroll_top"]).unwrap();
        assert_eq!(fit.marks, [5, 6, 7, 8]);
        assert_eq!(find("scroll gone", "Nach oben", &["view.scroll_top"]), None);
        assert_eq!(find("", "Anything", &[]), Some(Fit::default()));
        assert_eq!(find("pane", "Split the pane", &["Panes"]).unwrap().marks, [10, 11, 12, 13]);
    }

    #[test]
    fn marks_are_characters_and_long_input_ends_soon() {
        assert_eq!(find("ü", "Alles über", &[]).unwrap().marks, [6]);
        let (typed, title) = ("a".repeat(5000), "a a a a a a a a a a a a a a a a a a a a a a a a a a a a a a".to_string());
        assert_eq!(find(&typed, &title, &[]), None);
        assert!(find("aaaaaaaaaaaaaaa", &title, &[]).is_some());
    }
}
