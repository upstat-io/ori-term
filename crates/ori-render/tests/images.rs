//! Pictures as they are drawn: in cells of the text, beside others and while they move.

use ori_render::capture::Shot;
use ori_render::folds::Folds;
use ori_render::quad::Rect;
use ori_render::screen::{Screen, View};
use ori_render::software;
use ori_render::text::{Cells, Text, TextOptions};
use ori_vt::Terminal;
use ori_vt::grid::Size;
use std::time::{Duration, Instant};

const SIZE: Size = Size { rows: 6, columns: 12 };

struct Stage {
    text: Text,
    cells: Cells,
    screen: Screen,
    terminal: Terminal,
}

impl Stage {
    fn new() -> Self {
        let text = Text::new(TextOptions::default(), 4096);
        let cells = text.cells(16.0, 1.0);
        let mut terminal = Terminal::new(SIZE, 100);
        terminal.resize(SIZE, (cells.width as u16, cells.height as u16));
        Self { text, cells, screen: Screen::default(), terminal }
    }

    /// What is on the screen, and whether that is something else than before.
    fn shoot(&mut self) -> (Shot, bool) {
        let first = self.terminal.grid().number(0);
        let view = View { first, part: 0.0, rows: SIZE.rows, marks: &[], folds: Folds::NONE, labels: &[], cursor: None, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
        let changed = self.screen.copy(&self.terminal, &view);
        self.screen.build(&mut self.text, &self.cells);
        let (width, height) = (SIZE.columns as i32 * self.cells.width, SIZE.rows as i32 * self.cells.height);
        let mut quads = Vec::new();
        self.screen.draw((0, 0), Rect { x: 0, y: 0, width, height }, 255, &mut quads);
        (software::capture((width as u32, height as u32), &self.text, &quads), changed)
    }

    /// Sends a picture of so many cells in which each pixel has a colour of its own.
    fn picture(&mut self, keys: &str, columns: i32, rows: i32) {
        let (width, height) = (columns * self.cells.width, rows * self.cells.height);
        let pixels: Vec<[u8; 4]> = (0..width * height).map(|i| [(i % width) as u8, (i / width) as u8, 200, 255]).collect();
        self.terminal.advance(command(&format!("{keys},s={width},v={height},q=2"), &pixels).as_bytes());
    }
}

/// A command of the kitty graphics protocol, with its pixels in base 64.
fn command(keys: &str, pixels: &[[u8; 4]]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut data = String::new();
    for three in pixels.as_flattened().chunks(3) {
        let bits = three.iter().chain([&0; 2]).take(3).fold(0u32, |bits, b| bits << 8 | *b as u32);
        (0..=three.len()).for_each(|i| data.push(LETTERS[(bits >> (18 - 6 * i) & 63) as usize] as char));
    }
    format!("\x1b_G{keys};{data}\x1b\\")
}

#[test]
fn a_picture_in_cells_looks_like_one_at_their_place() {
    let mut plain = Stage::new();
    plain.terminal.advance(b"\x1b[2;3H");
    plain.picture("a=T,i=7,C=1", 4, 2);
    let mut cells = Stage::new();
    cells.picture("a=T,i=7,U=1,c=4,r=2", 4, 2);
    let row = |mark: char| format!("\u{10eeee}{mark}\u{10eeee}\u{10eeee}\u{10eeee}");
    cells.terminal.advance(format!("\x1b[38;5;7m\x1b[2;3H{}\x1b[3;3H{}", row('\u{305}'), row('\u{30d}')).as_bytes());
    assert!(cells.shoot().0.pixels == plain.shoot().0.pixels);
    // Cells whose picture is not there show nothing at all.
    cells.terminal.advance(b"\x1b_Ga=d,d=I,i=7\x1b\\");
    assert!(cells.shoot().0.pixels == Stage::new().shoot().0.pixels);
}

#[test]
fn one_that_begins_left_of_the_screen_shows_its_right_part() {
    let mut s = Stage::new();
    s.picture("a=T,i=1,p=1,C=1,z=-1", 1, 1);
    s.picture("a=t,i=2", 3, 1);
    s.terminal.advance(b"\x1b_Ga=p,i=2,P=1,H=-2,V=1,q=2\x1b\\");
    let (width, height) = (s.cells.width as u32, s.cells.height as u32);
    let shot = s.shoot().0;
    assert_eq!([0, width - 1].map(|x| shot.at(x, height + 2)[..3].to_vec()), [2 * width, 3 * width - 1].map(|x| vec![x as u8, 2, 200]));
    assert_eq!(shot.at(width, height), shot.at(width, 0));
}

#[test]
fn a_film_draws_the_frame_of_its_time() {
    let mut s = Stage::new();
    let red = |red| [[red, 0, 0, 255]];
    s.terminal.advance((command("a=T,i=1,s=1,v=1,C=1,q=2", &red(1)) + &command("a=f,i=1,s=1,v=1,q=2", &red(2)) + "\x1b_Ga=a,i=1,s=3,r=1,z=40\x1b\\").as_bytes());
    let start = Instant::now();
    let mut show = |time| {
        s.terminal.play(0..6, start + Duration::from_millis(time));
        let (shot, changed) = s.shoot();
        (shot.at(0, 0)[0], changed)
    };
    assert_eq!([0, 30, 40, 79, 80].map(&mut show), [(1, true), (1, false), (2, true), (2, false), (1, true)]);
}
