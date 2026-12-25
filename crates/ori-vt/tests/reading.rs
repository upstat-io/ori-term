//! Reading rows as text, from the screen and from the scrollback.

use ori_vt::Terminal;
use ori_vt::grid::Size;

#[test]
fn a_packed_row_reads_as_the_same_text() {
    let mut t = Terminal::new(Size { rows: 2, columns: 10 }, 100);
    let lines = ["plain", "  \x1b[31mred \x1b[0m x", "漢字 ok", "e\u{301} and 👩‍💻", "one that is longer than the row", "漢字漢字漢字漢", "", "tail   "];
    lines.iter().for_each(|l| t.advance(format!("{l}\r\n").as_bytes()));
    let grid = t.grid();
    let (mut rows, mut packed) = (0, 0);
    for number in grid.numbers() {
        let (row, mut text) = (grid.line(number).unwrap(), String::from("> "));
        assert_eq!(grid.read(number, &mut text), Some(row.wrapped));
        assert_eq!(text[2..], row.text(0..row.len()), "row {number}");
        assert_eq!(grid.goes_on(number), row.wrapped);
        rows += 1;
        packed += (number < grid.number(0)) as usize;
    }
    assert!(rows > lines.len() && packed >= lines.len());
    assert_eq!(grid.read(grid.numbers().end, &mut String::new()), None);
}
