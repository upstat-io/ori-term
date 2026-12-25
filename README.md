# ori-term

ori-term is a terminal emulator written in Rust for Linux, Windows, and macOS. It draws on the GPU and falls back to the CPU when no GPU is available.

<img src="https://oriterm.com/screenshots/multiplexer-2296.webp" width="1148" alt="An ori-term window with three tabs and three panes: vim with a Python file on the left, and a git log and a finished test run on the right.">

## Installation

Downloads and checksums for each release are listed on the Install page.

[Install page on oriterm.com](https://oriterm.com/install/)

## Updates

ori-term does not update itself, check for new versions, or contact a server about them. To update, download a newer version from the website's Install page and install it over the current one; settings are kept. Watch this repository's GitHub releases or read the feed of changes on the website for new versions.

## Features

- **Panes, tabs, and windows**: Work in splits, tabs, floating panes, or a quick terminal shown and hidden from any program with one shortcut. Drag any tab or pane into another window or out into its own. [Docs](https://oriterm.com/features/multiplexer/)
- **Sessions**: Background sessions keep programs running if a window closes or the app crashes, and windows come back. Save named workspaces, run panes on remote hosts over ssh, and show the windows of a tmux session as tabs and splits. [Docs](https://oriterm.com/docs/daemon/)
- **Keyboard and search**: A command palette lists every action. Search the scrollback, select and open links with the keyboard, and move from prompt to prompt. [Docs](https://oriterm.com/docs/keybindings/)
- **Appearance and settings**: A settings screen with a preview, color schemes imported from other terminals, and light and dark colors that follow the desktop. Text rendering supports ligatures, right-to-left and Indic scripts, and color emoji. [Docs](https://oriterm.com/docs/theming/)
- **Images and output**: Images use kitty, Sixel, and iTerm2 protocols; programs, over ssh too, can show notifications, write the clipboard, and start file transfers. Clipboard reads and each file transfer ask first; notifications and writes do not. [Docs](https://oriterm.com/docs/images/)
- **Plugins and automation**: Lua plugins run with only the permissions you give. Every action can be run from a shell or by a Model Context Protocol client, which stays off until allowed. [Docs](https://oriterm.com/docs/plugins/)

The documentation on oriterm.com lists every setting, action, shortcut, and event.

[Documentation on oriterm.com](https://oriterm.com/docs/)

## Platform testing

| | |
| --- | --- |
| Linux | KDE on Wayland on real screens, daily use on NVIDIA; Intel graphics tested on a second computer, not daily. Built for X11: file drop, clipboard, numpad, and quick terminal shortcut tested without a screen, not on an X11 desktop. |
| Windows | Windows 11 in virtual machines, without a real GPU. |
| macOS | macOS 14 in virtual machines on Intel, without a GPU; not tested on Apple processors. |

On Windows, every terminal gets output through the Windows console, even over ssh and in WSL. That console drops what it does not recognize. So these do not work in ori-term on Windows yet: Sixel images, kitty protocol images, `tmux -CC`, text in several sizes, and kitty's `kitten` file, drag, and clipboard tools. Images and file transfers using iTerm2's protocol do work.

## Building

Building requires current stable Rust and a C compiler. No library development files are needed, including on Linux.

```sh
cargo run --release
cargo test --workspace
```

## Source structure

The `crates` folder holds the parts of the app, each in its own crate. `ARCHITECTURE.md` explains how they fit together, and `SECURITY.md` lists the rules the code follows.

| | |
| --- | --- |
| [`ori-api`](crates/ori-api) | Drives a running terminal from outside using one JSON message per line over a private socket. |
| [`ori-app`](crates/ori-app) | The `ori-term` program: windows, input, and wiring the other crates. |
| [`ori-com`](crates/ori-com) | Windows shell wrapper for `ori-term`; starts the app and waits when a response is needed. |
| [`ori-config`](crates/ori-config) | Reads the settings file naming every error, changes it one line at a time, and watches for edits. |
| [`ori-core`](crates/ori-core) | Registry of actions, settings, and events shared by the other crates. |
| [`ori-daemon`](crates/ori-daemon) | Owns shells in background sessions so they outlive the windows showing them. |
| [`ori-font`](crates/ori-font) | Font discovery, fallback, text shaping, and glyph rendering. |
| [`ori-lua`](crates/ori-lua) | Runs Lua plugins, each on its own thread, with limits and permissions. |
| [`ori-mcp`](crates/ori-mcp) | Exposes terminal actions over the Model Context Protocol. |
| [`ori-mux`](crates/ori-mux) | Windows, tabs, and panes as plain data, with moving any part anywhere. |
| [`ori-pty`](crates/ori-pty) | Starts programs on a pseudo-terminal on Unix and Windows. |
| [`ori-render`](crates/ori-render) | Draws terminal panes and the interface on the GPU. |
| [`ori-setup`](crates/ori-setup) | Per-user installer for Linux and Windows with the app bundled; also replaces and removes it. |
| [`ori-theme`](crates/ori-theme) | Reads color schemes from other terminals. |
| [`ori-tmux`](crates/ori-tmux) | Shows running tmux sessions over tmux control mode. |
| [`ori-ui`](crates/ori-ui) | Interface as data: takes a tree of views and produces what to draw and where clicks land. |
| [`ori-vt`](crates/ori-vt) | Terminal state: parser, cell grid, scrollback, and terminal modes, with no I/O or GPU. |

## Plugins

The `extensions` folder contains example plugins. They are not part of the app; plugin documentation is on the website.

[Plugin documentation on oriterm.com](https://oriterm.com/docs/plugins/)

## License

The source is licensed under the MIT License. IBM Plex Mono in `assets/fonts` uses the SIL Open Font License.
