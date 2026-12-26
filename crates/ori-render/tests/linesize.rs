//! Lines whose letters are twice as wide, and twice as high.

mod alone;
mod steps;

use alone::Alone;
use ori_render::capture::Shot;
use ori_render::folds::Folds;
use ori_render::gpu::Renderer;
use ori_render::quad::Rect;
use ori_render::screen::{Cursor, CursorLook, Mark, Screen, View};
use ori_render::text::{Cells, Text, TextOptions};
use ori_render::wgpu;
use ori_vt::Terminal;
use ori_vt::cell::{LineSize, Underline};
use ori_vt::grid::Size;
use std::ops::Range;
use std::rc::Rc;
use steps::assert_same;

/// The sizes of text on screens of one, of one and a quarter and of twice the pixels.
const SIZES: [f32; 3] = [16.0, 20.0, 32.0];
const LOOKS: [CursorLook; 4] = [CursorLook::Block, CursorLook::Hollow, CursorLook::Underline, CursorLook::Bar];
const GROUND: [u8; 3] = [0x12, 0x12, 0x16];
/// Of nearly every kind that has a way of its own to be drawn, in 28 columns.
const KINDS: &str = "gÄ\x1b[1mb\x1b[3mi\x1b[m\x1b[4mu\x1b[4:3mc\x1b[m\x1b[9ms\x1b[m╔═╗░█漢🙂\x1b[7mr\x1b[m\x1b[51mf\x1b[52mo\x1b[m\x1b[20mZ\x1b[m\x1b[73m2\x1b[74m2\x1b[mسلام->";

struct Stage {
    renderer: Renderer,
    text: Text,
    cells: Cells,
    screen: Screen,
    terminal: Terminal,
    gpu: Rc<Alone>,
}

impl Stage {
    fn new(size: f32, (rows, columns): (usize, usize), output: &str) -> Self {
        let gpu = alone::gpu(|| {});
        let renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8Unorm);
        let text = Text::new(TextOptions::default(), gpu.texture_limit());
        let cells = text.cells(size, 1.0);
        let mut terminal = Terminal::new(Size { rows, columns }, 100);
        terminal.advance(output.as_bytes());
        Self { renderer, text, cells, screen: Screen::default(), terminal, gpu }
    }

    /// What the card draws, which has to be what the processor does.
    fn shoot(&mut self, marks: &[Mark], cursor: Option<Cursor>) -> Shot {
        let size = self.terminal.grid().size();
        let view = View { first: 0, part: 0.0, rows: size.rows, marks, folds: Folds::NONE, labels: &[], cursor, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
        self.screen.copy(&self.terminal, &view);
        self.screen.build(&mut self.text, &self.cells);
        let (width, height) = (size.columns as i32 * self.cells.width, size.rows as i32 * self.cells.height);
        let mut quads = Vec::new();
        self.screen.draw((0, 0), Rect { x: 0, y: 0, width, height }, 255, &mut quads);
        let size = (width as u32, height as u32);
        let card = self.renderer.capture(&self.gpu, size, &mut self.text, &quads, [0; 4], 0.0).unwrap();
        assert_same(&card, &self.text, &quads);
        card
    }

    fn plain(&mut self) -> Shot {
        self.shoot(&[], None)
    }
}

/// The columns and rows of pixels between which a part of a picture has ink.
fn ink(shot: &Shot, (across, down): (Range<i32>, Range<i32>)) -> (Range<i32>, Range<i32>) {
    let inked = |x: i32, y: i32| shot.at(x as u32, y as u32)[..3] != GROUND;
    let xs: Vec<_> = across.clone().filter(|x| down.clone().any(|y| inked(*x, y))).collect();
    let ys: Vec<_> = down.filter(|y| across.clone().any(|x| inked(x, *y))).collect();
    (xs[0]..xs[xs.len() - 1] + 1, ys[0]..ys[ys.len() - 1] + 1)
}

fn mark(line: u64, columns: Range<usize>) -> Mark {
    Mark { line, columns, text: None, back: Some([60, 80, 130]), under: Some(Underline::Single) }
}

#[test]
fn two_halves_make_a_line_of_letters_twice_as_large() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        let mut halves = Stage::new(size, (2, 56), &format!("\x1b#3{KINDS}\r\n\x1b#4{KINDS}"));
        // An ordinary line in cells of that size.
        let mut whole = Stage::new(size, (1, 28), KINDS);
        whole.cells = halves.cells.large(LineSize::Upper);
        assert!(halves.plain().pixels == whole.plain().pixels, "{size}");
        for look in LOOKS {
            // On a letter, on a frame, and on an ideogram, which is wider.
            for column in [0, 7, 12] {
                let cursors = |line| Some(Cursor { line, column, look });
                let large = whole.shoot(&[mark(0, 3..9)], cursors(0));
                let marks = [mark(0, 3..9), mark(1, 3..9)];
                let (upper, lower) = (halves.shoot(&marks, cursors(0)), halves.shoot(&marks, cursors(1)));
                let seam = large.pixels.len() / 2;
                assert!(upper.pixels[..seam] == large.pixels[..seam], "{size}: {look:?} at {column}");
                assert!(lower.pixels[seam..] == large.pixels[seam..], "{size}: {look:?} at {column}");
            }
        }
    }
}

#[test]
fn a_wide_line_has_letters_as_high_as_any() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        let mut s = Stage::new(size, (2, 16), "HgÄ漢\x1b[3mk\x1b[m\r\n\x1b#6HgÄ漢\x1b[3mk\x1b[m");
        let shot = s.plain();
        let Cells { width, height, .. } = s.cells;
        for (column, columns) in [(0, 1), (1, 1), (2, 1), (3, 2), (5, 1)] {
            let (plain, wide) = (ink(&shot, (column * width..(column + columns) * width, 0..height)), ink(&shot, (2 * column * width..2 * (column + columns) * width, height..2 * height)));
            assert_eq!((wide.1.start - height, wide.1.end - height), (plain.1.start, plain.1.end), "{size}: {column}");
            let apart = (wide.0.len() as i32 - 2 * plain.0.len() as i32).abs();
            assert!(apart <= 3, "{size}: {column} is {:?} beside {:?}", wide.0, plain.0);
        }
    }
}

#[test]
fn an_emoji_keeps_its_shape_in_the_middle_of_a_wide_line() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        let mut s = Stage::new(size, (2, 8), "🙂\r\n\x1b#6🙂");
        let shot = s.plain();
        let Cells { width, height, .. } = s.cells;
        let (plain, wide) = (ink(&shot, (0..2 * width, 0..height)), ink(&shot, (0..4 * width, height..2 * height)));
        assert_eq!((wide.0.len(), wide.1.len()), (plain.0.len(), plain.1.len()), "{size}");
        let (before, after) = (wide.0.start, 4 * width - wide.0.end);
        assert!((before - after).abs() <= 2, "{size}: {before} before and {after} after");
    }
}

#[test]
fn frames_of_wide_lines_meet() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(20.0, (3, 8), "\x1b#6┌─┐\r\n\x1b#6│ │\r\n\x1b#6└─┘");
    let shot = s.plain();
    let Cells { width, height, light, .. } = s.cells;
    let upright = |x: i32| (height..2 * height).all(|y| shot.at(x as u32, y as u32)[..3] != GROUND);
    let lines: Vec<_> = (0..6 * width).filter(|x| upright(*x)).collect();
    assert_eq!(lines.len() as i32, 2 * light);
    let level = |y: i32| (lines[0]..lines[lines.len() - 1]).all(|x| shot.at(x as u32, y as u32)[..3] != GROUND);
    assert_eq!((0..height).filter(|y| level(*y)).count() as i32, light);
    for x in [lines[0], lines[lines.len() - 1]] {
        let (first, last) = ((0..height).find(|y| level(*y)).unwrap(), (2 * height..3 * height).find(|y| level(*y)).unwrap());
        assert!((first..=last).all(|y| shot.at(x as u32, y as u32)[..3] != GROUND));
    }
}

#[test]
fn a_column_that_is_left_over_shows_the_ground() {
    if alone::is_missing() {
        return;
    }
    for (sort, line) in [3, 4, 6].iter().zip(0..) {
        let mut s = Stage::new(16.0, (3, 7), &format!("{}\x1b#{sort}\x1b[41m███", "\r\n".repeat(line)));
        let shot = s.plain();
        let Cells { width, height, .. } = s.cells;
        let red = |x: i32, y: i32| shot.at(x as u32, y as u32)[..3] != GROUND;
        for y in 0..3 * height {
            let own = y / height == line as i32;
            assert!((0..7 * width).all(|x| red(x, y) == (own && x < 6 * width)), "{sort} at {y}");
        }
    }
}

#[test]
fn ruled_lines_go_around_large_cells() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(16.0, (2, 8), "\x1b#3\r\n\x1b#4\x1b[15;2;1;1;2,r");
    let shot = s.plain();
    let Cells { width, height, light, .. } = s.cells;
    assert_eq!(ink(&shot, (0..8 * width, 0..2 * height)).0, 2 * width..4 * width);
    // Each half has the side of its cell that it shows.
    let level = |y: i32| (2 * width..4 * width).all(|x| shot.at(x as u32, y as u32)[..3] != GROUND);
    let levels: Vec<_> = (0..2 * height).filter(|y| level(*y)).collect();
    assert_eq!(levels, (0..2 * light).chain(2 * height - 2 * light..2 * height).collect::<Vec<_>>());
}

#[test]
fn a_place_on_the_screen_leads_to_the_letter_that_is_shown_there() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(16.0, (2, 9), "abcdefghi\r\n\x1b#6abcd");
    s.plain();
    let of = |row, x| s.screen.under(row, x, 10);
    assert_eq!([0, 4, 5, 14, 89].map(|x| of(0, x)), [(0, false), (0, false), (0, true), (1, false), (8, true)]);
    assert_eq!([0, 9, 10, 20, 79].map(|x| of(1, x)), [(0, false), (0, false), (0, true), (1, false), (3, true)]);
    // Beyond the last, where no letter fits.
    assert_eq!((of(0, 200), of(1, 80)), ((8, true), (3, true)));
    assert_eq!((s.screen.breadth(0), s.screen.breadth(1)), (1, 2));
}

#[test]
fn a_line_changes_its_size_and_back() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(16.0, (1, 12), "text");
    let first = s.plain();
    for sort in [3, 4, 6] {
        s.terminal.advance(format!("\x1b#{sort}").as_bytes());
        assert!(s.plain().pixels != first.pixels);
    }
    s.terminal.advance(b"\x1b#5");
    assert!(s.plain().pixels == first.pixels);
}
