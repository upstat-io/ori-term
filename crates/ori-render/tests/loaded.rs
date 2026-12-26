//! Characters that a program loads, as they come through the terminal: soft fonts and the
//! outlines of the Glyph Protocol.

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
use ori_vt::cell::LineSize;
use ori_vt::grid::Size;
use std::rc::Rc;
use steps::assert_same;

/// The sizes of text on screens of one, of one and a quarter and of twice the pixels.
const SIZES: [f32; 3] = [16.0, 20.0, 32.0];
const LOOKS: [CursorLook; 4] = [CursorLook::Block, CursorLook::Hollow, CursorLook::Underline, CursorLook::Bar];
const GROUND: [u8; 4] = [0x12, 0x12, 0x16, 255];
const INK: [u8; 4] = [0xe6, 0xe6, 0xe6, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

/// All dots of `!`, and those of the left half for `"`.
const FONT: &str = "\x1bP1;1;0;10;0;2;12;0{ @~~~~~~~~~~/~~~~~~~~~~;~~~~~/~~~~~\x1b\\";
const SOFT: &str = "\x1b( @";
const PLAIN: &str = "\x1b(B";

fn load(cp: u32, keys: &str, outline: &str) -> String {
    format!("\x1b_25a1;r;cp={cp:x};reply=0;fmt=vg;{keys};{outline}\x1b\\")
}

/// One that fills its cell, in the colour of the text or in its own.
fn full(cp: u32, keys: &str, color: &str) -> String {
    load(cp, &format!("vb=0,0,1,1;fit=stretch;{keys}"), &format!("fill=nonzero,{color}:M0 0h1v1h-1z"))
}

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
        let mut stage = Self { renderer, text, cells, screen: Screen::default(), terminal: Terminal::new(Size { rows, columns }, 100), gpu };
        stage.feed(output);
        stage
    }

    fn feed(&mut self, output: &str) {
        self.terminal.advance(output.as_bytes());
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

    /// The colour in the middle of a cell, a quarter of it from its left.
    fn at(&self, shot: &Shot, row: usize, column: usize) -> [u8; 4] {
        let (x, y) = (column as i32 * self.cells.width + self.cells.width / 4, row as i32 * self.cells.height + self.cells.height / 2);
        shot.at(x as u32, y as u32)
    }

    fn row(&self, shot: &Shot, row: usize) -> Vec<[u8; 4]> {
        (0..self.terminal.grid().size().columns).map(|column| self.at(shot, row, column)).collect()
    }
}

#[test]
fn a_soft_font_fills_its_cells_as_a_full_block_does() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        let mut soft = Stage::new(size, (2, 8), &format!("{FONT}a{SOFT}!!!{PLAIN}b\r\n\x1b[31m{SOFT}!!"));
        let mut blocks = Stage::new(size, (2, 8), "a███b\r\n\x1b[31m██");
        assert!(soft.plain().pixels == blocks.plain().pixels, "{size}");
        soft.feed("\x1b[H\x1b[2J\x1b[m\"\"");
        let shot = soft.plain();
        let (y, width) = (soft.cells.height as u32 / 2, soft.cells.width as u32);
        assert_eq!([0, width - 1, width, 2 * width - 1].map(|x| shot.at(x, y)), [INK, GROUND, INK, GROUND]);
    }
}

#[test]
fn colours_follow_the_text_or_are_its_own() {
    if alone::is_missing() {
        return;
    }
    let output = [full(0x100000, "", "fg"), full(0x100001, "", "#ff0000"), "\x1b[34m\u{100000}\u{100001}\x1b[7m\u{100000}\u{100001}\x1b[m\u{100000} \x1b[8m\u{100000}".to_owned()].concat();
    let mut stage = Stage::new(16.0, (1, 8), &output);
    let shot = stage.plain();
    let blue = stage.at(&shot, 0, 0);
    assert!(blue[2] > blue[0] && blue[2] > 100, "{blue:?}");
    assert_eq!(stage.row(&shot, 0), [blue, RED, GROUND, RED, INK, GROUND, GROUND, GROUND]);
    // Under a cursor and in a selection too.
    let cursor = |look| Some(Cursor { line: 0, column: 4, look });
    let shot = stage.shoot(&[], cursor(CursorLook::Block));
    assert_eq!(stage.at(&shot, 0, 4), GROUND);
    let mark = Mark { line: 0, columns: 0..5, text: Some([1, 2, 3]), back: Some([60, 80, 130]), under: None };
    let shot = stage.shoot(&[mark], None);
    assert_eq!(stage.row(&shot, 0)[..5], [[1, 2, 3, 255], RED, [1, 2, 3, 255], RED, [1, 2, 3, 255]]);
}

#[test]
fn what_was_printed_stays_when_another_is_loaded() {
    if alone::is_missing() {
        return;
    }
    let mut stage = Stage::new(16.0, (4, 4), &format!("{}{FONT}$ \u{100000}{SOFT}!{PLAIN}\r\n", full(0x100000, "", "#ff0000")));
    let before = stage.plain();
    assert_eq!(stage.row(&before, 0)[2..], [RED, INK]);
    stage.feed(&format!("{}\x1bP1;1;0;10;0;2;12;0{{ @?\x1b\\", full(0x100000, "", "#00ff00")));
    assert!(stage.plain().pixels == before.pixels);
    stage.feed(&format!("$ \u{100000}{SOFT}!{PLAIN}\r\n"));
    let after = stage.plain();
    assert_eq!((stage.row(&after, 0), &stage.row(&after, 1)[2..]), (stage.row(&before, 0), &[[0, 255, 0, 255], GROUND][..]));
    stage.feed("\x1b_25a1;c\x1b\\");
    assert!(stage.plain().pixels == after.pixels);
}

#[test]
fn one_made_for_two_cells_never_covers_what_stands_there() {
    if alone::is_missing() {
        return;
    }
    let wide = full(0x100000, "width=2", "#ff0000");
    let mut stage = Stage::new(16.0, (1, 9), &format!("{wide}\u{100000} \u{100000}█\u{100000}\u{100000} █\u{100000}"));
    let shot = stage.plain();
    assert_eq!(stage.row(&shot, 0), [RED, RED, RED, INK, RED, RED, RED, INK, RED]);
}

/// Every kind there is, in 16 columns, among letters and under lines.
fn kinds() -> String {
    let icon = load(0x100000, "vb=0,0,24,24", "stroke=2,fg:M12 2A10 10 0 1 0 22 12M5 5l3 3");
    let mixed = load(0x100001, "vb=0,0,24,24;width=2", "clip=1,nonzero:M12 2a10 10 0 1 0 .01 0z|fill=nonzero,lin(0 0 24 24 / 0 #ff8800 / 1 #0044ff80):M0 0h24v24h-24z|stroke=1.5/miter/butt,fg:M6 12l4 4 8-8");
    format!("{icon}{mixed}{FONT}a\u{100000}->\u{100001} \x1b[4m\u{100000}b\x1b[m\x1b[9;33m\u{100001}\x1b[m{SOFT}!\"{PLAIN}\x1b[1;3m\u{100000}\x1b[m漢\u{100000}")
}

#[test]
fn card_and_processor_agree_on_every_kind() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        let mut stage = Stage::new(size, (1, 16), &kinds());
        let bare = stage.plain();
        for look in LOOKS {
            for column in [1, 4, 6, 11] {
                let shot = stage.shoot(&[], Some(Cursor { line: 0, column, look }));
                assert!(shot.pixels != bare.pixels, "{look:?} at {column}");
            }
        }
        let mark = Mark { line: 0, columns: 1..8, text: None, back: Some([60, 80, 130]), under: None };
        assert!(stage.shoot(&[mark], None).pixels != bare.pixels);
    }
}

#[test]
fn large_lines_have_them_as_large_as_their_letters() {
    if alone::is_missing() {
        return;
    }
    for size in SIZES {
        let mut halves = Stage::new(size, (2, 32), &format!("\x1b#3{}\r\n\x1b#4{}", kinds(), kinds()));
        let mut whole = Stage::new(size, (1, 16), &kinds());
        whole.cells = halves.cells.large(LineSize::Upper);
        assert!(halves.plain().pixels == whole.plain().pixels, "{size}");
        let mut wide = Stage::new(size, (1, 8), &format!("\x1b#6{FONT}{SOFT}!\""));
        let shot = wide.plain();
        assert_eq!(wide.row(&shot, 0), [INK, INK, INK, GROUND, GROUND, GROUND, GROUND, GROUND]);
    }
}
