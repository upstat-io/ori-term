//! What a pane is at some moment, as bytes that bring an empty terminal there.

use crate::notes::{number, plain};

/// One line of commands, so that nothing is printed between them. What they answer is taken by
/// [`bytes`] in this order.
pub fn command(pane: u64, history: usize) -> String {
    let state = [
        "alternate_on", "history_size", "pane_height", "cursor_x", "cursor_y", "alternate_saved_x", "alternate_saved_y", "keypad_cursor_flag", "keypad_flag", "insert_flag",
        "wrap_flag", "origin_flag", "mouse_standard_flag", "mouse_button_flag", "mouse_all_flag", "mouse_sgr_flag", "mouse_utf8_flag", "cursor_flag", "scroll_region_upper",
        "scroll_region_lower", "bracket_paste_flag", "pane_key_mode", "cursor_shape", "cursor_blinking",
    ];
    // One that no program gave is the name of the machine, which says nothing of the pane.
    let title = "#{?#{==:#{pane_title},#{host}},,#{?#{==:#{pane_title},#{host_short}},,#{pane_title}}}"
;
    let state = state.map(|name| format!("#{{{name}}}")).join(":") + ":" + title;

    let (of, all) = (format!("-t '%{pane}'"), "capture-pane -p -e -C");
    format!("display-message -p {of} '{state}' ; {all} -J {of} -S -{history} -E -1 ; {all} -J {of} ; {all} -N {of} ; {all} -J -a -q {of} ; capture-pane -p -P -C {of}")
}

/// Before the first of those, for a pane whose output was held back.
pub fn go_on(pane: u64) -> String {
    format!("refresh-client -A '%{pane}:continue'")
}

/// How many answers there are.
pub const PARTS: usize = 6;

/// Rows with an end after each but the last.
fn rows(text: &[u8], out: &mut Vec<u8>) {
    for (i, line) in text.strip_suffix(b"\n").unwrap_or(text).split(|&b| b == b'\n').enumerate() {
        if i > 0 {
            out.extend_from_slice(b"\r\n");
        }
        plain(line, out);
    }
    out.extend_from_slice(b"\x1b[m");
}

pub fn bytes([state, history, joined, whole, other, begun]: &[Vec<u8>; PARTS]) -> Vec<u8> {
    let mut fields = state.strip_suffix(b"\n").unwrap_or(state).splitn(25, |&b| b == b':');
    let mut field = || fields.next().unwrap_or_default();
    // One that this tmux does not know is empty.
    let is = |field: &[u8]| field == b"1";
    let count = |field: &[u8]| number(field).unwrap_or(0).min(9999);
    let alternate = is(field());
    let (lines, height) = (count(field()), count(field()));
    let (column, row) = (count(field()), count(field()));
    let (saved_column, saved_row) = (count(field()), count(field()));

    let mut out = b"\x1bc\x1b[3J".to_vec();
    // Without a history tmux gives the first row of the screen instead.
    if lines > 0 {
        rows(history, &mut out);
        out.extend_from_slice(b"\r\n");
    }
    if alternate {
        rows(other, &mut out);
        out.extend_from_slice(format!("\x1b[{};{}H\x1b[?1049h\x1b[2J\x1b[H", saved_row + 1, saved_column + 1).as_bytes());
        // Colours up to the edge matter here, and no line goes on in the next.
        rows(whole, &mut out);
    } else {
        rows(joined, &mut out);
    }

    let mut on = |set: bool, sequence: &str| {
        if set {
            out.extend_from_slice(sequence.as_bytes());
        }
    };
    on(is(field()), "\x1b[?1h");
    on(is(field()), "\x1b=");
    on(is(field()), "\x1b[4h");
    on(field() == b"0", "\x1b[?7l");
    let origin = is(field());
    for mode in ["1000", "1002", "1003", "1006", "1005"] {
        on(is(field()), &format!("\x1b[?{mode}h"));
    }
    on(field() == b"0", "\x1b[?25l");
    let (upper, lower) = (count(field()), count(field()));
    let part = lower > upper && (upper, lower + 1) != (0, height);
    on(part, &format!("\x1b[{};{}r", upper + 1, lower + 1));
    on(is(field()), "\x1b[?2004h");
    let keys = field();
    on(keys == b"Ext 1", "\x1b[>4;1m");
    on(keys == b"Ext 2", "\x1b[>4;2m");
    let shape = match field() {
        b"block" => 2,
        b"underline" => 4,
        b"bar" => 6,
        _ => 0,
    };
    // Those that blink have the number before.
    let steady = u8::from(is(field())) ^ 1;
    on(shape > 0, &format!("\x1b[{} q", (shape + steady).saturating_sub(1)));
    let title: String = String::from_utf8_lossy(field()).chars().filter(|c| !c.is_control()).collect();
    on(true, &format!("\x1b]2;{title}\x1b\\"));
    // Places are counted from the top of the region from here on.
    on(origin, "\x1b[?6h");
    let row = if origin { row.saturating_sub(upper) } else { row };
    on(true, &format!("\x1b[{};{}H", row + 1, column + 1));
    plain(begun.strip_suffix(b"\n").unwrap_or(begun), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(state: &str, others: [&str; 5]) -> String {
        let [a, b, c, d, e] = others.map(|t| format!("{t}\n").into_bytes());
        String::from_utf8(bytes(&[format!("{state}\n").into_bytes(), a, b, c, d, e])).unwrap().replace('\x1b', "^")
    }

    #[test]
    fn a_shell_with_its_history_comes_back() {
        let made = made("0:4:6:8:5:4294967295:4294967295:0:0:0:1:0:0:0:0:0:0:1:0:5:1:VT10x:default:0:host", ["back\\\\slash \\033[41mred\n\\033[49m1", "2\n3\n4\n5\n6\nsh$ ", "unused", "", ""]);
        assert_eq!(made, "^c^[3Jback\\slash ^[41mred\r\n^[49m1^[m\r\n2\r\n3\r\n4\r\n5\r\n6\r\nsh$ ^[m^[?2004h^]2;host^\\^[6;9H");
    }

    #[test]
    fn a_program_on_the_other_screen_keeps_its_modes_and_what_it_had_begun_to_say() {
        let made = made("1:0:6:4:2:3:0:1:1:1:0:1:0:1:0:1:0:0:1:3:1:Ext 2:bar:1:a:b", ["first", "unused", "\\033[44mfull  \n      ", "sh$ vi\n", "\\033[3"]);
        assert_eq!(made, "^c^[3Jsh$ vi\r\n^[m^[1;4H^[?1049h^[2J^[H^[44mfull  \r\n      ^[m^[?1h^=^[4h^[?7l^[?1002h^[?1006h^[?25l^[2;4r^[?2004h^[>4;2m^[5 q^]2;a:b^\\^[?6h^[2;5H^[3");
    }

    #[test]
    fn answers_without_sense_do_no_harm() {
        assert_eq!(made("", [""; 5]), "^c^[3J^[m^]2;^\\^[1;1H");
        assert_eq!(made("x:-1:99999999999999999999:::", [""; 5]), "^c^[3J^[m^]2;^\\^[1;1H");
    }
}
