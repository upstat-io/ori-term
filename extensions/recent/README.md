# Recent tabs

`recent.last` goes back to the tab you were in before, and again to where you came from.
`recent.open` lists all tabs by when you last used them. With `recent.switch` you hold Ctrl
and press Tab until you are there, as in browsers.

    [plugins.enabled]
    recent = []

    [input.keys]
    "ctrl+shift+r" = "recent.last"
    "ctrl+alt+r" = "recent.open"
    "ctrl+tab" = "recent.switch"
    "ctrl+shift+tab" = { run = "recent.switch", back = true }

`recent.last` and `recent.switch` stay in their window; the list has the tabs of all. Tabs
that you only pass while Ctrl is held keep their place in the order.

After an [example of iTerm2](https://iterm2.com/python-api/examples/mrutabs.html).
