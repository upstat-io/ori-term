# Templates

The tabs, splits and programs of a project, opened at once. If they are open already, you go
there instead.

    [plugins.enabled]
    templates = ["processes"]    # [] if no pane has a `command`

    [templates.list.shop]
    directory = "~/src/shop"

    [[templates.list.shop.tabs]]
    name = "edit"
    panes = [
        { command = ["vim"] },
        { side = "right", directory = "api" },
        { side = "down", command = ["npm", "run", "dev"] },
    ]

    [[templates.list.shop.tabs]]
    name = "notes"

    [input.keys]
    "ctrl+shift+m" = "templates.open"
    "ctrl+alt+1" = { run = "templates.open", name = "shop" }

- Each pane is split off the one before it, on its `side`. With `of = 1` it is split off the
  first pane of the tab instead.
- `directory` counts from the folder of the template. If one is missing, you are
  told which, and the rest stays closed.
- `command` is a program with its words, not a line for the shell. Without it, the shell
  runs. When the program ends, its pane does not turn into a shell.

A template counts as open while the first pane of one of its tabs is there.

After [tmuxinator](https://github.com/tmuxinator/tmuxinator).
