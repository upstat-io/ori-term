# Nested multiplexers

While tmux, zellij or screen has the keyboard, every key goes to it, those of ori-term too.
The status bar says so, and one key takes them back.

    [plugins.enabled]
    nested = []

- `nested.programs`: programs that get all keys, at first `tmux`, `zellij` and `screen`.
- `nested.leave`: the key that takes them back, at first Ctrl+Shift+Backspace. They stay
  with ori-term until another program runs there, or until you run `nested.toggle`.

A multiplexer on another machine looks like `ssh` from here. For that one, bind the command
that gives all keys to whatever runs:

    [input.keys]
    "ctrl+alt+k" = "nested.toggle"

- `nested.keep`: commands whose keys stay with ori-term, at first those to copy and to paste.

It is about the pane you are in: the one beside it has the usual keys.

If only some keys should go to the multiplexer, you need no extension. Say so for each:

    [input.keys]
    "ctrl+shift+t" = { run = "tab.new", when = "not running:tmux" }

After [tmux-suspend](https://github.com/MunifTanjim/tmux-suspend).
