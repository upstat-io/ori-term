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
fn the_key_of_a_manner_is_another_whenever_what_lasts_of_it_is() {
    let lasting = [
        "\x1b[>4;2m", "\x1b[>4;1f", "\x1b[6 q", "\x1b[2 q", "\x1b]2;a title\x07", "\x1b]1;a tab\x07", "\x1b[22;2t",
        "\x1b]4;1;rgb:12/34/56\x07", "\x1b]11;rgb:12/34/56\x07", "\x1b G", "\x1b 6", "\x1b[61\"p", "\x1b[1 t", "\x1b[2*x", "\x1b[1#y",
        "\x1b]22;crosshair\x07", "\x1b[?2004h", "\x1b[>1u", "\x1b[?2004h\x1b[?2004s\x1b[?2004l", "\x1b[?7l", "\x1b[?1049h", "\x1b%@",
        "\x1b[#{", "\x1b[1;2'z", "\x1b[>1s", "\x1b[>2p", "\x1b=", "\x1b]133;C\x07", "\x1b]7501;state=working\x1b\\",
        "\x1b]72;t=a:i=7;text/plain\x1b\\", "\x1b]72;t=o:x=1:i=2;1:ab\x1b\\", "\x1b]72;t=o:x=1:i=2;1:cd\x1b\\",
    ];
    let mut before = run("");
    for sent in lasting {
        let (mut alone, usual) = (run(sent), run("").manner_key());
        assert_ne!(alone.manner(), run("").manner(), "{sent:?} is no part of the manner");
        assert_ne!(alone.manner_key(), usual, "{sent:?}");
        // The same after it was asked for.
        let key = before.manner_key();
        let manner = before.manner();
        before.advance(sent.as_bytes());
        assert_eq!(before.manner() != manner, before.manner_key() != key, "{sent:?} after others");
    }
    // What programs change back and forth as they draw is no reason to tell anybody.
    for passing in ["text\r\n", "\x1b[31m", "\x1b(0", "\x0e", "\x1b[?25l", "\x1b[?2026h", "\x1b[2J\x1b[3;4H", "\x1b7\x1b8"] {
        assert_eq!(run(passing).manner_key(), run("").manner_key(), "{passing:?}");
    }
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
