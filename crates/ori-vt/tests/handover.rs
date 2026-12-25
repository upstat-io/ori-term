//! What whoever takes over a terminal knows of it.

use ori_vt::grid::Size;
use ori_vt::Terminal;

const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";

fn run(output: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 4, columns: 20 }, 50);
    t.advance(output.as_bytes());
    t
}

fn lines(t: &Terminal) -> Vec<(String, String)> {
    let grid = t.grid();
    grid.numbers().map(|n| (grid.line(n).map_or(String::new(), |r| r.text(0..r.len())), format!("{:?}", grid.mark(n)))).collect()
}

#[test]
fn a_command_is_known_to_run_wherever_its_prompt_went() {
    let long: String = (0..99).map(|n| format!("{n}\r\n")).collect();
    for output in ["", "a\r\nb\r\n", &long, "\x1b[2J\x1b[H", "\x1b[?1049hfull", "\x1b[?47h\x1b[31mkept\x1b[?47l"] {
        for ends in [false, true] {
            let mut t = run(&format!("{PROMPT}job\r\n\x1b]133;C\x07{output}{}", if ends { "\x1b]133;D;0\x07" } else { "" }));
            for state in [t.again(50), t.manner()] {
                let mut next = run("");
                next.go_on(&state);
                assert_eq!((next.runs_command(), next.take_events().len()), (!ends, 0), "{output:?}");
            }
            let mut next = run("");
            next.go_on(&t.again(50));
            assert_eq!(lines(&next), lines(&t), "{output:?}");
        }
    }
}
