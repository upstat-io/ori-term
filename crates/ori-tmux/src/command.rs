//! The lines that are sent. Each is made of fixed words, of numbers and of what the person typed,
//! and of nothing that tmux said.
//!
//! If the line to tmux breaks, one may still reach the shell that is there then. So all that is
//! not a plain word stands in single quotes, which mean the same to both.

use std::fmt::Write;

/// Where a new pane goes, seen from the one that is split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

/// Which way a size is meant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Turn {
    Columns,
    Rows,
}

/// How the panes of a window can stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrangement {
    Columns,
    Rows,
    /// A large one on a side. tmux before 3.5 knows only the left one and the one above.
    Main(Side),
    Grid,
}

/// How far behind a pane may be before tmux holds its output back. What is held back then is
/// read from the history of the pane, which costs more than to go on.
const BEHIND: u32 = 3;

pub const VERSION: &str = "display-message -p '#{version}'";

/// At its end tmux is to wait for an empty line and drop what comes before it. The shell
/// would run what was still on its way otherwise.
pub fn begin() -> String {
    format!("refresh-client -f 'wait-exit,pause-after={BEHIND}'")
}

/// An error in one that does not know it, which goes on with the older form.
pub const NEW_LAYOUTS: &str = "refresh-client -f 'new-layouts'";

/// Has tmux tell what runs in each pane whenever that changes, and nothing for the person's shell.
pub const RUNS: &str = "refresh-client -B 'does:%*:#{?#{==:#{pane_current_command},#{b:default-shell}},,#{pane_current_command}}'";

/// Has tmux tell when titles or scrollbars take room of the panes, or no more: it says nothing
/// of the sizes that change with that. An older one leaves out what it does not know.
pub const EDGES: &str = "refresh-client -B 'edges:@*:#{pane-border-status} #{pane-scrollbars} #{pane-scrollbars-style}'";

/// What the answer to this begins with tells that all after it is for us. The rest is the
/// name of the session, which is told by itself only to who attaches.
pub fn mark(number: u32) -> String {
    format!("display-message -p '{}#{{session_name}}'", marked(number))
}

pub fn marked(number: u32) -> String {
    format!("goes on {number} ")
}

/// The name comes last, as it may hold spaces.
pub const WINDOWS: &str = "list-windows -F '#{window_id} #{window_active} #{pane_id} #{pane-border-status} #{pane_width} #{window_layout} #{window_visible_layout} #{window_name}'";

pub fn size(window: Option<u64>, (columns, rows): (u16, u16)) -> String {
    match window {
        Some(window) => format!("refresh-client -C '@{window}:{columns}x{rows}'"),
        None => format!("refresh-client -C '{columns}x{rows}'"),
    }
}

/// How many bytes go in one line. tmux refuses lines of about ten thousand.
const KEYS: usize = 512;

/// Bytes as numbers, so that none of them means anything on the way.
pub fn keys(pane: u64, bytes: &[u8]) -> impl Iterator<Item = String> + '_ {
    bytes.chunks(KEYS).map(move |some| {
        let mut line = format!("send-keys -t '%{pane}' -H");
        for byte in some {
            let _ = write!(line, " {byte:02x}");
        }
        line
    })
}

fn way(side: Side) -> &'static str {
    match side {
        Side::Left => "-h -b",
        Side::Right => "-h",
        Side::Above => "-v -b",
        Side::Below => "-v",
    }
}

pub fn split(pane: u64, side: Side) -> String {
    let way = way(side);
    format!("split-window {way} -t '%{pane}' -c '#{{pane_current_path}}'")
}

/// After another one, and where the active pane of that is.
pub fn new_window(beside: u64) -> String {
    format!("new-window -a -t '@{beside}' -c '#{{pane_current_path}}'")
}

/// Without a name, its programs name it again.
pub fn rename(window: u64, name: &str) -> String {
    const LONGEST: usize = 200;
    // What tmux would fill in, or run, is written twice to stand for itself.
    let name: String = name.chars().filter(|c| !c.is_control()).take(LONGEST).collect();
    let name = name.trim().replace('#', "##").replace('\'', r"'\''");
    if name.is_empty() { format!("set-option -w -t '@{window}' automatic-rename on") } else { format!("rename-window -t '@{window}' -- '{name}'") }
}

pub fn resize(pane: u64, turn: Turn, cells: u16) -> String {
    let way = if turn == Turn::Columns { "-x" } else { "-y" };
    format!("resize-pane -t '%{pane}' {way} {cells}")
}

/// Moves an edge of a pane outwards.
pub fn stretch(pane: u64, side: Side, cells: u16) -> String {
    let way = match side {
        Side::Left => "-L",
        Side::Right => "-R",
        Side::Above => "-U",
        Side::Below => "-D",
    };
    format!("resize-pane -t '%{pane}' {way} {cells}")
}

/// Puts a pane beside another one, which may be in another window.
pub fn join(pane: u64, beside: u64, side: Side) -> String {
    format!("join-pane {} -s '%{pane}' -t '%{beside}'", way(side))
}

/// Gives a pane a window of its own.
pub fn part(pane: u64) -> String {
    format!("break-pane -s '%{pane}'")
}

pub fn swap(pane: u64, other: u64) -> String {
    format!("swap-pane -s '%{pane}' -t '%{other}'")
}

pub fn even(pane: u64) -> String {
    format!("select-layout -E -t '%{pane}'")
}

/// Arranges all panes of a window, by one of the names that tmux has for that.
pub fn arrange(pane: u64, name: Arrangement) -> String {
    let name = match name {
        Arrangement::Columns => "even-horizontal",
        Arrangement::Rows => "even-vertical",
        Arrangement::Main(Side::Left) => "main-vertical",
        Arrangement::Main(Side::Right) => "main-vertical-mirrored",
        Arrangement::Main(Side::Above) => "main-horizontal",
        Arrangement::Main(Side::Below) => "main-horizontal-mirrored",
        Arrangement::Grid => "tiled",
    };
    format!("select-layout -t '%{pane}' {name}")
}

pub fn zoom(pane: u64) -> String {
    format!("resize-pane -Z -t '%{pane}'")
}

pub fn kill_pane(pane: u64) -> String {
    format!("kill-pane -t '%{pane}'")
}

pub fn kill_window(window: u64) -> String {
    format!("kill-window -t '@{window}'")
}

pub fn select_window(window: u64) -> String {
    format!("select-window -t '@{window}'")
}

pub fn select_pane(pane: u64) -> String {
    format!("select-pane -t '%{pane}'")
}

/// Tells tmux what a program is to hear that asks for the colours, as it answers by itself.
pub fn colours(pane: u64, text: [u8; 3], back: [u8; 3]) -> [String; 2] {
    [(10, text), (11, back)].map(|(what, [r, g, b])| format!(r#"refresh-client -r "%{pane}:\033]{what};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}\033\\""#))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_never_more_than_a_name() {
        assert_eq!(rename(3, "my work"), "rename-window -t '@3' -- 'my work'");
        assert_eq!(rename(3, "it's #(rm x); $HOME\n\x1b[m"), r"rename-window -t '@3' -- 'it'\''s ##(rm x); $HOME[m'");
        assert_eq!(rename(3, " \n"), "set-option -w -t '@3' automatic-rename on");
    }

    #[test]
    fn long_input_goes_in_lines_that_tmux_takes() {
        assert_eq!(keys(1, "é\0".as_bytes()).collect::<Vec<_>>(), ["send-keys -t '%1' -H c3 a9 00"]);
        assert_eq!(keys(1, &[]).count(), 0);
        let lines: Vec<_> = keys(1, &[b'a'; 2000]).collect();
        assert_eq!((lines.len(), lines.iter().map(|l| l.matches(" 61").count()).sum::<usize>()), (4, 2000));
    }
}
