//! Styles that hardly any program uses, and lines on the edges of cells.

mod alone;
mod apart;

use alone::Alone;
use apart::apart;
use ori_render::capture::Shot;
use ori_render::folds::Folds;
use ori_render::gpu::Renderer;
use ori_render::ori_font::{Antialias, Style};
use ori_render::quad::Rect;
use ori_render::screen::{Cursor, CursorLook, Mark, Screen, View};
use ori_render::software;
use ori_render::text::{Cells, Text, TextOptions};
use ori_render::wgpu;
use ori_vt::Terminal;
use ori_vt::grid::Size;
use std::ops::Range;
use std::rc::Rc;

const GROUND: [u8; 3] = [0x12, 0x12, 0x16];
const TEXT: [u8; 3] = [0xe6; 3];

struct Stage {
    renderer: Renderer,
    text: Text,
    cells: Cells,
    screen: Screen,
    terminal: Terminal,
    gpu: Rc<Alone>,
}

impl Stage {
    fn new(size: f32, output: &str) -> Self {
        let gpu = alone::gpu(|| {});
        let renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8Unorm);
        let text = Text::new(TextOptions { antialias: Antialias::Grey, ..Default::default() }, gpu.texture_limit());
        let cells = text.cells(size, 1.0);
        let mut terminal = Terminal::new(Size { rows: 3, columns: 8 }, 100);
        terminal.advance(output.as_bytes());
        Self { renderer, text, cells, screen: Screen::default(), terminal, gpu }
    }

    fn shoot(&mut self) -> Shot {
        self.shoot_with(&[], None)
    }

    /// What the card draws, which has to be what the processor does.
    fn shoot_with(&mut self, marks: &[Mark], cursor: Option<Cursor>) -> Shot {
        let grid = self.terminal.grid();
        let size = grid.size();
        let view = View { first: grid.number(0), part: 0.0, rows: size.rows, marks, folds: Folds::NONE, labels: &[], cursor, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
        self.screen.copy(&self.terminal, &view);
        self.screen.build(&mut self.text, &self.cells);
        let (width, height) = (size.columns as i32 * self.cells.width, size.rows as i32 * self.cells.height);
        let mut quads = Vec::new();
        self.screen.draw((0, 0), Rect { x: 0, y: 0, width, height }, 255, &mut quads);
        let size = (width as u32, height as u32);
        let card = self.renderer.capture(&self.gpu, size, &mut self.text, &quads, [0; 4], 0.0).unwrap();
        let processor = software::capture(size, &self.text, &quads);
        assert!(apart(&card, &processor) <= 1);
        card
    }

    fn at(&self, shot: &Shot, (row, column): (i32, i32), (x, y): (i32, i32)) -> [u8; 3] {
        let [r, g, b, _] = shot.at((column * self.cells.width + x) as u32, (row * self.cells.height + y) as u32);
        [r, g, b]
    }

    /// The columns and rows of pixels between which a cell of the first row has ink.
    fn ink(&self, shot: &Shot, column: i32) -> (Range<i32>, Range<i32>) {
        let Cells { width, height, .. } = self.cells;
        let inked = |x: i32, y: i32| self.at(shot, (0, column), (x, y)) != GROUND;
        let across: Vec<_> = (0..width).filter(|x| (0..height).any(|y| inked(*x, y))).collect();
        let down: Vec<_> = (0..height).filter(|y| (0..width).any(|x| inked(x, *y))).collect();
        (across[0]..across[across.len() - 1] + 1, down[0]..down[down.len() - 1] + 1)
    }
}

/// The sizes of text on screens of one, of one and a quarter and of twice the pixels.
const SIZES: [f32; 3] = [16.0, 20.0, 32.0];

#[test]
fn raised_and_lowered_letters_are_smaller_and_keep_to_their_cells() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        let mut s = Stage::new(size, "HHHH");
        let plain = s.shoot();
        s.terminal.advance(b"\rH\x1b[73mH\x1b[74mH\x1b[75mH");
        let shot = s.shoot();
        let [first, raised, lowered, last] = [0, 1, 2, 3].map(|c| s.ink(&shot, c));
        assert_eq!((&first, &last), (&s.ink(&plain, 0), &s.ink(&plain, 3)));
        for one in [&raised, &lowered] {
            assert!(one.0.len() < first.0.len() && one.1.len() < first.1.len(), "{size}: {one:?} beside {first:?}");
            // Still high enough to be read.
            assert!(one.1.len() >= 7, "{size}: {one:?}");
        }
        assert!(raised.1.start <= first.1.start && raised.1.end < first.1.end, "{size}: {raised:?} beside {first:?}");
        assert!(lowered.1.start > first.1.start && lowered.1.end > first.1.end, "{size}: {lowered:?} beside {first:?}");
    }
}

#[test]
fn letters_that_are_small_already_stay_as_they_are() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(9.0, "HgH");
    let plain = s.shoot();
    s.terminal.advance(b"\r\x1b[73mH\x1b[74mg\x1b[mH");
    assert!(plain.pixels == s.shoot().pixels);
}

/// Which pixels of a cell have the colour of text, if it has nothing but whole lines.
fn sides(s: &Stage, shot: &Shot, cell: (i32, i32)) -> u8 {
    let Cells { width, height, light, .. } = s.cells;
    let edges = [(1, 0..width, height - light..height), (2, width - light..width, 0..height), (4, 0..width, 0..light), (8, 0..light, 0..height)];
    let is_drawn = |xs: &Range<i32>, ys: &Range<i32>| xs.clone().all(|x| ys.clone().all(|y| s.at(shot, cell, (x, y)) == TEXT));
    let drawn: Vec<_> = edges.into_iter().filter(|(_, xs, ys)| is_drawn(xs, ys)).collect();
    for (x, y) in (0..width).flat_map(|x| (0..height).map(move |y| (x, y))) {
        let on_line = drawn.iter().any(|(_, xs, ys)| xs.contains(&x) && ys.contains(&y));
        assert_eq!(s.at(shot, cell, (x, y)), if on_line { TEXT } else { GROUND }, "{cell:?} at {x} {y}");
    }
    drawn.iter().map(|(edge, ..)| edge).sum()
}

#[test]
fn ruled_lines_stand_on_the_edges_of_their_cells() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        let mut s = Stage::new(size, "\x1b[15;2;3;1;3,r");
        let seen = |s: &mut Stage| {
            let shot = s.shoot();
            [0, 1, 2].map(|row| [0, 1, 2, 3, 4].map(|column| sides(s, &shot, (row, column))))
        };
        assert_eq!(seen(&mut s), [[0, 12, 4, 6, 0], [0, 8, 0, 2, 0], [0, 9, 1, 3, 0]]);
        // They go with their rows, and are not erased with the letters.
        s.terminal.advance(b"\x1b[3;1H\n\x1b[2J");
        assert_eq!(seen(&mut s), [[0, 8, 0, 2, 0], [0, 9, 1, 3, 0], [0; 5]]);
        s.terminal.advance(b"\x1b[8;2;1;1;2,s");
        assert_eq!(seen(&mut s), [[0, 0, 0, 2, 0], [0, 1, 1, 3, 0], [0; 5]]);
        s.terminal.advance(b"\x1b[,t");
        assert_eq!(seen(&mut s), [[0; 5]; 3]);
    }
}

#[test]
fn a_ruled_line_goes_over_letters_and_grounds() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(20.0, "\x1b[31;44m\u{2588}\u{2588}\x1b[m\x1b[4;1;1;1;1,r");
    let shot = s.shoot();
    let light = s.cells.light;
    assert_eq!(s.at(&shot, (0, 0), (0, 0)), TEXT);
    assert_eq!(s.at(&shot, (0, 0), (0, light)), s.at(&shot, (0, 1), (0, 0)));
}

#[test]
fn a_frame_stays_whole_around_text_that_runs_from_right_to_left() {
    if alone::is_missing() {
        return;
    }
    let frame = "\x1b[15;1;6;1;3,r";
    let mut empty = Stage::new(20.0, frame);
    let mut s = Stage::new(20.0, &format!("{frame}\r\n \u{5d0}\u{5d1}\u{5d2}"));
    let (empty, shot, Cells { width, height, light, .. }) = (empty.shoot(), s.shoot(), s.cells);
    for y in height..2 * height {
        for x in (0..light).chain(6 * width - light..8 * width) {
            assert_eq!(shot.at(x as u32, y as u32), empty.at(x as u32, y as u32), "{x} {y}");
        }
    }
    assert!(shot.pixels != empty.pixels);
}

#[test]
fn a_frame_goes_around_all_that_stand_together() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        let mut s = Stage::new(size, "\x1b[51m  \x1b[54m \x1b[51m \x1b[m");
        let shot = s.shoot();
        assert_eq!([0, 1, 2, 3, 4].map(|c| sides(&s, &shot, (0, c))), [13, 7, 0, 15, 0], "{size}");
    }
}

#[test]
fn a_circle_goes_around_each_letter_and_none_around_nothing() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        let mut s = Stage::new(size, "\x1b[52mi i\x1b[54mi");
        let shot = s.shoot();
        let Cells { width, height, light, .. } = s.cells;
        let whole = (0..width, 0..height);
        assert_eq!((s.ink(&shot, 0), s.ink(&shot, 2)), (whole.clone(), whole));
        // It is open at the corners.
        assert!([(0, 0), (width - 1, 0), (0, height - 1), (width - 1, height - 1)].iter().all(|p| s.at(&shot, (0, 0), *p) == GROUND), "{size}");
        assert_eq!(sides(&s, &shot, (0, 1)), 0);
        assert!(s.ink(&shot, 3).1.start > light);
    }
}

#[test]
fn ideograms_have_lines_below_and_above_and_a_mark_of_stress() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        let mut s = Stage::new(size, "\x1b[60m \x1b[61m \x1b[62m \x1b[63m \x1b[64m \x1b[65m \x1b[4m \x1b[21m ");
        let shot = s.shoot();
        let Cells { width, height, light, .. } = s.cells;
        let rows = |column: i32, x: i32| (0..height).filter(|y| s.at(&shot, (0, column), (x, *y)) == TEXT).collect::<Vec<_>>();
        // The lines below are where those of all text are.
        for x in 0..width {
            assert_eq!((rows(0, x), rows(1, x)), (rows(6, x), rows(7, x)), "{size}");
            assert_eq!(rows(2, x), (0..light).collect::<Vec<_>>());
            assert_eq!(rows(3, x), (0..light).chain(2 * light..3 * light).collect::<Vec<_>>());
            assert!(rows(5, x).is_empty());
        }
        assert_eq!((rows(4, 0), rows(4, width / 2)), (vec![], (0..2 * light).collect()));
    }
}

#[test]
fn the_ground_of_a_small_letter_fills_its_cell() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        for style in ["73", "74", "73;52", "51"] {
            let mut s = Stage::new(size, "...");
            s.terminal.advance(format!("\r\x1b[{style}m...\x1b[m").as_bytes());
            let line = s.terminal.grid().number(0);
            let mark = |column, back| Mark { line, columns: column..column + 1, text: None, back: Some(back), under: None };
            let backs = [[60, 80, 130], [230, 180, 60], TEXT];
            let shot = s.shoot_with(&[mark(0, backs[0]), mark(1, backs[1])], Some(Cursor { line, column: 2, look: CursorLook::Block }));
            // A dot and what is around it leave most of a cell free, and the ground that was there before nowhere.
            for (column, back) in backs.into_iter().enumerate() {
                let Cells { width, height, light, .. } = s.cells;
                let pixels: Vec<_> = (0..width * height).map(|i| s.at(&shot, (0, column as i32), (i % width, i / width))).collect();
                let filled = pixels.iter().filter(|p| **p == back).count();
                assert!(filled * 2 > pixels.len(), "{size} {style} {column}: {filled}");
                // Inside of a frame, all sides show it.
                let (near, far) = (light, [width - light - 1, height - light - 1]);
                for (x, y) in [(width / 2, near), (near, height / 3), (far[0], height / 3)] {
                    let ring = style.ends_with("52");
                    assert!(ring || s.at(&shot, (0, column as i32), (x, y)) == back, "{size} {style} {column} at {x} {y}");
                }
                assert!(column == 2 || !pixels.contains(&GROUND), "{size} {style} {column}");
            }
        }
    }
}

#[test]
fn black_letters_are_those_of_unicode_where_a_font_has_them() {
    if alone::is_missing() {
        return;
    }
    for (asked, shown) in [("\x1b[20mAbz 1\u{e9}", "\u{1d504}\u{1d51f}\u{1d537} 1\u{e9}"), ("\x1b[20mCHIRZ", "\u{212d}\u{210c}\u{2111}\u{211c}\u{2128}"), ("\x1b[20;1mAZaz", "\x1b[1m\u{1d56c}\u{1d585}\u{1d586}\u{1d59f}")] {
        let (mut plain, mut s, mut wanted) = (Stage::new(20.0, asked), Stage::new(20.0, asked), Stage::new(20.0, shown));
        plain.terminal.advance(b"\r\x1b[10m");
        plain.terminal.advance(asked.replace("\x1b[20", "\x1b[10").as_bytes());
        // Where no font has one, the letter is as any other. Whether one does hangs on the machine.
        let known = |c: char| c.is_ascii() || c == '\u{e9}' || c == '\x1b';
        let style = Style { bold: asked.contains(";1m"), italic: false };
        let all = shown.chars().filter(|c| !known(*c)).all(|c| s.text.has(c, style));
        let shot = s.shoot();
        assert!(shot.pixels == if all { wanted.shoot() } else { plain.shoot() }.pixels, "{shown}, in a font: {all}");
    }
}
