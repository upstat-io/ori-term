# Editor navigation

Ctrl with H, J, K and L goes between the splits of vim or neovim and, from the last of them,
on to the next pane.

    [plugins.enabled]
    navigate = []

    [input.keys]
    "ctrl+h" = { run = "pane.go", side = "left", when = "split and unset:editor" }
    "ctrl+j" = { run = "pane.go", side = "down", when = "split and unset:editor" }
    "ctrl+k" = { run = "pane.go", side = "up", when = "split and unset:editor" }
    "ctrl+l" = { run = "pane.go", side = "right", when = "split and unset:editor" }

The editor has its side in the folder `editor`. In your vimrc:

    set runtimepath+=/path/to/plugins/navigate/editor

For neovim, in `init.lua`:

    vim.opt.runtimepath:append("/path/to/plugins/navigate/editor")

With `let g:navigate_no_keys = 1` before that it takes no keys, and you map
`<Plug>(navigate-left)`, `-down`, `-up` and `-right` to others, as in the settings.

The editor says by an escape sequence that it is there, so it is known through ssh and in
shells such as that of pipenv. No program and no plugin runs when you press a key. If the
editor crashes, the keys are free again once the shell marks its prompt, which ori-term has
it do by itself on your machine. It does not work inside tmux.

In a tab with one pane the keys do in a shell what they always did, so Ctrl+L clears the
screen. In a split tab they do not: take other keys, such as Alt with the same letters, if
you miss that.

After [vim-tmux-navigator](https://github.com/christoomey/vim-tmux-navigator).
