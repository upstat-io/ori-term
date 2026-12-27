//! Drawing only what is new in a buffer gives the picture that drawing all of it gives,
//! whatever was in the buffer.

use ori_render::folds::Folds;
use ori_render::quad::{Fill, Quad, Rect};
use ori_render::screen::{Cursor, CursorLook, Mark, Screen, View};
use ori_render::software::{self, Bands, Past};
use ori_render::text::{Text, TextOptions};
use ori_vt::Terminal;
use ori_vt::graphics::Frame;
use ori_vt::grid::Size;

const COLUMNS: usize = 30;
const ROWS: usize = 12;

/// All that a picture hangs on.
struct Scene {
    terminal: Terminal,
    screen: Screen,
    text: Text,
    size: (u32, u32),
    origin: (i32, i32),
    /// Lines that are scrolled back, and how much of one more.
    back: u64,
    part: f64,
    marks: Vec<Mark>,
    /// None while it is out of sight.
    look: Option<CursorLook>,
    preedit: &'static str,
    over: Vec<Quad>,
}

impl Scene {
    fn new() -> Self {
        let text = Text::new(TextOptions::default(), 4096);
        let cells = text.cells(16.0, 1.0);
        let size = ((COLUMNS as i32 * cells.width + 10) as u32, (ROWS as i32 * cells.height + 12) as u32);
        let mut terminal = Terminal::new(Size { rows: ROWS, columns: COLUMNS }, 100);
        for n in 0..ROWS + 8 {
            terminal.advance(format!("line {n} of them\r\n").as_bytes());
        }
        Self { terminal, screen: Screen::default(), text, size, origin: (5, 6), back: 0, part: 0.0, marks: vec![], look: Some(CursorLook::Block), preedit: "", over: vec![] }
    }

    fn quads(&mut self) -> Vec<Quad> {
        let cells = self.text.cells(16.0, 1.0);
        let (grid, point) = (self.terminal.grid(), self.terminal.cursor());
        let cursor = self.look.map(|look| Cursor { line: grid.number(point.row), column: point.column, look });
        let view = View { first: grid.number(0) - self.back, part: self.part, rows: ROWS, marks: &self.marks, folds: Folds::NONE, labels: &[], cursor, extra: None, preedit: self.preedit, blink: true, bold_is_bright: false, contrast: 1.0 };
        self.screen.copy(&self.terminal, &view);
        self.screen.build(&mut self.text, &cells);
        let whole = Rect { x: 0, y: 0, width: self.size.0 as i32, height: self.size.1 as i32 };
        // As a window has it: what lies under all is opaque.
        let mut quads = vec![Quad::solid(whole, [9, 8, 7, 255])];
        self.screen.draw(self.origin, whole, 255, &mut quads);
        quads.extend_from_slice(&self.over);
        quads
    }

    fn whole(&self, quads: &[Quad]) -> Vec<u32> {
        let mut pixels = vec![0; (self.size.0 * self.size.1) as usize];
        software::draw(&mut pixels, self.size, &self.text, quads);
        pixels
    }
}

/// A desktop that takes the buffers in turn, and now and then another one, or a new one.
struct Desk {
    past: Past,
    /// What each holds, and how many pictures were shown since then, with the one in it.
    buffers: Vec<(Vec<u32>, u8)>,
    /// How the lines of text lie as the comparison is told, right or wrong.
    lines: Option<(i32, i32)>,
}

impl Desk {
    fn new(lines: Option<(i32, i32)>) -> Self {
        Self { past: Past::default(), buffers: vec![], lines }
    }

    /// Shows a picture in the buffer at this place, or in a new one.
    fn show(&mut self, what: &str, scene: &mut Scene, at: usize) {
        let quads = scene.quads();
        let wanted = scene.whole(&quads);
        // Those of another size are thrown away.
        self.buffers.retain(|b| b.0.len() == wanted.len());
        // What is in a new one is anything at all.
        let (mut pixels, age) = if at < self.buffers.len() { self.buffers.swap_remove(at) } else { (vec![0x00AB_CDEF; wanted.len()], 0) };
        let height = scene.text.cells(16.0, 1.0).height;
        let now = Bands::of(scene.size, self.lines.unwrap_or((scene.origin.1, height)), &quads, scene.text.generation());
        self.past.draw(&mut pixels, age, now, &scene.text, &quads);
        let wrong = pixels.iter().zip(&wanted).position(|(a, b)| a != b);
        assert_eq!(wrong.map(|i| i / scene.size.0 as usize), None, "after {what}, in a buffer of age {age}: this row is not as it should be");
        self.buffers.iter_mut().filter(|b| b.1 > 0).for_each(|b| b.1 += 1);
        self.buffers.push((pixels, 1));
    }
}

type Step = (&'static str, fn(&mut Scene));

/// `square` is a picture of one colour over two rows, that takes the place of the one before.
fn square(scene: &mut Scene, pixel: &str) {
    scene.terminal.advance(format!("\x1b[3;9H\x1b_Ga=T,i=7,p=1,f=24,s=4,v=4,c=2,r=2,C=1,q=2;{}\x1b\\", pixel.repeat(16)).as_bytes());
}

fn over(scene: &mut Scene, y: i32, cover: u8) {
    scene.over = vec![Quad::solid(Rect { x: 40, y, width: 90, height: 50 }, [200, 60, 30, cover])];
}

fn thin(scene: &mut Scene, y: i32) {
    scene.over = vec![Quad::solid(Rect { x: 40, y, width: 90, height: 1 }, [200, 60, 30, 255])];
}

/// What each step changes is seen, so that none of them passes by doing nothing.
const STEPS: &[Step] = &[
    ("a letter", |s| s.terminal.advance(b"\x1b[5;4Hx")),
    ("the cursor goes far away and leaves its old place", |s| s.terminal.advance(b"\x1b[11;20H")),
    ("the cursor goes along its line", |s| s.terminal.advance(b"\x1b[11;2H")),
    ("another cursor", |s| s.look = Some(CursorLook::Hollow)),
    ("the cursor is hidden", |s| s.look = None),
    ("the cursor is back", |s| s.look = Some(CursorLook::Block)),
    ("a selection", |s| {
        let first = s.terminal.grid().number(2);
        s.marks = (0..4).map(|n| Mark { line: first + n, columns: 2..9, text: None, back: Some([40, 80, 160]), under: None }).collect();
    }),
    ("the selection shrinks", |s| s.marks.truncate(2)),
    ("the selection changes its colour only", |s| s.marks.iter_mut().for_each(|m| m.back = Some([160, 80, 40]))),
    ("the selection ends", |s| s.marks.clear()),
    ("text being composed", |s| s.preedit = "ni"),
    ("no more of it", |s| s.preedit = ""),
    ("one line scrolls", |s| s.terminal.advance(b"\x1b[12;1H\r\nnew at the end")),
    ("a region scrolls", |s| s.terminal.advance(b"\x1b[3;8r\x1b[8;1H\n\x1b[r")),
    ("a line is put between", |s| s.terminal.advance(b"\x1b[4;1H\x1b[L")),
    ("scrolled back", |s| s.back = 3),
    ("a part of a line", |s| s.part = 0.4),
    ("a little more", |s| s.part = 0.5),
    ("at the end again", |s| (s.back, s.part) = (0, 0.0)),
    ("a panel opens", |s| over(s, 70, 255)),
    ("the panel moves by one pixel", |s| over(s, 71, 255)),
    ("the panel lets through", |s| over(s, 71, 128)),
    ("the panel closes", |s| s.over.clear()),
    ("something partly above the window", |s| over(s, -20, 255)),
    ("something partly below it", |s| { let y = s.size.1 as i32 - 9; over(s, y, 255) }),
    ("a thin line", |s| thin(s, 95)),
    ("it moves within its line of text", |s| thin(s, 96)),
    ("one in the last rows only", |s| { let y = s.size.1 as i32 - 2; thin(s, y) }),
    ("one in the first row only", |s| thin(s, 0)),
    ("nothing over it", |s| s.over.clear()),
    ("a picture", |s| square(s, "/wAA")),
    ("another picture in its place", |s| square(s, "AAD/")),
    ("no picture", |s| s.terminal.advance(b"\x1b_Ga=d,d=A,q=2\x1b\\")),
    ("another colour of a letter that stays", |s| s.terminal.advance(b"\x1b[2;1H\x1b[31mline\x1b[m")),
    ("a line under it", |s| s.terminal.advance(b"\x1b[2;1H\x1b[31;4mline\x1b[m")),
    ("a taller window", |s| s.size.1 += 9),
    ("a narrower one", |s| s.size.0 -= 3),
    ("a wider and less tall one", |s| { s.size.0 += 3; s.size.1 -= 9 }),
    ("the text moves by one pixel", |s| s.origin.1 += 1),
    ("all is cleared", |s| s.terminal.advance(b"\x1b[2J")),
    ("much at once", |s| s.terminal.advance("\x1b[H🦀 漢字 \x1b[7mreversed\x1b[m\r\n\x1b[41m    \x1b[m\r\n\x1b[4:3mwave".as_bytes())),
    ("letters with an edge for each colour", |s| s.text.set_options(TextOptions { antialias: ori_font::Antialias::Subpixel, ..TextOptions::default() })),
];

/// Text whose lines lie as the comparison is told, and in the middle of what it takes for one.
const LINES: [Option<(i32, i32)>; 2] = [None, Some((3, 13))];

#[test]
fn each_change_is_drawn_whatever_the_age_of_the_buffer() {
    for lines in LINES {
        // One that is used again at once, two and three in turn, more than are remembered, and
        // always a new one.
        for buffers in [1, 2, 3, 5, usize::MAX] {
            let (mut scene, mut desk) = (Scene::new(), Desk::new(lines));
            let mut last = Vec::new();
            for (what, step) in STEPS {
                step(&mut scene);
                let quads = scene.quads();
                let next = scene.whole(&quads);
                assert!(last != next, "{what}: that is not seen");
                last = next;
                // The oldest is the first that is free.
                let oldest = desk.buffers.iter().enumerate().max_by_key(|b| b.1.1).map_or(0, |b| b.0);
                desk.show(what, &mut scene, if desk.buffers.len() < buffers { usize::MAX } else { oldest });
            }
        }
    }
}

/// xorshift64*
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) % limit as u64) as usize
    }
}

#[test]
fn random_edits_scrolls_and_sizes_are_drawn_in_buffers_of_any_age() {
    for seed in 1..=12u64 {
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let (mut scene, mut desk) = (Scene::new(), Desk::new(LINES[seed as usize % 2]));
        let size = scene.size;
        for _ in 0..120 {
            let mut what = Vec::new();
            for _ in 0..random.below(4) {
                match random.below(8) {
                    0 => {
                        scene.size = (size.0 - random.below(3) as u32, size.1 + random.below(3) as u32 * 7);
                        what.push("another size".to_string());
                    }
                    1 | 2 => {
                        scene.terminal.advance("\r\nmore text".repeat(1 + random.below(5)).as_bytes());
                        what.push("some lines more".to_string());
                    }
                    3 | 4 => {
                        let (row, column) = (1 + random.below(ROWS), 1 + random.below(COLUMNS));
                        let letter = char::from(b'!' + random.below(90) as u8);
                        scene.terminal.advance(format!("\x1b[{row};{column}H\x1b[3{}m{letter}\x1b[m", random.below(8)).as_bytes());
                        what.push(format!("{letter} at {row}, {column}"));
                    }
                    _ => {
                        let (name, step) = STEPS[random.below(STEPS.len())];
                        step(&mut scene);
                        what.push(name.to_string());
                    }
                }
            }
            scene.size = (scene.size.0.clamp(size.0 - 9, size.0 + 9), scene.size.1.clamp(size.1 - 40, size.1 + 40));
            scene.origin.1 = scene.origin.1.min(12);
            desk.show(&what.join(", "), &mut scene, random.below(5));
            if desk.buffers.len() > 5 {
                desk.buffers.remove(0);
            }
        }
    }
}

/// Each kind of fill has a loop of its own. All of them follow the one rule that is written out
/// here for a single pixel, whatever is in the sheets.
#[test]
fn every_kind_of_fill_puts_each_pixel_over_what_is_there() {
    let mut scene = Scene::new();
    scene.size = (90, 40);
    let texels: Vec<u8> = (0..64 * 40 * 4u32).map(|i| (i * 37 % 256) as u8).collect();
    let (masks, colors) = scene.text.atlases();
    let mask = masks.insert(64, 40, &texels[..64 * 40], true).unwrap();
    let color = colors.insert(64, 40, &texels, true).unwrap();
    let held = scene.text.pictures_mut().sheet(&Frame::new(texels), (64, 40));
    let id = held[0].1.id.to_le_bytes();
    let ground = [40, 90, 200, 255];
    let under = Quad::solid(Rect { x: 0, y: 0, width: 90, height: 40 }, ground);
    let place = Rect { x: 13, y: 5, width: 60, height: 30 };
    let (masks, colors) = scene.text.sheets();
    for (fill, at) in [(Fill::Solid, (0, 0)), (Fill::Mask, mask), (Fill::Subpixel, color), (Fill::Image, color), (Fill::Picture, (0, 0))] {
        // Not from the corner, so that a wrong start is seen.
        let (left, top) = (at.0 + 2, at.1 + 1);
        for alpha in [255, 130, 1, 0] {
            let pixels = scene.whole(&[under, Quad::textured(place, (left, top), fill, [250, 120, 3, alpha], id)]);
            for (i, pixel) in pixels.iter().enumerate() {
                let (x, y) = ((i % 90) as i32 - place.x, (i / 90) as i32 - place.y);
                let inside = (0..place.width).contains(&x) && (0..place.height).contains(&y);
                let (u, v) = (x.max(0) as usize + left as usize, y.max(0) as usize + top as usize);
                let four = |at: &[u8]| *at.first_chunk::<4>().unwrap();
                let ([r, g, b], shares) = match fill {
                    _ if !inside => ([0; 3], [0; 3]),
                    Fill::Solid => ([250, 120, 3], [255; 3]),
                    Fill::Mask => ([250, 120, 3], [masks.at(u, v)[0]; 3]),
                    Fill::Subpixel => ([250, 120, 3], [0, 1, 2].map(|i| colors.at(u, v)[i])),
                    Fill::Image | Fill::Picture => {
                        let picture = &held[0].1;
                        let [r, g, b, a] = if fill == Fill::Image { four(colors.at(u, v)) } else { four(&picture.pixels[picture.at(u as u32, v as u32)..]) };
                        ([r, g, b], [a; 3])
                    }
                };
                let over = |own: u8, under: u8, share: u8| {
                    let share = (share as u32 * alpha as u32 + 127) / 255;
                    (own as u32 * share + under as u32 * (255 - share) + 127) / 255
                };
                let wanted = over(r, ground[0], shares[0]) << 16 | over(g, ground[1], shares[1]) << 8 | over(b, ground[2], shares[2]);
                assert_eq!(*pixel, wanted, "{fill:?} with {alpha} at {x} {y}");
            }
            if alpha == 255 {
                assert!(pixels.iter().any(|p| *p != pixels[0]), "{fill:?}: nothing is there to be seen");
            }
        }
    }
}

/// The memory of what a buffer holds is of no use once a picture failed on the way.
#[test]
fn after_a_failure_all_is_drawn() {
    let (mut scene, mut desk) = (Scene::new(), Desk::new(None));
    desk.show("the first", &mut scene, usize::MAX);
    desk.past.forget();
    desk.buffers[0].0.fill(0x0012_3456);
    desk.show("a failure", &mut scene, 0);
}

/// An atlas that is made anew has other letters in the places of old ones, and quads that say
/// the same as before then show something else.
#[test]
fn another_letter_in_the_same_place_of_a_new_atlas_is_drawn() {
    let (mut scene, mut desk) = (Scene::new(), Desk::new(None));
    scene.look = None;
    let (mut before, mut same) = (Vec::<(Vec<Quad>, Vec<u32>)>::new(), 0);
    for letter in 'a'..='z' {
        // Any other option empties the atlases, so that the letter is the first in them.
        for hint in [false, true] {
            scene.text.set_options(TextOptions { hint, ..TextOptions::default() });
        }
        scene.terminal.advance(format!("\x1b[H\x1b[2J{letter}").as_bytes());
        let quads = scene.quads();
        let pixels = scene.whole(&quads);
        same += before.iter().filter(|b| b.0 == quads && b.1 != pixels).count();
        before.push((quads, pixels));
        desk.show("another letter", &mut scene, 0);
    }
    assert!(same > 0, "no two letters have the same place and size, so this shows nothing");
}
