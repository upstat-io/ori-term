# Attention

When a program on a pane you are not looking at waits for you, its tab says `waits`. A key
goes to the pane that waits longest.

    [plugins.enabled]
    attention = []

    [input.keys]
    "ctrl+shift+u" = "attention.next"

- `attention.on`: what counts as asking. `status` is a program that says it waits,
  `notification` one that sends a notification, `password` one that asks for something that
  does not show while you type it, and `bell` one that rings the bell, which is left out at
  first.

Of a password prompt it learns only that there is one, never what is asked or typed. On
Windows and on other machines that is not known.

The word goes once you are on the pane, or when the program says that it goes on. Any
program or script can say how it stands, with `waiting`, `working` or `done`:

    printf '\033]1337;SetUserVar=status=%s\007' "$(printf waiting | base64)"

After [zellij-attention](https://github.com/KiryuuLight/zellij-attention).
