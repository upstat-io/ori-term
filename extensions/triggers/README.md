# Triggers

When a program prints a line that fits a pattern, its tab says so until you look at it, the
desktop notifies you, or something runs.

    [plugins.enabled]
    triggers = ["screens"]

    [[triggers.list]]
    pattern = '^(error|fatal)'
    name = "error"

    [[triggers.list]]
    pattern = '^\d+ tests failed'
    name = "tests"
    mark = false
    notify = true

- `pattern` is a regular expression, as in `text.highlights`. In single quotes a backslash
  stays what it is.
- `name` is what the mark on the tab says; without it, the beginning of the line. The pane
  you are typing in gets none.
- `notify` has the desktop show the line, under that name. A click on it goes to the pane. The
  next line that fits takes its place. `notices.show` in the settings says whether you are
  told of a pane that you are looking at; at first you are not.
- `command` runs a command of the terminal, such as `tab.new`.
- `answer` needs `triggers = ["screens", "input"]`. It is typed into the pane that asks, with
  Enter after it, also while you are in another. Nothing is typed after a line that has ended,
  nor where a password is asked for, nor where the terminal cannot know that: on Windows,
  behind ssh, and in programs that read single keys. Any program can print the same question, so write as much
  of it into the pattern as you can.
- `program` needs `triggers = ["screens", "processes"]`. It runs a program for each such line,
  one after the other. `{0}` is the line and `{1}` to `{9}` are the parts in brackets. They
  pass no shell, but anybody may have written the line, so give them to no program that would
  take one for an option or run it.

Each line counts once, never again when the window changes its size. The command that you
type is a line too, so begin a pattern with `^` where you can. Full-screen programs print no
lines. A question without a line end, such as `Go on? `, counts
once it stands, if a program or a script asks it and not the shell you type in. In a flood of
output most lines are passed over, so do not rely on a trigger there.

Without triggers in the settings no output is looked at.

To colour such text you need no trigger. The terminal does that by itself in every pane, and
its patterns are regular expressions:

    [text.highlights]
    errors = { pattern = '^error', text = "bright red" }

After the [triggers of iTerm2](https://iterm2.com/documentation-triggers.html).
