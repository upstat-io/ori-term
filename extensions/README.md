# Extensions

Plugins for ori-term that do not come with the app. Copy the folder of one into the folder
`plugins` beside your settings, and turn it on with the rights that its `plugin.toml` asks
for, on the settings screen or in the file:

    [plugins.enabled]
    snippets = ["input", "clipboard"]

Commands have no keys at first. You give them some in the settings, under `[input.keys]`.

- `attention` names the pane that waits for you, and goes there
- `hosts` lists the hosts of your ssh configuration, to connect to
- `load` shows processor, memory and battery in the status bar, on Linux
- `logs` keeps what a pane prints in a file
- `names` names tabs after their project and program
- `navigate` goes between the splits of vim and the panes around it with the same keys
- `nested` gives all keys but one to tmux, zellij or screen
- `passwords` fills in a password from your own store, where a program hides it
- `recent` goes back to the tab used before, and lists tabs by use
- `snippets` puts commands you keep at the prompt, with blanks to fill in
- `templates` opens the tabs, splits and programs of a project at once
- `triggers` marks a pane or runs something when a line fits a pattern

Each is written anew from what the original does. Their READMEs name it.
