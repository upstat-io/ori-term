//! Text that is meant to break the drawing: piles of accents, letters far larger than their
//! cells, and wide ones where there is no room. Drawn without a GPU, where a pixel beside the
//! picture would be a crash.

use ori_render::capture::Shot;
use ori_render::folds::Folds;
use ori_render::quad::Rect;
use ori_render::screen::{Cursor, CursorLook, Screen, View};
use ori_render::software;
use ori_render::text::{Text, TextOptions};
use ori_vt::Terminal;
use ori_vt::grid::Size;

/// The screen at a size of text, of which only so many pixels are there.
fn draw(text: &mut Text, terminal: &Terminal, points: f32, visible: Option<(i32, i32)>) -> Shot {
    let cells = text.cells(points, 1.0);
    let (grid, point) = (terminal.grid(), terminal.cursor());
    let size = grid.size();
    let cursor = Cursor { line: grid.number(point.row), column: point.column, look: CursorLook::Block };
    let mut screen = Screen::default();
    screen.copy(terminal, &View { first: grid.number(0), part: 0.0, rows: size.rows, marks: &[], folds: Folds::NONE, labels: &[], cursor: Some(cursor), extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 });
    screen.build(text, &cells);
    let whole = (size.columns as i32 * cells.width, size.rows as i32 * cells.height);
    let (width, height) = visible.unwrap_or(whole);
    let mut quads = Vec::new();
    // Begun outside, so that something hangs over each side.
    screen.draw((-3, -5), Rect { x: 0, y: 0, width, height }, 255, &mut quads);
    software::capture((width as u32, height as u32), text, &quads)
}

const ODD: [&str; 7] = [
    // More marks than are kept, over and under, on letters, on nothing, and on a wide one.
    "e\u{301}\u{302}\u{303}\u{316}\u{317}\u{323}",
    "\u{20dd}\u{20e3}\u{489}\u{1ab0}",
    "\u{6f22}\u{3099}\u{309a}",
    // The widest and tallest that fonts have.
    "\u{fdfd}\u{12031}\u{2e3b}\u{a9c5}",
    "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}",
    "\u{928}\u{94d}\u{926}\u{94d}\u{930}\u{94d}\u{92f}",
    "\u{202e}\u{5d0}\u{5b8}\u{5bc}\u{2066}\u{627}\u{64b}\u{651}",
];

#[test]
fn odd_text_is_drawn_at_every_size_and_stays_in_the_picture() {
    let mut text = Text::new(TextOptions::default(), 4096);
    for odd in ODD {
        for columns in [2, 3, 7] {
            let mut terminal = Terminal::new(Size { rows: 3, columns }, 10);
            terminal.advance(odd.repeat(40).as_bytes());
            terminal.advance(format!("\x1b[H{odd}\x1b[2;{columns}H{odd}{}", "\u{301}".repeat(500)).as_bytes());
            for points in [1.0, 5.5, 16.0, 90.0] {
                draw(&mut text, &terminal, points, None);
                draw(&mut text, &terminal, points, Some((1, 1)));
            }
        }
    }
}

/// The letters found under one choice of font must not be looked for in the next.
#[test]
fn another_choice_of_font_between_two_pictures_leaves_nothing_of_the_old_one() {
    let mut terminal = Terminal::new(Size { rows: 2, columns: 12 }, 10);
    terminal.advance("Wide \u{6f22} e\u{301} 1".as_bytes());
    let usual = TextOptions::default();
    let mut text = Text::new(usual.clone(), 4096);
    let first = draw(&mut text, &terminal, 16.0, None);
    let mut other = usual.clone();
    for families in [vec!["No Such Font".to_string()], vec!["monospace".into()], vec!["serif".into(), "Nor This".into()]] {
        other.font.families = families;
        text.set_options(other.clone());
        draw(&mut text, &terminal, 16.0, None);
        text.set_options(usual.clone());
        assert!(draw(&mut text, &terminal, 16.0, None).pixels == first.pixels, "after {:?}", other.font.families);
    }
}
