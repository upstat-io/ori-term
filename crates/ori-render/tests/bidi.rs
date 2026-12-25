//! What lies over text from right to left is where that text is shown.

use ori_render::folds::Folds;
use ori_render::quad::{Quad, Rect};
use ori_render::screen::{Cursor, CursorLook, Mark, Screen, View};
use ori_render::text::{Cells, Text, TextOptions};
use ori_vt::Terminal;
use ori_vt::grid::Size;

const COLUMNS: usize = 12;
const MARKED: [u8; 3] = [1, 2, 3];

struct Stage {
    terminal: Terminal,
    screen: Screen,
    text: Text,
    cells: Cells,
}

impl Stage {
    fn new(printed: &str) -> Self {
        let text = Text::new(TextOptions::default(), 2048);
        let cells = text.cells(16.0, 1.0);
        let mut terminal = Terminal::new(Size { rows: 3, columns: COLUMNS }, 10);
        terminal.advance(printed.as_bytes());
        Self { terminal, screen: Screen::default(), text, cells }
    }

    fn quads(&mut self, marked: std::ops::Range<usize>, cursor: Option<(usize, CursorLook)>) -> Vec<Quad> {
        let marks = [Mark { line: 0, columns: marked, text: None, back: Some(MARKED), under: None }];
        let cursor = cursor.map(|(column, look)| Cursor { line: 0, column, look });
        let view = View { first: 0, part: 0.0, rows: 3, marks: &marks, folds: Folds::NONE, labels: &[], cursor, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
        self.screen.copy(&self.terminal, &view);
        self.screen.build(&mut self.text, &self.cells);
        let mut out = Vec::new();
        let clip = Rect { x: 0, y: 0, width: COLUMNS as i32 * self.cells.width, height: 3 * self.cells.height };
        self.screen.draw((0, 0), clip, 255, &mut out);
        out.remove(0);
        out
    }

    /// The columns on show that are marked, in the first row.
    fn marked(&mut self, stored: std::ops::Range<usize>) -> Vec<usize> {
        let quads = self.quads(stored, None);
        let width = self.cells.width;
        let on = |at: i32| quads.iter().any(|q| q.color[..3] == MARKED && (q.x as i32..q.x as i32 + q.width as i32).contains(&at));
        (0..COLUMNS).filter(|c| on(*c as i32 * width + width / 2)).collect()
    }
}

#[test]
fn a_selection_covers_the_letters_that_it_holds() {
    // Shown as "ab .... cd", with the first letter from the right in column 6.
    let mut stage = Stage::new("ab אבגד cd");
    assert_eq!(stage.marked(3..4), [6]);
    assert_eq!(stage.marked(3..5), [5, 6]);
    assert_eq!(stage.marked(0..4), [0, 1, 2, 6]);
    assert_eq!(stage.marked(8..10), [8, 9]);
}

#[test]
fn the_cursor_is_on_its_letter_and_a_bar_on_the_side_that_text_comes_from() {
    let mut stage = Stage::new("ab אבגד cd");
    let width = stage.cells.width;
    let mut added = |column, look| {
        let without = stage.quads(11..11, None);
        let with = stage.quads(11..11, Some((column, look)));
        let new: Vec<_> = with.into_iter().filter(|q| !without.contains(q)).collect();
        let (left, right) = (new.iter().map(|q| q.x as i32).min().unwrap(), new.iter().map(|q| q.x as i32 + q.width as i32).max().unwrap());
        (left, right)
    };
    assert_eq!(added(3, CursorLook::Hollow), (6 * width, 7 * width));
    assert_eq!(added(4, CursorLook::Underline), (5 * width, 6 * width));
    assert_eq!(added(3, CursorLook::Bar).1, 7 * width);
    assert_eq!(added(0, CursorLook::Bar).0, 0);
}

#[test]
fn a_line_is_put_in_order_anew_when_only_the_rest_of_its_paragraph_changes() {
    // Twelve columns: the sign ends the first row, and what follows it is on the second.
    let mut stage = Stage::new("אבגדהוזחטיכ!");
    assert_eq!(stage.marked(11..12), [11]);
    stage.terminal.advance("לם".as_bytes());
    assert_eq!(stage.marked(11..12), [0]);
}

#[test]
fn a_place_on_show_leads_to_the_letter_that_is_there() {
    let mut stage = Stage::new("ab אבגד cd\r\nplain");
    stage.quads(11..11, None);
    assert_eq!([0, 3, 5, 6, 8].map(|c| stage.screen.stored(0, c)), [0, 6, 4, 3, 8]);
    assert_eq!([0, 3].map(|c| stage.screen.stored(1, c)), [0, 3]);
    // Beyond the view, there is nothing to put in order.
    assert_eq!(stage.screen.stored(99, 5), 5);
}

#[test]
fn a_word_of_joined_letters_stays_whole_and_within_its_cells() {
    // Whether the system has a font for it or not, and too narrow or too wide.
    for word in ["مرحبا", "नमस्ते", "வணக்கம்"] {
        let mut stage = Stage::new(&format!("a {word} b"));
        let end = stage.terminal.cursor().column as i32 - 2;
        let (width, over) = (stage.cells.width, stage.cells.width / 2);
        let quads = stage.quads(11..11, None);
        let inner: Vec<_> = quads.iter().filter(|q| q.x as i32 >= 2 * width - over && (q.x as i32) < end * width).collect();
        assert!(!inner.is_empty() && inner.iter().all(|q| q.x as i32 + q.width as i32 <= end * width + over), "{word}");
    }
}
