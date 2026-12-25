# Passwords

Fills in a password from the store that you have, when you press the key for it.

    [plugins.enabled]
    passwords = ["screens", "processes", "input"]

    [input.keys]
    "ctrl+alt+p" = "passwords.fill"

    [passwords.list]
    laptop = ["pass", "show", "laptop"]
    server = ["secret-tool", "lookup", "service", "server"]
    work = ["op", "read", "op://work/login/password"]
    mac = ["security", "find-generic-password", "-w", "-s", "laptop"]

The list shows which program asks and what, before you choose. The store's own program is
run with those words, past any shell, and may ask you to unlock it in a window of its own. The
first line that it prints is filled in, and Enter is left to you.

**The terminal cannot tell a real question from a false one.** A program that you run, or one
that somebody put on the machine, can print `[sudo] password for you:` and hide what is typed
as `sudo` does. Look at the name of the program in the list, and fill in nothing that you did
not expect to be asked for.

- It works only where the terminal knows that what is typed does not show. That can not be known
  on Windows, for programs on another machine, and in ssh, so there it does nothing and says so.
- The password goes to the pane where you pressed the key, wherever you are by then, and only
  if the same question still stands there and the same program runs.
- It is not put on the clipboard, not logged and not kept. It passes through the memory of the
  terminal, as what you type does.
- Each password has the name that you give it. The store is not looked through.

After [tmux-1password](https://github.com/yardnsm/tmux-1password) and
[tmux-bitwarden](https://github.com/Alkindi42/tmux-bitwarden).
