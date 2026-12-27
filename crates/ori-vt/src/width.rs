//! How many columns a character takes, and whether it may run from right to left.

use std::cmp::Ordering;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// The columns of a character that stands by itself. Programs place text as the C
/// library counts, and where they and we differ by one, the rest of a row lands in
/// the wrong cells. So these follow glibc 2.43. All others that it can print agree.
#[inline]
pub(crate) fn columns(c: char) -> usize {
    if is_picture(c) { 2 } else { columns_of_other(c) }
}

/// The same for who knows already that it is no picture.
#[inline]
pub(crate) fn columns_of_other(c: char) -> usize {
    whole_block(c).or_else(|| like_c(c)).unwrap_or_else(|| c.width().unwrap_or(0))
}

/// The same where the owner may want two columns for what has no width of its own.
#[inline]
pub(crate) fn columns_as<const WIDE: bool>(c: char) -> usize {
    if WIDE && is_ambiguous(c) { 2 } else { columns(c) }
}

/// The columns of what counts as one letter. The first character says it, if it is ambiguous.
pub(crate) fn columns_of_letter(letter: &str, wide: bool) -> usize {
    let doubles = wide && letter.chars().next().is_some_and(is_ambiguous);
    letter.width().max(if doubles { 2 } else { 0 })
}

/// The blocks most text is made of, in which all characters are alike. Asking for the
/// range is several times faster than either table.
#[inline]
fn whole_block(c: char) -> Option<usize> {
    match c {
        ' '..='~' | '\u{ae}'..='\u{2ff}' | '\u{370}'..='\u{482}' => Some(1),
        // Punctuation, arrows, frames, blocks and Braille, and the signs that fonts have for prompts.
        '\u{1e00}'..='\u{200a}' | '\u{2010}'..='\u{2029}' | '\u{202f}'..='\u{205f}' | '\u{2070}'..='\u{20cf}' | '\u{20f1}'..='\u{2319}'
        | '\u{232b}'..='\u{23e8}' | '\u{23f4}'..='\u{25fc}' | '\u{27c0}'..='\u{2b1a}' | '\u{e000}'..='\u{f8ff}' => Some(1),
        // Kana, Han and Hangul.
        '\u{3041}'..='\u{3096}' | '\u{309b}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}' => Some(2),
        _ => None,
    }
}

/// The blocks that most emoji are in. All of them take two columns, and each is a picture to
/// Unicode, which one after a joiner is joined to. The skin tones are not among them.
#[inline]
pub(crate) fn is_picture(c: char) -> bool {
    // Most characters are in none of them, and one look at where they all are says so.
    matches!(c, '\u{1f400}'..='\u{1f9ff}') && matches!(c, '\u{1f400}'..='\u{1f43e}' |'\u{1f442}'..='\u{1f4fc}' | '\u{1f5fb}'..='\u{1f64f}' | '\u{1f680}'..='\u{1f6c5}' | '\u{1f90c}'..='\u{1f93a}' | '\u{1f947}'..='\u{1f9ff}')
}

/// Whether a text is one letter by a look at its pictures alone: a picture, and then selectors,
/// skin tones, and further pictures that each follow a joiner. False says nothing.
pub(crate) fn is_joined_picture(text: &str) -> bool {
    let mut joined = true;
    text.chars().all(|c| {
        let joins = c == '\u{200d}';
        let fits = joined == is_picture(c) && (joined || joins || matches!(c, '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}'));
        joined = joins;
        fits
    })
}

/// Whether a character may run from right to left. Asked of nearly each that is not ASCII, so
/// only for the ranges.
pub(crate) fn may_turn(ch: char) -> bool {
    matches!(ch, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{1efff}')
}

/// The columns of a character that needs no look at what is beside it: whatever stands there, it
/// joins none of it, and it runs from left to right. Zero for all others.
#[inline]
pub(crate) fn alone<const WIDE: bool>(c: char) -> usize {
    if c.is_ascii() { (' '..='~').contains(&c) as usize } else { alone_beyond_ascii::<WIDE>(c) }
}

#[inline(always)]
pub(crate) fn alone_beyond_ascii<const WIDE: bool>(c: char) -> usize {
    let code = c as usize;
    match code {
        // By far the most of those that are wide.
        0x4e00..=0x9fff => 2,
        0..=0xffff => {
            let known = &COLUMNS[WIDE as usize][code >> 5];
            match known.load(Relaxed) >> (code % 32 * 2) & 3 {
                3 => learn::<WIDE>(code, known),
                columns => columns as usize,
            }
        }
        // Rare Han.
        0x20000..=0x2fffd | 0x30000..=0x3fffd => 2,
        _ => 0,
    }
}

/// What [`alone`] says of the characters of two or three bytes, in two bits for each and 32 to a
/// number, or three where nobody has asked yet. One look says it of all of them, however many
/// blocks a text is made of. Threads that ask at once find out the same, so none has to wait.
static COLUMNS: [[AtomicU64; 0x10000 / 32]; 2] = [const { [const { AtomicU64::new(!0) }; 0x10000 / 32] }; 2];

#[cold]
#[inline(never)]
fn learn<const WIDE: bool>(code: usize, known: &AtomicU64) -> usize {
    let columns = |low: usize| char::from_u32((code & !31 | low) as u32).filter(|c| stands_alone(*c)).map_or(0, columns_as::<WIDE>);
    known.store((0..32).fold(0, |all, low| all | (columns(low) as u64) << (low * 2)), Relaxed);
    columns(code % 32)
}

fn stands_alone(c: char) -> bool {
    match (whole_block(c), c) {
        // By far the most, and known to join nothing.
        (Some(2), _) => return true,
        (_, '\0'..='\u{9f}') => return false,
        _ if is_no_character(c) => return false,
        _ => {}
    }
    let columns = columns(c);
    // What joins a letter before it or after it, or another of its own kind.
    let joins = [['a', c], [c, 'a'], [c, c]].iter().any(|pair| pair.iter().collect::<String>().graphemes(true).count() == 1);
    // Pictures are joined by what comes after them, and a selector widens some signs.
    columns > 0 && !joins && (columns > 1 || !may_turn(c))
}

/// Whether a character is as wide as the text around it, by Unicode: two columns among those of
/// Chinese, Japanese and Korean, and else one.
pub(crate) fn is_ambiguous(c: char) -> bool {
    !c.is_ascii() && AMBIGUOUS.binary_search_by(|&(first, last)| if last < c { Ordering::Less } else if first > c { Ordering::Greater } else { Ordering::Equal }).is_ok()
}

/// Class A of Unicode 17. As in xterm, joining marks, the soft hyphen and the private areas are
/// none of them. In those are the signs of prompts, which programs count as one column.
#[rustfmt::skip]
const AMBIGUOUS: &[(char, char)] = &[
    ('\u{a1}', '\u{a1}'), ('\u{a4}', '\u{a4}'), ('\u{a7}', '\u{a8}'), ('\u{aa}', '\u{aa}'), ('\u{ae}', '\u{ae}'), ('\u{b0}', '\u{b4}'), ('\u{b6}', '\u{ba}'),
    ('\u{bc}', '\u{bf}'), ('\u{c6}', '\u{c6}'), ('\u{d0}', '\u{d0}'), ('\u{d7}', '\u{d8}'), ('\u{de}', '\u{e1}'), ('\u{e6}', '\u{e6}'), ('\u{e8}', '\u{ea}'),
    ('\u{ec}', '\u{ed}'), ('\u{f0}', '\u{f0}'), ('\u{f2}', '\u{f3}'), ('\u{f7}', '\u{fa}'), ('\u{fc}', '\u{fc}'), ('\u{fe}', '\u{fe}'), ('\u{101}', '\u{101}'),
    ('\u{111}', '\u{111}'), ('\u{113}', '\u{113}'), ('\u{11b}', '\u{11b}'), ('\u{126}', '\u{127}'), ('\u{12b}', '\u{12b}'), ('\u{131}', '\u{133}'),
    ('\u{138}', '\u{138}'), ('\u{13f}', '\u{142}'), ('\u{144}', '\u{144}'), ('\u{148}', '\u{14b}'), ('\u{14d}', '\u{14d}'), ('\u{152}', '\u{153}'),
    ('\u{166}', '\u{167}'), ('\u{16b}', '\u{16b}'), ('\u{1ce}', '\u{1ce}'), ('\u{1d0}', '\u{1d0}'), ('\u{1d2}', '\u{1d2}'), ('\u{1d4}', '\u{1d4}'),
    ('\u{1d6}', '\u{1d6}'), ('\u{1d8}', '\u{1d8}'), ('\u{1da}', '\u{1da}'), ('\u{1dc}', '\u{1dc}'), ('\u{251}', '\u{251}'), ('\u{261}', '\u{261}'),
    ('\u{2c4}', '\u{2c4}'), ('\u{2c7}', '\u{2c7}'), ('\u{2c9}', '\u{2cb}'), ('\u{2cd}', '\u{2cd}'), ('\u{2d0}', '\u{2d0}'), ('\u{2d8}', '\u{2db}'),
    ('\u{2dd}', '\u{2dd}'), ('\u{2df}', '\u{2df}'), ('\u{391}', '\u{3a1}'), ('\u{3a3}', '\u{3a9}'), ('\u{3b1}', '\u{3c1}'), ('\u{3c3}', '\u{3c9}'),
    ('\u{401}', '\u{401}'), ('\u{410}', '\u{44f}'), ('\u{451}', '\u{451}'), ('\u{2010}', '\u{2010}'), ('\u{2013}', '\u{2016}'), ('\u{2018}', '\u{2019}'),
    ('\u{201c}', '\u{201d}'), ('\u{2020}', '\u{2022}'), ('\u{2024}', '\u{2027}'), ('\u{2030}', '\u{2030}'), ('\u{2032}', '\u{2033}'), ('\u{2035}', '\u{2035}'),
    ('\u{203b}', '\u{203b}'), ('\u{203e}', '\u{203e}'), ('\u{2074}', '\u{2074}'), ('\u{207f}', '\u{207f}'), ('\u{2081}', '\u{2084}'), ('\u{20ac}', '\u{20ac}'),
    ('\u{2103}', '\u{2103}'), ('\u{2105}', '\u{2105}'), ('\u{2109}', '\u{2109}'), ('\u{2113}', '\u{2113}'), ('\u{2116}', '\u{2116}'), ('\u{2121}', '\u{2122}'),
    ('\u{2126}', '\u{2126}'), ('\u{212b}', '\u{212b}'), ('\u{2153}', '\u{2154}'), ('\u{215b}', '\u{215e}'), ('\u{2160}', '\u{216b}'), ('\u{2170}', '\u{2179}'),
    ('\u{2189}', '\u{2189}'), ('\u{2190}', '\u{2199}'), ('\u{21b8}', '\u{21b9}'), ('\u{21d2}', '\u{21d2}'), ('\u{21d4}', '\u{21d4}'), ('\u{21e7}', '\u{21e7}'),
    ('\u{2200}', '\u{2200}'), ('\u{2202}', '\u{2203}'), ('\u{2207}', '\u{2208}'), ('\u{220b}', '\u{220b}'), ('\u{220f}', '\u{220f}'), ('\u{2211}', '\u{2211}'),
    ('\u{2215}', '\u{2215}'), ('\u{221a}', '\u{221a}'), ('\u{221d}', '\u{2220}'), ('\u{2223}', '\u{2223}'), ('\u{2225}', '\u{2225}'), ('\u{2227}', '\u{222c}'),
    ('\u{222e}', '\u{222e}'), ('\u{2234}', '\u{2237}'), ('\u{223c}', '\u{223d}'), ('\u{2248}', '\u{2248}'), ('\u{224c}', '\u{224c}'), ('\u{2252}', '\u{2252}'),
    ('\u{2260}', '\u{2261}'), ('\u{2264}', '\u{2267}'), ('\u{226a}', '\u{226b}'), ('\u{226e}', '\u{226f}'), ('\u{2282}', '\u{2283}'), ('\u{2286}', '\u{2287}'),
    ('\u{2295}', '\u{2295}'), ('\u{2299}', '\u{2299}'), ('\u{22a5}', '\u{22a5}'), ('\u{22bf}', '\u{22bf}'), ('\u{2312}', '\u{2312}'), ('\u{2460}', '\u{24e9}'),
    ('\u{24eb}', '\u{254b}'), ('\u{2550}', '\u{2573}'), ('\u{2580}', '\u{258f}'), ('\u{2592}', '\u{2595}'), ('\u{25a0}', '\u{25a1}'), ('\u{25a3}', '\u{25a9}'),
    ('\u{25b2}', '\u{25b3}'), ('\u{25b6}', '\u{25b7}'), ('\u{25bc}', '\u{25bd}'), ('\u{25c0}', '\u{25c1}'), ('\u{25c6}', '\u{25c8}'), ('\u{25cb}', '\u{25cb}'),
    ('\u{25ce}', '\u{25d1}'), ('\u{25e2}', '\u{25e5}'), ('\u{25ef}', '\u{25ef}'), ('\u{2605}', '\u{2606}'), ('\u{2609}', '\u{2609}'), ('\u{260e}', '\u{260f}'),
    ('\u{261c}', '\u{261c}'), ('\u{261e}', '\u{261e}'), ('\u{2640}', '\u{2640}'), ('\u{2642}', '\u{2642}'), ('\u{2660}', '\u{2661}'), ('\u{2663}', '\u{2665}'),
    ('\u{2667}', '\u{266a}'), ('\u{266c}', '\u{266d}'), ('\u{266f}', '\u{266f}'), ('\u{269e}', '\u{269f}'), ('\u{26bf}', '\u{26bf}'), ('\u{26c6}', '\u{26cd}'),
    ('\u{26cf}', '\u{26d3}'), ('\u{26d5}', '\u{26e1}'), ('\u{26e3}', '\u{26e3}'), ('\u{26e8}', '\u{26e9}'), ('\u{26eb}', '\u{26f1}'), ('\u{26f4}', '\u{26f4}'),
    ('\u{26f6}', '\u{26f9}'), ('\u{26fb}', '\u{26fc}'), ('\u{26fe}', '\u{26ff}'), ('\u{273d}', '\u{273d}'), ('\u{2776}', '\u{277f}'), ('\u{2b56}', '\u{2b59}'),
    ('\u{3248}', '\u{324f}'), ('\u{fffd}', '\u{fffd}'), ('\u{1f100}', '\u{1f10a}'), ('\u{1f110}', '\u{1f12d}'), ('\u{1f130}', '\u{1f169}'),
    ('\u{1f170}', '\u{1f18d}'), ('\u{1f18f}', '\u{1f190}'), ('\u{1f19b}', '\u{1f1ac}'),
];

/// Whether Unicode keeps the number for programs' own use and promises never to give it to a
/// character. The C library has no width for these, and they are not printed.
#[inline]
pub(crate) fn is_no_character(c: char) -> bool {
    matches!(c, '\u{fdd0}'..='\u{fdef}') || c as u32 & 0xfffe == 0xfffe
}

#[rustfmt::skip]
fn like_c(c: char) -> Option<usize> {
    Some(match c {
        // The soft hyphen. Unicode hides it except where a line breaks at it, and
        // here none does.
        '\u{ad}' => 1,
        // Signs drawn around the number or word that follows, which Unicode
        // counts as invisible controls.
        '\u{605}' | '\u{70f}' | '\u{890}'..='\u{891}' | '\u{8e2}' => 1,
        // Vowel signs and the like, which Unicode takes for a part of the letter
        // before them. After a letter they still share its cell.
        '\u{9be}' | '\u{9d7}' | '\u{b3e}' | '\u{b57}' | '\u{bbe}' | '\u{bd7}' | '\u{cc0}' | '\u{cc2}' | '\u{cc7}'..='\u{cc8}' | '\u{cca}'..='\u{ccb}'
        | '\u{cd5}'..='\u{cd6}' | '\u{d3e}' | '\u{d4e}' | '\u{d57}' | '\u{dcf}' | '\u{ddf}' | '\u{1715}' | '\u{1734}' | '\u{1b35}' | '\u{1b3b}'
        | '\u{1b3d}' | '\u{1b43}'..='\u{1b44}' | '\u{1baa}' | '\u{1bf2}'..='\u{1bf3}' | '\u{a8fa}' | '\u{a953}' | '\u{a9c0}' | '\u{111c0}'
        | '\u{111c2}'..='\u{111c3}' | '\u{11235}' | '\u{1133e}' | '\u{1134d}' | '\u{11357}' | '\u{113b8}' | '\u{113c2}' | '\u{113c5}'
        | '\u{113c7}'..='\u{113c9}' | '\u{113cf}' | '\u{113d1}' | '\u{114b0}' | '\u{114bd}' | '\u{115af}' | '\u{116b6}' | '\u{11930}' | '\u{1193d}'
        | '\u{1193f}' | '\u{11941}' | '\u{11a84}'..='\u{11a89}' | '\u{11d46}' | '\u{11f02}' | '\u{11f41}' | '\u{1d165}'..='\u{1d166}'
        | '\u{1d16d}'..='\u{1d172}' => 1,
        // The same, as wide as the letters they go with.
        '\u{302e}'..='\u{302f}' | '\u{16ff0}'..='\u{16ff1}' => 2,
        // Two Khmer signs that Unicode counts as the letters they stand for.
        '\u{17a4}' | '\u{17d8}' => 1,
        // Circled numbers among wide characters, narrow only in Unicode's table.
        '\u{3248}'..='\u{324f}' => 2,
        // Joins letters and is not drawn.
        '\u{2d7f}' => 0,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_stands_alone_never_joins_another_that_does() {
        let all: Vec<char> = ('\0'..=char::MAX).filter(|c| alone::<false>(*c) > 0).collect();
        assert!(all.iter().all(|c| alone::<false>(*c) == columns(*c)));
        assert!(('\0'..=char::MAX).all(|c| alone::<true>(c) == if alone::<false>(c) == 0 { 0 } else { columns_as::<true>(c) }));
        assert!(all.len() > 100_000);
        for c in all.iter().filter(|c| **c >= '\u{10000}').step_by(97).chain(all.iter().take_while(|c| **c < '\u{10000}')) {
            for beside in ['a', ' ', '\u{e9}', '\u{4e2d}', '\u{ac00}', '\u{ac01}', '\u{2500}', *c] {
                assert_eq!(format!("{c}{beside}{c}").graphemes(true).count(), 3, "{c:?} {beside:?}");
            }
        }
        for c in "\u{300}\u{200d}\u{fe0f}\u{1100}\u{1161}\u{11a8}\u{5d0}\u{627}\u{1f44d}\u{1f1e9}\u{600}\u{94d}\u{85}\n\0".chars() {
            assert_eq!(alone::<false>(c), 0, "{c:?}");
        }
    }

    /// Every character, in both settings by turns, and again once all of them are known.
    #[test]
    fn the_table_says_of_every_character_what_it_was_made_from() {
        let rare_han = |c: char| matches!(c, '\u{20000}'..='\u{2fffd}' | '\u{30000}'..='\u{3fffd}');
        for _ in 0..2 {
            for c in '\u{80}'..=char::MAX {
                let alone = if c < '\u{10000}' { stands_alone(c) } else { rare_han(c) };
                let known = [alone_beyond_ascii::<false>(c), alone_beyond_ascii::<true>(c)];
                assert_eq!(known, if alone { [columns(c), columns_as::<true>(c)] } else { [0, 0] }, "{c:?}");
            }
        }
        let letters = ('\u{ae}'..='\u{2ff}').chain('\u{370}'..='\u{482}');
        assert!(letters.into_iter().all(|c| alone_beyond_ascii::<false>(c) == 1), "letters of Latin, Greek and Cyrillic");
    }

    #[test]
    fn threads_that_ask_at_once_all_learn_the_same() {
        let all = || ('\u{80}'..'\u{10000}').map(|c| alone_beyond_ascii::<true>(c) as u8).collect::<Vec<_>>();
        std::thread::scope(|scope| {
            let others = [(); 4].map(|_| scope.spawn(all));
            let known = all();
            others.into_iter().for_each(|other| assert!(other.join().unwrap() == known));
        });
    }

    #[test]
    fn what_is_ambiguous_has_a_column_and_may_have_two() {
        assert!(AMBIGUOUS.windows(2).all(|w| w[0].1 < w[1].0) && AMBIGUOUS.iter().all(|(a, b)| a <= b));
        for c in ('\0'..=char::MAX).filter(|c| is_ambiguous(*c)) {
            assert!(columns(c) > 0 && columns_as::<true>(c) == 2, "{c:?}");
        }
        let one = "a~\u{e4}\u{ad}\u{e0b0}\u{f0001}\u{10fffd}\u{27c0}";
        assert!(one.chars().all(|c| columns_as::<true>(c) == 1));
        assert!("\u{300}\u{fe0f}\u{e0100}".chars().all(|c| columns_as::<true>(c) == 0));
        assert_eq!(["\u{3b1}", "\u{3b1}\u{301}", "\u{e4}", "\u{1f44d}\u{1f3fd}"].map(|l| (columns_of_letter(l, false), columns_of_letter(l, true))), [(1, 2), (1, 2), (1, 1), (2, 2)]);
    }

    #[test]
    fn pictures_are_wide_and_joined_as_unicode_has_it() {
        for c in ('\0'..=char::MAX).filter(|c| is_picture(*c)) {
            assert_eq!((whole_block(c), like_c(c), c.width()), (None, None, Some(2)), "{c:?}");
            assert_eq!(format!("{c}\u{200d}{c}\u{fe0f}\u{1f3fd}\u{200d}{c}").graphemes(true).count(), 1, "{c:?}");
        }
        // Every order of these, up to seven.
        let signs = ['\u{1f468}', '\u{200d}', '\u{fe0f}', '\u{1f3fd}', 'a'];
        let mut texts = vec![String::new()];
        for _ in 0..7 {
            texts = texts.iter().flat_map(|t| signs.map(|c| format!("{t}{c}"))).collect();
            let one = |t: &str| t.starts_with(signs[0]) && t.graphemes(true).count() == 1;
            assert!(texts.iter().all(|t| !is_joined_picture(t) || one(t)));
            assert!(texts.iter().filter(|t| is_joined_picture(t)).count() > 0);
        }
        assert!(is_joined_picture("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}"));
    }

    #[test]
    fn whole_blocks_are_as_the_tables_say() {
        for c in ('\0'..=char::MAX).filter(|c| whole_block(*c).is_some()) {
            assert_eq!(whole_block(c), like_c(c).or(c.width()), "{c:?}");
        }
    }
}
