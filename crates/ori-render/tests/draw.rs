//! Bytes in, pixels out, on the real GPU.

mod alone;
mod apart;

use alone::Alone;
use apart::apart;
use ori_render::capture::Shot;
use ori_render::folds::Folds;
use ori_render::gpu::Renderer;
use ori_render::ori_font::{Antialias, Style};
use ori_render::quad::{Quad, Rect};
use ori_render::screen::{Cursor, CursorLook, Mark, Screen, View};
use ori_render::software;
use ori_render::text::{Cells, Text, TextOptions};
use ori_render::wgpu;
use ori_vt::Terminal;
use ori_vt::grid::Size;
use std::rc::Rc;

struct Stage {
    renderer: Renderer,
    text: Text,
    cells: Cells,
    screen: Screen,
    terminal: Terminal,
    gpu: Rc<Alone>,
}

const GROUND: [u8; 3] = [0x12, 0x12, 0x16];
const TEXT: [u8; 3] = [0xe6; 3];

fn at(shot: &Shot, x: i32, y: i32) -> [u8; 3] {
    let [r, g, b, _] = shot.at(x as u32, y as u32);
    [r, g, b]
}

impl Stage {
    fn new(rows: usize, columns: usize, options: TextOptions) -> Self {
        Self::drawing(rows, columns, options, wgpu::TextureFormat::Rgba8Unorm)
    }

    fn drawing(rows: usize, columns: usize, options: TextOptions, format: wgpu::TextureFormat) -> Self {
        let gpu = alone::gpu(|| {});
        let renderer = Renderer::new(&gpu, format);
        let text = Text::new(options, gpu.texture_limit());
        let cells = text.cells(16.0, 1.0);
        Self { renderer, text, cells, screen: Screen::default(), terminal: Terminal::new(Size { rows, columns }, 100), gpu }
    }

    fn shoot(&mut self, look: Option<CursorLook>, marks: &[Mark]) -> Shot {
        self.shoot_with(look, marks, |_, _, _| {})
    }

    /// The same with more drawn on top.
    fn shoot_with(&mut self, look: Option<CursorLook>, marks: &[Mark], more: impl FnOnce(&mut Text, &Cells, &mut Vec<Quad>)) -> Shot {
        let (grid, point) = (self.terminal.grid(), self.terminal.cursor());
        let size = grid.size();
        let cursor = look.map(|look| Cursor { line: grid.number(point.row), column: point.column, look });
        let view = View { first: grid.number(0), part: 0.0, rows: size.rows, marks, folds: Folds::NONE, labels: &[], cursor, extra: look, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
        self.screen.copy(&self.terminal, &view);
        self.screen.build(&mut self.text, &self.cells);
        let (width, height) = (size.columns as i32 * self.cells.width, size.rows as i32 * self.cells.height);
        let mut quads = Vec::new();
        self.screen.draw((0, 0), Rect { x: 0, y: 0, width, height }, 255, &mut quads);
        more(&mut self.text, &self.cells, &mut quads);
        self.renderer.capture(&self.gpu, (width as u32, height as u32), &mut self.text, &quads, [0; 4], 0.0).unwrap()
    }

    fn cell(&self, shot: &Shot, row: i32, column: i32) -> Vec<[u8; 3]> {
        let Cells { width, height, .. } = self.cells;
        (0..width * height).map(|i| at(shot, column * width + i % width, row * height + i / width)).collect()
    }
}

#[test]
fn colours_and_lines_reach_the_screen_exactly() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(3, 8, TextOptions::default());
    s.terminal.advance("\x1b[48;2;10;20;30m \x1b[0m█\x1b[38;2;200;100;50m▄\x1b[0m\r\n│\r\n│".as_bytes());
    let shot = s.shoot(None, &[]);
    assert!(s.cell(&shot, 0, 0).iter().all(|p| *p == [10, 20, 30]));
    assert!(s.cell(&shot, 0, 1).iter().all(|p| *p == TEXT));
    let half = s.cell(&shot, 0, 2);
    assert_eq!((half[0], half[half.len() - 1]), (GROUND, [200, 100, 50]));
    assert!(s.cell(&shot, 0, 5).iter().all(|p| *p == GROUND));
    let line: Vec<i32> = (0..s.cells.width).filter(|x| at(&shot, *x, s.cells.height) == TEXT).collect();
    assert_eq!(line.len(), s.cells.light as usize);
    // Unbroken from one row to the next.
    assert!((s.cells.height..3 * s.cells.height).all(|y| at(&shot, line[0], y) == TEXT));
}

#[test]
fn a_reused_line_looks_the_same_as_a_fresh_one() {
    if alone::is_missing() {
        return;
    }
    let text = "one \x1b[1mtwo\x1b[0m -> \x1b[4:3;58;5;1mthree\x1b[0m é 漢字 \x1b[7mfour\x1b[0m\r\n".repeat(9);
    let mut kept = Stage::new(5, 40, TextOptions::default());
    for line in text.split_inclusive('\n') {
        kept.terminal.advance(line.as_bytes());
        kept.shoot(Some(CursorLook::Block), &[]);
    }
    let mut fresh = Stage::new(5, 40, TextOptions::default());
    fresh.terminal.advance(text.as_bytes());
    let (kept, fresh) = (kept.shoot(Some(CursorLook::Bar), &[]), fresh.shoot(Some(CursorLook::Bar), &[]));
    assert!(kept.pixels == fresh.pixels);
}

#[test]
fn the_cursor_and_marks_recolour_only_their_cells() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(2, 6, TextOptions::default());
    s.terminal.advance("ab漢\x1b[1;4H".as_bytes());
    let plain = s.shoot(None, &[]);
    let line = s.terminal.grid().number(0);
    let marked = s.shoot(Some(CursorLook::Block), &[Mark { line, columns: 0..1, text: None, back: Some([1, 2, 3]), under: None }]);
    assert!(s.cell(&marked, 0, 0).contains(&[1, 2, 3]));
    assert_eq!(s.cell(&marked, 0, 1), s.cell(&plain, 0, 1));
    // The cursor stands on the right half, and covers the left one too.
    for half in [2, 3] {
        assert!(s.cell(&marked, 0, half)[0] == TEXT && s.cell(&plain, 0, half)[0] == GROUND);
    }
    assert!(s.cell(&marked, 0, 4).iter().chain(&s.cell(&marked, 1, 0)).all(|p| *p == GROUND));
}

#[test]
fn other_cursors_look_like_the_first_or_as_the_program_says() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(2, 8, TextOptions::default());
    s.terminal.advance("\x1b[38;2;200;100;50m█世\x1b[0m\x1b[2;8H\x1b[>29;2:1:1:1:3:2:8 q".as_bytes());
    let block = s.shoot(Some(CursorLook::Block), &[]);
    let own = s.cell(&block, 1, 7);
    // The same colour, over both halves of a wide letter, and none twice in one place.
    assert!(own.iter().all(|p| *p == TEXT));
    assert!(s.cell(&block, 0, 0).iter().all(|p| *p == GROUND));
    assert!([1, 2].iter().all(|c| s.cell(&block, 0, *c).contains(&TEXT)));
    let bar = s.shoot(Some(CursorLook::Bar), &[]);
    assert_eq!(s.cell(&bar, 0, 3), s.cell(&bar, 1, 3));
    assert_eq!((s.cell(&bar, 0, 0)[0], s.cell(&bar, 1, 7)[0]), (TEXT, TEXT));
    // In its own colours, exchanged with those of the cell, and hollow without the keyboard.
    s.terminal.advance(b"\x1b[>1;2:2:2 q\x1b[>40;2:1:2:3 q");
    let shot = s.shoot(Some(CursorLook::Bar), &[]);
    assert!(s.cell(&shot, 1, 1).iter().all(|p| *p == [1, 2, 3]));
    s.terminal.advance(b"\x1b[>1;2:1:1 q\x1b[>40;1 q");
    let shot = s.shoot(Some(CursorLook::Bar), &[]);
    assert!(s.cell(&shot, 0, 0).iter().all(|p| *p == GROUND));
    assert!(s.cell(&shot, 1, 1).iter().all(|p| *p == TEXT));
    let shot = s.shoot(Some(CursorLook::Hollow), &[]);
    let cell = s.cell(&shot, 1, 1);
    assert_eq!((cell[0], cell[(s.cells.height / 2 * s.cells.width + s.cells.width / 2) as usize]), (TEXT, GROUND));
    // They blink with the first, and are gone when the program takes them away.
    let shot = s.shoot(None, &[]);
    assert!(s.cell(&shot, 1, 1).iter().all(|p| *p == GROUND));
    s.terminal.advance(b"\x1b[>0;4 q");
    let shot = s.shoot(Some(CursorLook::Bar), &[]);
    assert!(s.cell(&shot, 1, 1).iter().all(|p| *p == GROUND));
}

#[test]
fn a_view_between_lines_is_the_same_text_further_up() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(4, 12, TextOptions::default());
    for n in 0..9 {
        s.terminal.advance(format!("\x1b[4{}mline {n}\x1b[0m |g_\r\n", n % 7 + 1).as_bytes());
    }
    let (height, end) = (s.cells.height, s.terminal.grid().number(0));
    let mut shoot = |first: u64, part: f64| {
        let view = View { first, part, rows: 4, marks: &[], folds: Folds::NONE, labels: &[], cursor: None, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
        assert!(s.screen.copy(&s.terminal, &view));
        s.screen.build(&mut s.text, &s.cells);
        assert!(!s.screen.copy(&s.terminal, &view));
        let mut quads = Vec::new();
        s.screen.draw((0, 5), Rect { x: 0, y: 0, width: 12 * s.cells.width, height: 4 * height + 10 }, 255, &mut quads);
        software::capture((12 * s.cells.width as u32, 4 * height as u32 + 10), &s.text, &quads)
    };
    let first = end - 3;
    let (whole, next) = (shoot(first, 0.0), shoot(first + 1, 0.0));
    for hidden in [1, height / 2, height - 1] {
        let between = shoot(first, hidden as f64 / height as f64);
        for y in 0..4 * height {
            let (shot, row) = if y + hidden < 4 * height { (&whole, y + hidden) } else { (&next, y + hidden - height) };
            // What reaches from one line into the next is cut only at the edges.
            assert!((0..whole.width as i32).all(|x| at(&between, x, 5 + y) == at(shot, x, 5 + row)), "row {y} with {hidden} hidden");
        }
        // The padding stays empty.
        assert!((0..5).chain(4 * height + 5..4 * height + 10).all(|y| (0..whole.width as i32).all(|x| at(&between, x, y) == GROUND)));
    }
}

#[test]
fn a_view_with_folds_looks_as_if_their_lines_had_never_been_printed() {
    if alone::is_missing() {
        return;
    }
    const SQUARE: &str = "\x1b_Ga=T,f=24,s=4,v=4,c=2,r=2,C=1,q=2;";
    let picture = |red: u8| format!("{SQUARE}{}\x1b\\", if red == 0 { "AAD/".repeat(16) } else { "/wAA".repeat(16) });
    let (first, last) = (format!("$ a\r\n{}\r\n\r\n$ b\r\n", picture(1)), format!("$ c\r\n{}\r\n\r\nend", picture(1)));
    // What goes has a picture too, and rows of its own colour.
    let gone = format!("one\r\n\x1b[42mtwo\x1b[0m\r\n{}\r\n\r\nthree\r\n", picture(0));
    let mut s = Stage::new(8, 12, TextOptions::default());
    s.terminal.advance(format!("{first}{gone}{last}").as_bytes());
    let mut plain = Stage::new(8, 12, TextOptions::default());
    plain.terminal.advance(format!("{first}\x1b[2m▸ 5 lines\x1b[0m\r\n{last}").as_bytes());
    let folds = Folds::new(Some(4..9));
    let shoot = |s: &mut Stage, first: u64, folds: &Folds| {
        let view = View { first, part: 0.0, rows: 8, marks: &[], folds, labels: &[], cursor: None, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
        s.screen.copy(&s.terminal, &view);
        s.screen.build(&mut s.text, &s.cells);
        assert!(!s.screen.copy(&s.terminal, &view));
        let (width, height) = (12 * s.cells.width, 8 * s.cells.height);
        let mut quads = Vec::new();
        s.screen.draw((0, 0), Rect { x: 0, y: 0, width, height }, 255, &mut quads);
        software::capture((width as u32, height as u32), &s.text, &quads)
    };
    // Up, down and back, so that lines kept from before are put to other rows.
    for top in [1, 0, 1, 0] {
        assert!(shoot(&mut s, top, &folds).pixels == shoot(&mut plain, top, Folds::NONE).pixels, "from {top}");
        assert!(shoot(&mut s, top, Folds::NONE).pixels != shoot(&mut plain, top, Folds::NONE).pixels);
    }
}

#[test]
fn drawing_without_a_gpu_gives_the_same_picture() {
    if alone::is_missing() {
        return;
    }
    for antialias in [Antialias::Subpixel, Antialias::Grey] {
        let mut s = Stage::new(4, 30, TextOptions { antialias, ..Default::default() });
        s.terminal.advance("\x1b[31mred \x1b[1;34mblue \x1b[48;5;3m漢字\x1b[0m ▟▙░ \x1b[4:3mwave\x1b[0m 🦀👩‍💻\r\n~/projects $ ls".as_bytes());
        let on_gpu = s.shoot(Some(CursorLook::Hollow), &[]);
        let mut quads = Vec::new();
        s.screen.draw((0, 0), Rect { x: 0, y: 0, width: on_gpu.width as i32, height: on_gpu.height as i32 }, 255, &mut quads);
        let without = software::capture((on_gpu.width, on_gpu.height), &s.text, &quads);
        let apart = apart(&on_gpu, &without);
        assert!(apart <= 1 || !s.gpu.subpixel, "{antialias:?} differs by {apart}");
    }
}

#[test]
fn subpixel_text_gives_each_channel_its_own_edge() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(1, 4, TextOptions { antialias: Antialias::Subpixel, ..Default::default() });
    s.terminal.advance(b"/ab");
    let shot = s.shoot(None, &[]);
    let fringe = s.cell(&shot, 0, 0).iter().filter(|[r, _, b]| r.abs_diff(*b) > 20).count();
    assert_eq!(fringe > 0, s.gpu.subpixel);
}

#[test]
fn a_picture_is_the_same_whatever_order_the_window_keeps_its_bytes_in() {
    if alone::is_missing() {
        return;
    }
    let text = "\x1b[31mred \x1b[1;34mblue \x1b[48;5;3m漢字\x1b[0m ▟▙ \x1b[4:3mwave";
    let [a, b] = [wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Bgra8Unorm].map(|format| {
        let mut s = Stage::drawing(2, 30, TextOptions::default(), format);
        s.terminal.advance(text.as_bytes());
        s.shoot(Some(CursorLook::Block), &[])
    });
    assert!(a == b);
    // The file holds what was drawn.
    let file = a.png().unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(file)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut pixels).unwrap();
    assert!(pixels == a.pixels);
}

/// A command of the kitty graphics protocol, with its pixels in base 64.
fn picture(keys: &str, pixels: &[[u8; 4]]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut data = String::new();
    for three in pixels.as_flattened().chunks(3) {
        let bits = three.iter().chain([&0; 2]).take(3).fold(0u32, |bits, b| bits << 8 | *b as u32);
        (0..=three.len()).for_each(|i| data.push(LETTERS[(bits >> (18 - 6 * i) & 63) as usize] as char));
    }
    format!("\x1b_G{keys};{data}\x1b\\")
}

#[test]
fn a_picture_is_shown_texel_for_pixel_and_layered_as_asked() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(3, 8, TextOptions::default());
    let (width, height) = (s.cells.width, s.cells.height);
    s.terminal.resize(Size { rows: 3, columns: 8 }, (width as u16, height as u16));
    let pixels: Vec<[u8; 4]> = (0..15).map(|i| [i * 10, 255 - i * 10, 7, 255]).collect();
    s.terminal.advance(picture("a=T,i=1,p=1,s=5,v=3,C=1,X=2,Y=1", &pixels).as_bytes());
    let shot = s.shoot(None, &[]);
    for (i, [r, g, b, _]) in pixels.iter().enumerate() {
        assert_eq!(at(&shot, 2 + i as i32 % 5, 1 + i as i32 / 5), [*r, *g, *b]);
    }
    assert_eq!([at(&shot, 7, 1), at(&shot, 1, 1), at(&shot, 2, 4), at(&shot, 2, 0)], [GROUND; 4]);

    // A cell full of text, one with a coloured ground and a plain one, all with a
    // picture at each depth.
    for (z, seen) in [(1, [true, true, true]), (-1, [false, true, true]), (-2_000_000_000, [false, false, true])] {
        let mut s = Stage::new(1, 4, TextOptions::default());
        s.terminal.resize(Size { rows: 1, columns: 4 }, (width as u16, height as u16));
        s.terminal.advance("█\x1b[41m \x1b[0m\x1b[H".as_bytes());
        let size = (3 * width * height) as usize;
        s.terminal.advance(picture(&format!("a=T,i=1,s={},v={height},C=1,z={z}", 3 * width), &vec![[1, 2, 3, 255]; size]).as_bytes());
        let shot = s.shoot(None, &[]);
        assert_eq!([0, 1, 2].map(|c| s.cell(&shot, 0, c).iter().all(|p| *p == [1, 2, 3])), seen, "{z}");
    }
}

#[test]
fn pictures_look_the_same_without_a_gpu_and_leave_nothing_behind() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(6, 20, TextOptions::default());
    s.terminal.resize(Size { rows: 6, columns: 20 }, (s.cells.width as u16, s.cells.height as u16));
    let pixels: Vec<[u8; 4]> = (0..60 * 50u32).map(|i| [(i * 7) as u8, (i / 60 * 5) as u8, (i * 31) as u8, i as u8]).collect();
    s.terminal.advance("text \x1b[42mbehind\x1b[0m and before\x1b[2;3H".as_bytes());
    s.terminal.advance(picture("a=T,i=1,s=60,v=50,C=1", &pixels).as_bytes());
    s.terminal.advance(b"\x1b[1;1H\x1b_Ga=p,i=1,p=2,c=17,r=5,z=-1,C=1\x1b\\\x1b[5;12H\x1b_Ga=p,i=1,p=3,c=4,C=1\x1b\\");
    let on_gpu = s.shoot(None, &[]);
    let mut quads = Vec::new();
    s.screen.draw((0, 0), Rect { x: 0, y: 0, width: on_gpu.width as i32, height: on_gpu.height as i32 }, 255, &mut quads);
    let without = software::capture((on_gpu.width, on_gpu.height), &s.text, &quads);
    let apart = apart(&on_gpu, &without);
    // Where one clear picture lies over another, both roundings add up.
    assert!(apart <= 2, "differs by {apart}");
    assert!(!s.text.pictures().is_empty());
    s.terminal.advance(b"\x1b_Ga=d,d=A\x1b\\");
    s.shoot(None, &[]);
    assert!(s.text.pictures().is_empty());
}

#[test]
fn a_picture_cut_off_at_a_margin_and_one_too_tall_show_the_right_rows() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(6, 6, TextOptions::default());
    let (width, height) = (s.cells.width, s.cells.height);
    s.terminal.resize(Size { rows: 6, columns: 6 }, (width as u16, height as u16));
    // Each row of cells has a colour of its own.
    let rows = |count: i32| -> Vec<[u8; 4]> { (0..count * height * width).map(|i| [(i / width / height) as u8 + 50, 0, 0, 255]).collect() };
    let column = |shot: &Shot| (0..6).map(|r| at(shot, 0, r * height)[0]).collect::<Vec<_>>();
    s.terminal.advance(b"\x1b[2;1H");
    s.terminal.advance(picture(&format!("a=T,i=1,s={width},v={},C=1", 3 * height), &rows(3)).as_bytes());
    s.terminal.advance(b"\x1b[2;5r\x1b[5;1H\n\x1b[r");
    let shot = s.shoot(None, &[]);
    let ground = GROUND[0];
    assert_eq!(column(&shot), [ground, 51, 52, ground, ground, ground]);

    s.terminal.advance(b"\x1b[2J\x1b[H");
    let tall = 2100 / height + 5;
    s.terminal.advance(picture(&format!("a=T,i=2,s={width},v={}", tall * height), &rows(tall)).as_bytes());
    let shot = s.shoot(None, &[]);
    assert_eq!(column(&shot), (tall - 6..tall).map(|r| r as u8 + 50).collect::<Vec<_>>());
}

#[test]
fn letters_beside_a_joined_word_stay_in_their_cells_and_the_word_stays_whole() {
    if alone::is_missing() {
        return;
    }
    let before = "a_long_name_of_a_file_";
    // Devanagari, the same with marks, with a joiner and with a non-joiner, and Tamil.
    for word in ["नाम", "हिन्दी", "क्\u{200d}षमा", "क्\u{200c}षमा", "தமிழ்"] {
        let mut stage = Stage::new(1, 40, TextOptions::default());
        stage.terminal.advance(format!("{before}{word}").as_bytes());
        let end = stage.terminal.cursor().column;
        stage.terminal.advance(b".txt");
        let shot = stage.shoot(None, &[]);
        let mut apart = Stage::new(1, 40, TextOptions::default());
        apart.terminal.advance(format!("{before}\x1b[1;{}H.txt", end + 1).as_bytes());
        let (text, ground) = ([TEXT[0], TEXT[1], TEXT[2], 255], [GROUND[0], GROUND[1], GROUND[2], 255]);
        let wanted = apart.shoot_with(None, &[], |t, cells, quads| t.word(cells, (word, Style::default(), false), before.len()..end, (text, ground), quads));
        assert!(end > before.len());
        for column in 0..40 {
            assert!(stage.cell(&shot, 0, column) == apart.cell(&wanted, 0, column), "column {column} beside {word:?}");
        }
    }
}

/// Which cells show anything, as a map of the screen.
fn inked(stage: &Stage, shot: &Shot) -> Vec<String> {
    let size = stage.terminal.grid().size();
    let ink = |row: usize, column: usize| if stage.cell(shot, row as i32, column as i32).iter().any(|p| *p != GROUND) { '#' } else { '.' };
    (0..size.rows).map(|r| (0..size.columns).map(|c| ink(r, c)).collect()).collect()
}

#[test]
fn text_of_another_size_fills_its_block_and_nothing_else() {
    if alone::is_missing() {
        return;
    }
    let mut stage = Stage::new(4, 8, TextOptions::default());
    stage.terminal.advance("\x1b]66;s=3;█\x07\x1b]66;n=1:d=2:w=1;██\x07\x1b]66;s=2:n=1:d=2:v=1:w=1;█\x07".as_bytes());
    let shot = stage.shoot(None, &[]);
    assert_eq!(inked(&stage, &shot), ["####....", "###.#...", "###.....", "........"]);
    // Whole in every row, with no seam between those.
    let full = |row, column| stage.cell(&shot, row, column).iter().all(|p| *p == TEXT);
    assert!((0..3).all(|row| (0..3).all(|column| full(row, column))));
    // Half as high, and side by side without a gap.
    let half = stage.cell(&shot, 0, 3);
    let (width, height) = (stage.cells.width as usize, stage.cells.height as usize);
    assert!(half[..width * (height / 2 - 1)].iter().all(|p| *p == TEXT) && half[width * (height / 2 + 1)..].iter().all(|p| *p == GROUND));
}

#[test]
fn large_letters_are_those_of_a_larger_font() {
    if alone::is_missing() {
        return;
    }
    let mut stage = Stage::new(3, 8, TextOptions::default());
    let (width, height) = (stage.cells.width, stage.cells.height);
    let ends = |shot: &Shot, rows: i32, width: i32| {
        let mut inked = (0..rows).filter(|y| (0..width).any(|x| at(shot, x, *y) != GROUND));
        (inked.next().unwrap(), inked.next_back().unwrap())
    };
    stage.terminal.advance(b"\x1b]66;s=2;a\x07");
    let large = ends(&stage.shoot(None, &[]), 2 * height, 2 * width);
    stage.terminal.advance(b"\x1b[H\x1b[2Ja");
    let small = ends(&stage.shoot(None, &[]), height, width);
    assert!((large.0 - 2 * small.0).abs() <= 2 && (large.1 - 2 * small.1).abs() <= 2, "{large:?} {small:?}");
}

#[test]
fn cursor_marks_and_lines_take_all_of_a_block() {
    if alone::is_missing() {
        return;
    }
    let mut stage = Stage::new(3, 6, TextOptions::default());
    stage.terminal.advance(b"x\x1b]66;s=2;-\x07\x1b[2;3H");
    let (left, right, bottom) = (stage.cells.width, 3 * stage.cells.width - 1, 2 * stage.cells.height - 1);
    for (look, wanted) in [
        (CursorLook::Block, [true; 4]),
        (CursorLook::Hollow, [true; 4]),
        (CursorLook::Underline, [false, false, true, true]),
        (CursorLook::Bar, [true, false, true, false]),
    ] {
        let shot = stage.shoot(Some(look), &[]);
        assert_eq!([(left, 0), (right, 0), (left, bottom), (right, bottom)].map(|(x, y)| at(&shot, x, y) != GROUND), wanted, "{look:?}");
        // No edge goes through the middle of it.
        let middle = (left + right) / 2;
        let edges = [0, stage.cells.height - 1, stage.cells.height, bottom].map(|y| at(&shot, middle, y) != GROUND);
        let along = [look != CursorLook::Underline && look != CursorLook::Bar, look == CursorLook::Block, look == CursorLook::Block, look != CursorLook::Bar];
        assert_eq!(edges, along, "{look:?}");
    }
    let (line, back) = (stage.terminal.grid().number(0), [0x20, 0x40, 0x80]);
    let shot = stage.shoot(None, &[Mark { line, columns: 1..3, text: None, back: Some(back), under: None }]);
    assert!([(0, 1), (0, 2), (1, 1), (1, 2)].iter().all(|(r, c)| stage.cell(&shot, *r, *c)[0] == back));
    assert_eq!(stage.cell(&shot, 1, 0)[0], GROUND);
    // One line under the text, and not one in every row.
    stage.terminal.advance(b"\x1b[H\x1b[2J\x1b[4m\x1b]66;s=2; \x07");
    let shot = stage.shoot(None, &[]);
    assert_eq!(inked(&stage, &shot), ["......", "##....", "......"]);
}

#[test]
fn text_of_other_sizes_looks_the_same_without_a_gpu() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(5, 14, TextOptions { antialias: Antialias::Grey, ..Default::default() });
    s.terminal.advance("\x1b[4:3;9;31m\x1b]66;s=3;Ag\x07\x1b[m\x1b]66;s=2:n=1:d=3:v=2:h=2:w=2;half\x07\x1b]66;s=2;🦀\x07".as_bytes());
    let on_gpu = s.shoot(Some(CursorLook::Hollow), &[]);
    let mut quads = Vec::new();
    s.screen.draw((0, 0), Rect { x: 0, y: 0, width: on_gpu.width as i32, height: on_gpu.height as i32 }, 255, &mut quads);
    let without = software::capture((on_gpu.width, on_gpu.height), &s.text, &quads);
    let apart = apart(&on_gpu, &without);
    assert!(apart <= 1, "differs by {apart}");
}

#[test]
fn pieces_of_a_line_join_without_gaps() {
    if alone::is_missing() {
        return;
    }
    for size in [14.0, 17.3, 21.0] {
        let mut stage = Stage::new(3, 30, TextOptions::default());
        stage.cells = stage.text.cells(size, 1.0);
        // Six letters at five sixths of twice the size are ten cells wide.
        stage.terminal.advance("\x1b]66;s=2:n=5:d=6:w=5;██████\x07".repeat(3).as_bytes());
        let shot = stage.shoot(None, &[]);
        assert!((0..30 * stage.cells.width).all(|x| at(&shot, x, 2) == TEXT), "{size}");
        // And of letters, each begins as far from the last as all others do.
        stage.terminal.advance("\x1b[H\x1b[2J".as_bytes());
        stage.terminal.advance("\x1b]66;s=2:n=5:d=6:w=5;llllll\x07".repeat(3).as_bytes());
        let shot = stage.shoot(None, &[]);
        let inked = |x: i32| (0..stage.cells.height).any(|y| at(&shot, x, y) != GROUND);
        let starts: Vec<_> = (1..30 * stage.cells.width).filter(|x| inked(*x) && !inked(x - 1)).collect();
        let pitch = stage.cells.width as f32 * 5.0 / 3.0;
        assert!(starts.len() == 18 && starts.windows(2).all(|w| ((w[1] - w[0]) as f32 - pitch).abs() <= 1.5), "{size}: {starts:?}");
    }
}

#[test]
fn alignment_puts_smaller_text_at_each_side() {
    if alone::is_missing() {
        return;
    }
    let mut stage = Stage::new(2, 12, TextOptions::default());
    let block = |v: u8, h: u8| format!("\x1b]66;s=2:n=1:d=2:w=1:v={v}:h={h};█\x07");
    stage.terminal.advance((block(0, 0) + &block(1, 1) + &block(0, 1) + &block(1, 0) + &block(2, 2)).as_bytes());
    let shot = stage.shoot(None, &[]);
    assert_eq!(inked(&stage, &shot), ["#....#..##..", "...#..#.##.."]);
    let (x, y) = (9 * stage.cells.width, stage.cells.height);
    assert!([(x - 1, y - 1), (x, y - 1), (x - 1, y), (x, y)].iter().all(|(x, y)| at(&shot, *x, *y) == TEXT));
}

#[test]
fn the_reversed_screen_swaps_all_but_what_is_reversed_itself() {
    if alone::is_missing() {
        return;
    }
    let mut s = Stage::new(1, 3, TextOptions::default());
    s.terminal.advance("█\x1b[7m█\x1b[0m".as_bytes());
    for (mode, there, reversed, empty) in [("", TEXT, GROUND, GROUND), ("\x1b[?5h", GROUND, TEXT, TEXT), ("\x1b[?5l", TEXT, GROUND, GROUND)] {
        s.terminal.advance(mode.as_bytes());
        let shot = s.shoot(None, &[]);
        for (column, color) in [there, reversed, empty].into_iter().enumerate() {
            assert!(s.cell(&shot, 0, column as i32).iter().all(|p| *p == color), "{mode:?} at {column}");
        }
    }
}

/// How much larger than usual a desktop may show everything.
const SCALES: [f32; 3] = [1.0, 1.25, 1.5];
/// Seen only where nothing is painted.
const NOTHING: [u8; 4] = [255, 0, 255, 255];

/// A colour over a place, in pieces so small that each goes through the blender. Whatever is
/// left out where it would not be seen, this leaves out nothing.
fn whole(place: Rect, color: [u8; 4], out: &mut Vec<Quad>) {
    const SIDE: usize = 100;
    for (x, y) in (0..place.height).step_by(SIDE).flat_map(|y| (0..place.width).step_by(SIDE).map(move |x| (x, y))) {
        let piece = Rect { x: place.x + x, y: place.y + y, width: (place.width - x).min(SIDE as i32), height: (place.height - y).min(SIDE as i32) };
        // One that cannot be seen keeps them from being drawn together.
        out.extend([Quad::solid(piece, color), Quad::solid(Rect { width: 1, height: 1, ..piece }, [0; 4])]);
    }
}

/// Where two pictures differ by more than blenders round, and what is there.
fn difference(a: &Shot, b: &Shot) -> Option<String> {
    if apart(a, b) <= 2 {
        return None;
    }
    let far = |(a, b): (&[u8], &[u8])| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 2);
    let all = || a.pixels.chunks(4).zip(b.pixels.chunks(4));
    let first = all().position(far)?;
    let (x, y) = (first % a.width as usize, first / a.width as usize);
    Some(format!("{} pixels differ, first {x},{y}: {:?}, not {:?}", all().filter(|p| far(*p)).count(), &a.pixels[first * 4..][..4], &b.pixels[first * 4..][..4]))
}

/// What a cell shows: a ground of its own, and a block over all or the lower half of it.
type Tile = (Option<[u8; 3]>, Option<([u8; 3], bool)>);
/// What one layer paints for a cell at its place.
type Layer = fn(Tile, Rect) -> Option<(Rect, [u8; 3])>;

/// Rows of all kinds that cover the ground, or do so nearly.
fn tile(row: usize, column: usize, columns: usize) -> Tile {
    let back = Some([40 + 25 * (row % 8) as u8, 60 + 9 * (column % 20) as u8, 200]);
    let front = [250, 250 - 30 * (row % 8) as u8, 10 * (column % 20) as u8];
    match row % 7 {
        0 | 1 => (back, None),
        2 => (None, None),
        3 => (back.filter(|_| column % 5 < 3), None),
        4 => (None, Some((front, false))),
        5 => (back.filter(|_| column + 1 < columns), None),
        _ => (back, Some((front, true))),
    }
}

/// A terminal in a window: how much of it is seen, and where its first cell is.
struct Pane {
    rect: Rect,
    origin: (i32, i32),
    size: Size,
    terminal: Terminal,
    screen: Screen,
    /// It lies over others, on a ground of its own.
    floats: bool,
}

impl Pane {
    /// Lines above the screen.
    const PAST: usize = 3;
    /// Where the picture starts, in lines from the first one and columns, and its colour.
    const PICTURE: (usize, usize, [u8; 4]) = (4, 2, [200, 30, 90, 128]);

    fn new(rect: Rect, origin: (i32, i32), size: Size, floats: bool, depth: i32, cells: &Cells) -> Self {
        let mut terminal = Terminal::new(size, 100);
        terminal.resize(size, (cells.width as u16, cells.height as u16));
        let color = |kind: u8, c: Option<[u8; 3]>| c.map_or(format!("\x1b[{kind}9m"), |[r, g, b]| format!("\x1b[{kind}8;2;{r};{g};{b}m"));
        let cell = |(back, block): Tile| format!("{}{}{}", color(4, back), color(3, block.map(|b| b.0)), block.map_or(' ', |b| if b.1 { '▄' } else { '█' }));
        let line = |row: usize| (0..size.columns).map(|c| cell(tile(row, c, size.columns))).collect::<String>();
        terminal.advance((0..size.rows + Self::PAST).map(line).collect::<Vec<_>>().join("\r\n").as_bytes());
        let ((row, column, color), (width, height)) = (Self::PICTURE, Self::extent(cells));
        terminal.advance(format!("\x1b[{};{}H", row - Self::PAST + 1, column + 1).as_bytes());
        terminal.advance(picture(&format!("a=T,i=1,s={width},v={height},C=1,q=2,z={depth}"), &vec![color; (width * height) as usize]).as_bytes());
        Self { rect, origin, size, terminal, screen: Screen::default(), floats }
    }

    /// The size of the picture, which ends within a cell.
    fn extent(cells: &Cells) -> (i32, i32) {
        (4 * cells.width + 3, 2 * cells.height + 5)
    }

    /// Shows it from its second line on, of which a part may be out of view.
    fn show(&mut self, part: f64, text: &mut Text, cells: &Cells) {
        let first = self.terminal.grid().number(0) - Self::PAST as u64 + 1;
        let view = View { first, part, rows: self.size.rows, marks: &[], folds: Folds::NONE, labels: &[], cursor: None, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
        self.screen.copy(&self.terminal, &view);
        self.screen.build(text, cells);
    }

    /// All its layers one over the other, from what was printed and not from what the screen
    /// made of it.
    fn plain(&self, part: f64, depth: i32, opacity: u8, cells: &Cells, out: &mut Vec<Quad>) {
        let [r, g, b] = GROUND;
        whole(self.rect, [r, g, b, opacity], out);
        let (rows, hidden) = (self.size.rows as i32, (part * cells.height as f64).round() as i32);
        let clip = if hidden == 0 { self.rect } else { self.rect.within(Rect { y: self.origin.1, height: rows * cells.height, ..self.rect }) };
        let place = |row: i32, column: i32| Rect { x: self.origin.0 + column * cells.width, y: self.origin.1 + (row - 1) * cells.height - hidden, width: cells.width, height: cells.height };
        let picture = |out: &mut Vec<Quad>| {
            let ((row, column, color), (width, height)) = (Self::PICTURE, Self::extent(cells));
            // It ends with the last column, too.
            let last = place(0, self.size.columns as i32).x;
            let place = place(row as i32, column as i32);
            whole(Rect { width: width.min(last - place.x), height, ..place }.within(clip), color, out);
        };
        let tiles = |out: &mut Vec<Quad>, layer: Layer| {
            for (row, column) in (1..rows + 1 + (hidden > 0) as i32).flat_map(|r| (0..self.size.columns as i32).map(move |c| (r, c))) {
                if let Some((rect, [r, g, b])) = layer(tile(row as usize, column as usize, self.size.columns), place(row, column)) {
                    whole(rect.within(clip), [r, g, b, 255], out);
                }
            }
        };
        if depth < i32::MIN / 2 {
            picture(out);
        }
        tiles(out, |(back, _), place| Some((place, back?)));
        if (i32::MIN / 2..0).contains(&depth) {
            picture(out);
        }
        tiles(out, |(_, block), place| {
            let (color, lower) = block?;
            let above = if lower { place.height - place.height / 2 } else { 0 };
            Some((Rect { y: place.y + above, height: place.height - above, ..place }, color))
        });
        if depth >= 0 {
            picture(out);
        }
    }
}

/// What lies under the grounds of the panes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Under {
    /// They hide it.
    Hidden,
    /// Whatever is behind the window.
    Desktop,
    /// A picture over the whole window.
    Backdrop,
}

#[test]
fn a_window_looks_as_if_every_layer_were_painted_whole() {
    if alone::is_missing() {
        return;
    }
    const BASE: [u8; 4] = [90, 90, 30, 255];
    const LINE: [u8; 4] = [0, 220, 220, 255];
    for scale in SCALES {
        let mut s = Stage::new(1, 1, TextOptions::default());
        s.cells = s.text.cells(16.0 * scale, 1.0);
        let cells = s.cells;
        let px = |n: i32| (n as f32 * scale).round() as i32;
        let (width, height, bar, line) = (px(411), px(303), px(31), px(1));
        let window = Rect { x: 0, y: 0, width, height };
        let beside = Rect { x: px(203) + line, y: bar, width: width - px(203) - line, height: height - bar };
        let float = Rect { x: px(120), y: px(97), width: px(173), height: px(131) };
        for depth in [i32::MIN, -1, 1] {
            let fit = |rect: Rect, inset: i32, more: usize, floats: bool| {
                let size = Size { rows: ((rect.height - 2 * inset) / cells.height) as usize, columns: ((rect.width - 2 * inset) / cells.width) as usize + more };
                Pane::new(rect, (rect.x + inset, rect.y + inset), size, floats, depth, &cells)
            };
            let mut panes = [
                fit(Rect { x: 0, y: bar, width: px(203), height: height - bar }, px(7), 0, false),
                // Without padding, and with a column that is cut.
                fit(Rect { height: px(151), ..beside }, 0, 1, false),
                // Its program has not said anything yet.
                fit(Rect { y: bar + px(151) + line, height: beside.height - px(151) - line, ..beside }, px(7), 0, false),
                fit(float, px(5), 0, true),
            ];
            let lines = [Rect { x: px(203), y: bar, width: line, height: height - bar }, Rect { y: bar + px(151), height: line, ..beside }];
            for part in [0.0, 0.3, 0.75] {
                for shown in [0, 1, 3] {
                    panes[shown].show(part, &mut s.text, &cells);
                }
                for under in [Under::Hidden, Under::Desktop, Under::Backdrop] {
                    let ground = if under == Under::Hidden { 255 } else { 128 };
                    let (mut cut, mut plain) = (Vec::new(), Vec::new());
                    let bottom = panes.iter().filter(|p| !p.floats && (p.screen.is_made() || under == Under::Desktop)).map(|p| p.rect);
                    if under == Under::Desktop {
                        // What is behind the window shows through the panes, and only there.
                        let within = |r: &Rect, x: i32, y: i32| (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y);
                        for y in 0..height {
                            let clear: Vec<bool> = (0..width).map(|x| bottom.clone().any(|r| within(&r, x, y))).collect();
                            let mut x = 0;
                            for run in clear.chunk_by(|a, b| a == b) {
                                if !run[0] {
                                    whole(Rect { x, y, width: run.len() as i32, height: 1 }, BASE, &mut plain);
                                }
                                x += run.len() as i32;
                            }
                        }
                    } else {
                        whole(window, BASE, &mut plain);
                    }
                    cut.extend(window.without(bottom).into_iter().map(|r| Quad::solid(r, BASE)));
                    if under == Under::Backdrop {
                        cut.push(Quad::solid(window, [20, 160, 80, 255]));
                        whole(window, [20, 160, 80, 255], &mut plain);
                    }
                    for floats in [false, true] {
                        for pane in panes.iter().filter(|p| p.floats == floats) {
                            let opacity = if floats { 255 } else { ground };
                            if floats {
                                cut.push(Quad::solid(pane.rect, BASE));
                                whole(pane.rect, BASE, &mut plain);
                            }
                            pane.screen.draw(pane.origin, pane.rect, opacity, &mut cut);
                            if pane.screen.is_made() {
                                pane.plain(part, depth, opacity, &cells, &mut plain);
                            }
                        }
                        if !floats {
                            cut.extend(lines.map(|r| Quad::solid(r, LINE)));
                            lines.iter().for_each(|r| whole(*r, LINE, &mut plain));
                        }
                    }
                    let clear = if under == Under::Desktop { [0; 4] } else { NOTHING };
                    let size = (width as u32, height as u32);
                    let [ours, wanted] = [&cut, &plain].map(|quads| s.renderer.capture(&s.gpu, size, &mut s.text, quads, clear, 0.0).unwrap());
                    let what = format!("at {scale}, with a picture at {depth}, {part} of a line hidden and {under:?} under it");
                    assert_eq!(difference(&ours, &wanted), None, "{what}");
                    if under != Under::Desktop {
                        let [ours, wanted] = [&cut, &plain].map(|quads| software::capture(size, &s.text, quads));
                        assert_eq!(difference(&ours, &wanted), None, "without a GPU, {what}");
                    }
                }
            }
        }
    }
}

#[test]
fn nothing_shows_through_between_letters_and_folds() {
    if alone::is_missing() {
        return;
    }
    for scale in SCALES {
        let mut s = Stage::new(9, 21, TextOptions::default());
        s.cells = s.text.cells(16.0 * scale, 1.0);
        let row = |n: usize| match n % 5 {
            0 => format!("\x1b[4{}m{:<21}\x1b[0m", n % 7 + 1, format!("Ågj|_ {n} 漢字 -> ▟▙")),
            1 => "\x1b[3mfjord\x1b[0m \x1b[4:3mwave\x1b[0m ░▒▓".to_owned(),
            2 => "\x1b[7mreversed\x1b[0m 🦀 ▄▀▐".to_owned(),
            3 => "\x1b[48;2;18;18;22mthe ground's own col.\x1b[0m".to_owned(),
            _ => String::new(),
        };
        s.terminal.advance((0..20).map(row).collect::<Vec<_>>().join("\r\n").as_bytes());
        let (Cells { width, height, .. }, end) = (s.cells, s.terminal.grid().number(0));
        let (first, folds) = (end - 8, Folds::new([end - 6..end - 3, end..end + 2]));
        let line = end - 2;
        let marks = [Mark { line, columns: 0..21, text: None, back: Some([200, 200, 0]), under: None }, Mark { line: line + 1, columns: 3..9, text: None, back: Some([0, 90, 200]), under: None }];
        let clip = Rect { x: 5, y: 3, width: 20 * width + width / 2, height: 9 * height + 4 };
        let size = (clip.width as u32 + 11, clip.height as u32 + 9);
        for (folds, part) in [(Folds::NONE, 0.0), (Folds::NONE, 0.5), (&folds, 0.0), (&folds, 0.9)] {
            let cursor = Some(Cursor { line: line + 2, column: 4, look: CursorLook::Block });
            let view = View { first, part, rows: 9, marks: &marks, folds, labels: &[], cursor, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
            s.screen.copy(&s.terminal, &view);
            s.screen.build(&mut s.text, &s.cells);
            let (mut cut, mut plain) = (Vec::new(), Vec::new());
            s.screen.draw((clip.x + 2, clip.y + 2), clip, 255, &mut cut);
            whole(clip, [GROUND[0], GROUND[1], GROUND[2], 255], &mut plain);
            plain.extend_from_slice(&cut);
            for linear in [0.0, 1.0] {
                let [ours, wanted] = [&cut, &plain].map(|quads| s.renderer.capture(&s.gpu, size, &mut s.text, quads, NOTHING, linear).unwrap());
                assert_eq!(difference(&ours, &wanted), None, "at {scale}, {part} of a line hidden, folds {folds:?}, linear {linear}");
            }
        }
    }
}
