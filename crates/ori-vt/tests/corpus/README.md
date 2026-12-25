# Edge cases learned from other terminals

`cases.txt` holds one block per case; `../corpus.rs` runs each of them, once in
one piece and once byte by byte, and grows random input out of them.

The cases are our own. They restate behaviour that the projects below test,
document or had bugs in; no test code, test data or recording was copied.

| Name in `see` | Source | Licence |
| --- | --- | --- |
| `alacritty` | https://github.com/alacritty/alacritty | Apache 2.0 or MIT |
| `foot` | https://codeberg.org/dnkl/foot | MIT |
| `ghostty` | https://github.com/ghostty-org/ghostty | MIT |
| `kitty` | https://github.com/kovidgoyal/kitty | GPL 3.0 |
| `wezterm` | https://github.com/wezterm/wezterm | MIT |
| `wt` | https://github.com/microsoft/terminal | MIT |
| `xterm` | https://github.com/ThomasDickey/xterm-snapshots | MIT-style (X11) |

- `see foot#1954` is issue 1954 of that project, at `<source>/issues/1954`.
- `see kitty/GHSA-...` is an advisory, at `<source>/security/advisories/GHSA-...`.
- `see ghostty:Terminal.zig "name"` is a file in that project and the test,
  function or line in it to search for.

## Format

A block starts with `case <name>`; its lines run in order. `#` starts a comment.

| Line | Meaning |
| --- | --- |
| `size RxC` | rows and columns to start with; `5x10` if left out |
| `in <text>` | what the program prints |
| `resize RxC` | the window changes size |
| `screen \|a\|b\|` | the text of each row, without blank rows at the end |
| `history \|a\|` | the same for the scrollback |
| `cursor R;C` | the cursor's place, counted from one |
| `wraps 1 3` | rows whose line goes on in the next row |
| `cell R;C <style>` | a cell's attributes, colours, link and width, or `plain` |
| `modes ?7 !4` | modes that are on, or off after `!`; `?` marks private ones |
| `reply <text>` | everything sent back so far |
| `events [...]` | everything reported to the owner so far |
| `title`, `alternate`, `marks` | the title, whether the alternate screen shows, shell marks |
| `see <source>` | where the case was learned; each has one |

Text may hold `\e \a \b \t \r \n \\`, `\x9b` for a byte, `\u{301}` for a
character and `\*40{text}` for a repeated text.
