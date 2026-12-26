use super::lines::LINES;
use super::*;

const SIZES: [(i32, i32, i32); 5] = [(7, 15, 1), (8, 16, 1), (9, 20, 1), (13, 27, 2), (24, 49, 3)];

fn edge(c: char, side: usize, (w, h, light): (i32, i32, i32)) -> Vec<u8> {
    let image = draw(c, w, h, light).unwrap();
    let at = |x: i32, y: i32| image.data[(y * w + x) as usize];
    match side {
        0 => (0..w).map(|x| at(x, 0)).collect(),
        1 => (0..h).map(|y| at(w - 1, y)).collect(),
        2 => (0..w).map(|x| at(x, h - 1)).collect(),
        _ => (0..h).map(|y| at(0, y)).collect(),
    }
}

#[test]
fn every_covered_character_has_ink_and_no_other_is_drawn() {
    for c in (0x2000..0x20000).filter_map(char::from_u32) {
        for (w, h, light) in SIZES {
            let image = draw(c, w, h, light);
            assert_eq!(image.is_some(), covers(c));
            if let Some(image) = image {
                assert!(c == '\u{2800}' || image.data.iter().any(|p| *p > 0), "{c:?} at {w}x{h}");
            }
        }
    }
}

#[test]
fn strokes_of_one_weight_meet_across_every_edge() {
    let weight = |c: u32, side: usize| LINES[(c - 0x2500) as usize * 5 + side];
    let lines: Vec<u32> = (0x2500..0x2580).filter(|c| (0..4).any(|s| weight(*c, s) != b'0')).collect();
    let straight = [['│', '─'], ['┃', '━'], ['║', '═']];
    for size in SIZES {
        for &c in &lines {
            for side in 0..4 {
                let found = edge(char::from_u32(c).unwrap(), side, size);
                match digit(weight(c, side)) {
                    0 => {}
                    w => assert_eq!(found, edge(straight[w as usize - 1][side % 2], side, size), "{:?} side {side} at {size:?}", char::from_u32(c)),
                }
            }
        }
        for (c, sides) in [('╭', [1, 2]), ('╮', [2, 3]), ('╯', [3, 0]), ('╰', [0, 1])] {
            for side in sides {
                assert_eq!(edge(c, side, size), edge(straight[0][side % 2], side, size), "{c} side {side} at {size:?}");
            }
        }
    }
}

#[test]
fn halves_and_parts_cover_the_cell_exactly_once() {
    for (w, h, light) in SIZES {
        for (a, b) in [('▀', '▄'), ('▌', '▐'), ('▘', '▟'), ('🬀', '🬻'), ('🮂', '▆'), ('𜴀', '𜷣')] {
            let (first, second) = (draw(a, w, h, light).unwrap(), draw(b, w, h, light).unwrap());
            assert!(first.data.iter().zip(&second.data).all(|(a, b)| a ^ b == 255), "{a} and {b} at {w}x{h}");
        }
        assert!(draw('█', w, h, light).unwrap().data.iter().all(|p| *p == 255));
    }
}

#[test]
fn a_curly_line_joins_itself() {
    for (w, _, light) in SIZES {
        let image = underline(Pattern::Curly, (w, light * 3 + 1), light);
        let column = |x: i32| -> f32 {
            let ink: Vec<f32> = (0..image.height).map(|y| image.data[(y * w + x) as usize] as f32).collect();
            ink.iter().enumerate().map(|(y, p)| y as f32 * p).sum::<f32>() / ink.iter().sum::<f32>()
        };
        assert!((column(0) - column(w - 1)).abs() <= 1.6, "width {w}: {} {}", column(0), column(w - 1));
    }
}

#[test]
fn every_pattern_of_two_by_four_has_one_character() {
    let others = " ▀▂▄▆█▌▐▖▗▘▙▚▛▜▝▞▟\u{1fb82}\u{1fb85}\u{1fbe6}\u{1fbe7}\u{1cea0}\u{1cea3}\u{1cea8}\u{1ceab}";
    for (w, h, light) in [(8, 16, 1), (24, 48, 3)] {
        let mut seen = std::collections::BTreeMap::new();
        for c in ('\u{1cd00}'..='\u{1cde5}').chain(others.chars()) {
            let image = draw(c, w, h, light).unwrap_or_else(|| Canvas::new(w, h));
            let lit = |i: i32| image.data[((i / 2 * 2 + 1) * h / 8 * w + (i % 2 * 2 + 1) * w / 4) as usize] == 255;
            let bits = (0..8).filter(|i| lit(*i)).fold(0u8, |bits, i| bits | 1 << i);
            assert_eq!(seen.insert(bits, c), None, "{c:?} is like another");
        }
        assert_eq!(seen.len(), 256);
        assert_eq!((seen[&0x04], seen[&0x14], seen[&0xfe]), ('\u{1cd00}', '\u{1fbe6}', '\u{1cde5}'));
    }
}

#[test]
fn the_graph_of_commits_joins_the_lines_around_it() {
    // Up, right, down, left of each, in the order of their numbers.
    let branches = "0110 0011 1100 1001 1110 1110 1110 1011 1011 1011 0111 0111 0111 1101 1101 1101 1111 1111 1111 1111 1111 1111 1111 1111";
    let commits = "0000 0100 0001 0101 0010 1000 1010 0110 0011 1100 1001 1110 1011 0111 1101 1111";
    let signs = branches.split(' ').zip(0xf5d6..).chain(commits.split(' ').flat_map(|s| [s, s]).zip(0xf5ee..));
    let mut last = 0;
    for (sides, code) in signs {
        let c = char::from_u32(code).unwrap();
        for size in SIZES {
            for (side, has) in sides.bytes().enumerate() {
                let mut line = edge(if has == b'1' { ['│', '─'][side % 2] } else { '⠀' }, side, size);
                // In a narrow cell the circle itself comes to the edge.
                if code >= 0xf5ee {
                    let alone = edge(if code.is_multiple_of(2) { '\u{f5ee}' } else { '\u{f5ef}' }, side, size);
                    line.iter_mut().zip(alone).for_each(|(a, b)| *a = b.max(*a));
                }
                assert_eq!(edge(c, side, size), line, "{code:x} side {side} at {size:?}");
            }
        }
        last = code;
    }
    assert_eq!(last, 0xf60d);
    for size in SIZES {
        for (c, side, line) in [('\u{f5d2}', 3, '─'), ('\u{f5d3}', 1, '─'), ('\u{f5d4}', 0, '│'), ('\u{f5d5}', 2, '│')] {
            assert_eq!(edge(c, side, size), edge(line, side, size), "{c:?} at {size:?}");
            assert!(edge(c, (side + 2) % 4, size).iter().all(|p| *p == 0), "{c:?} fades out at {size:?}");
        }
    }
}

#[test]
fn a_commit_that_is_no_merge_is_hollow_and_the_other_is_not() {
    for (w, h, light) in SIZES {
        for pair in 0..16 {
            let middle = |code: u32| draw(char::from_u32(code).unwrap(), w, h, light).unwrap().data[((h - light) / 2 * w + (w - light) / 2) as usize];
            assert_eq!((middle(0xf5ee + pair * 2), middle(0xf5ef + pair * 2)), (255, 0), "pair {pair} at {w}x{h}");
        }
    }
}

#[test]
fn pieces_of_a_bar_and_of_large_letters_meet() {
    for size in SIZES {
        for (left, right) in [
            ('\u{ee00}', '\u{ee01}'),
            ('\u{ee01}', '\u{ee02}'),
            ('\u{ee03}', '\u{ee04}'),
            ('\u{ee04}', '\u{ee05}'),
            ('\u{1ce1a}', '\u{1ce24}'),
            ('\u{1ce1e}', '\u{1ce25}'),
            ('\u{1ce3e}', '\u{1ce43}'),
            ('\u{1ce2f}', '\u{1ce32}'),
            ('\u{1cc31}', '\u{1cc32}'),
            ('\u{1cc35}', '\u{1cc36}'),
        ] {
            let both = edge(left, 1, size).into_iter().zip(edge(right, 3, size));
            assert!(both.clone().all(|(a, b)| a.abs_diff(b) <= 96) && both.clone().any(|(a, b)| a.min(b) > 0), "{left:?} and {right:?} at {size:?}");
        }
        for upper in "\u{1ce1a}\u{1ce1b}\u{1ce1c}\u{1ce20}\u{1ce24}\u{1ce27}\u{1ce28}\u{1ce29}\u{1ce33}\u{1ce3a}\u{1ce47}\u{1ce48}".chars() {
            assert_eq!(edge(upper, 2, size), edge('\u{1ce29}', 0, size), "{upper:?} at {size:?}");
        }
    }
}

#[test]
fn separated_blocks_stay_apart_and_inside() {
    for size @ (w, h, light) in SIZES {
        for c in ('\u{1cc21}'..='\u{1cc2f}').chain('\u{1ce51}'..='\u{1ce8f}') {
            let code = c as u32;
            let (rows, bits) = if code < 0x1cd00 { (2, code - 0x1cc20) } else { (3, code - 0x1ce50) };
            assert!((0..4).all(|side| edge(c, side, size).iter().all(|p| *p == 0)), "{c:?} at {size:?}");
            let image = draw(c, w, h, light).unwrap();
            let lit = |i: i32| image.data[((i / 2 * 2 + 1) * h / (rows * 2) * w + (i % 2 * 2 + 1) * w / 4) as usize] == 255;
            assert!((0..rows * 2).all(|i| lit(i) == (bits >> i & 1 == 1)), "{c:?} at {size:?}");
        }
    }
}

#[test]
fn signs_that_mirror_each_other_do() {
    // Across, then down. A sign may mirror itself.
    let across = "\u{1fbae}\u{1fbae} \u{1fba0}\u{1fba1} \u{1fba2}\u{1fba3} \u{1fba4}\u{1fba5} \u{1fba6}\u{1fba6} \u{1fba8}\u{1fba9} \u{1fb98}\u{1fb99} \u{1ce09}\u{1ce09} \u{1cc1f}\u{1cc20} \u{1cc30}\u{1cc33} \u{1cc34}\u{1cc37} \u{1cc35}\u{1cc36} \u{1ce32}\u{1ce32} \u{1ce2e}\u{1ce37} \u{1ce1a}\u{1ce24}";
    let down = "\u{1fbae}\u{1fbae} \u{1fba0}\u{1fba2} \u{1fba1}\u{1fba3} \u{1fba4}\u{1fba4} \u{1fba6}\u{1fba7} \u{1ce09}\u{1ce0a} \u{1cc30}\u{1cc3c} \u{1cc35}\u{1cc39} \u{1ce32}\u{1ce32} \u{1ce1a}\u{1ce3e}";
    let (w, h, light) = (24, 50, 2);
    for (pairs, across) in [(across, true), (down, false)] {
        for pair in pairs.split(' ') {
            let mut both = pair.chars().map(|c| draw(c, w, h, light).unwrap().data);
            let (a, b) = (both.next().unwrap(), both.next().unwrap());
            for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
                let (mx, my) = if across { (w - 1 - x, y) } else { (x, h - 1 - y) };
                let (one, other) = (a[(y * w + x) as usize], b[(my * w + mx) as usize]);
                assert!(one.abs_diff(other) <= 24, "{pair:?} at {x} {y}: {one} {other}");
            }
        }
    }
}
