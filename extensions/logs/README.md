# Logs

Keeps what a pane prints in a file, from when you say so until you end it.

    [plugins.enabled]
    logs = ["screens", "files"]

    [input.keys]
    "ctrl+shift+u" = "logs.toggle"

The command counts for the pane you are in. Its tab says `log` as long as it goes on. The log
ends with the command, with the pane, or when it has as much as the settings allow, and then the
tab says `rec size limit` until you begin another. `rec error` is there if the file cannot be
written; `ori-term do plugin.log name=logs` tells why.

- `logs.folder` is where the files go, `~/terminal-logs` at first. Only you can read them.
- `logs.megabytes` is the most for one log, 20 at first.

A log has whole lines without colours, however wide the pane is. Full-screen programs print
no lines. In a flood of output rows are passed over, and the log says how many. To have every
byte, use `script`.

What is typed where a program hides it, such as a password, is not printed and so not in the
log. What a program prints is, secrets too, and so are the commands that you type.

Without a log no output is looked at. After [tmux-logging](https://github.com/tmux-plugins/tmux-logging).
