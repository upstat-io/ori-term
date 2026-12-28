# Oriterm

> [!WARNING]
> Oriterm is an experimental project. It is not a finished product. Do not rely on it.

Oriterm is a terminal emulator written in Rust for Linux, Windows, and macOS. It draws on the GPU and falls back to the processor when no GPU is available.

<img src="https://oriterm.com/screenshots/multiplexer-2296.webp" width="1148" alt="An Oriterm window with three tabs and three panes: vim showing a Python file on the left, and a git log and a finished test run on the right.">

## Installation

Once installed, the app appears as Oriterm in application menus on Linux and Windows and in Applications on macOS. The command `ori-term` starts it from a shell. Downloads and checksums for each release are on the website's Install page.

[Install page on oriterm.com](https://oriterm.com/install/)

## Updates

Oriterm does not check for newer versions, contact a server about them, or update itself. Download a newer version from the website's Install page and install it over the current one; your settings stay. To hear about new versions, watch this repository's releases on GitHub or read the change feed on the website.

## Features

- **Panes, tabs, and windows**: Tabs hold splits and floating panes, tab groups have a name and color, and one shortcut shows and hides a quick terminal from any program. Drag a tab or pane into another window or out into its own. [Docs](https://oriterm.com/features/multiplexer/)
- **Background sessions**: Programs survive crashes and can keep running after a window closes; windows come back. Workspaces save by name, panes run on remote hosts over ssh, and tmux session windows show as tabs and splits. [Docs](https://oriterm.com/docs/daemon/)
- **Keyboard and search**: A command palette lists every action. Search the scrollback, select and open links from the keyboard, and move from prompt to prompt. [Docs](https://oriterm.com/docs/keybindings/)
- **Appearance and settings**: A settings screen has a preview, and light and dark follow the desktop. Oriterm comes with over 700 color schemes, imports more from other terminals, and draws ligatures, right-to-left and Indic scripts, and color emoji. [Docs](https://oriterm.com/docs/theming/)
- **Images and output**: Images use kitty, Sixel, and iTerm2 protocols. Programs, also over ssh, can show notifications, write to the clipboard, and start file transfers; clipboard reads and each transfer ask first, but notifications and writes do not. [Docs](https://oriterm.com/docs/images/)
- **Plugins and automation**: Plugins are written in Lua, each with permissions you set. Every action can be run from a shell or by a client over the Model Context Protocol, which stays off until enabled. [Docs](https://oriterm.com/docs/plugins/)

The website documentation lists all settings, actions, shortcuts, and events.

[Documentation on oriterm.com](https://oriterm.com/docs/)

## Platform testing

| | |
| --- | --- |
| Linux | Wayland: KDE on real screens, daily use with NVIDIA; Intel graphics tested, not in daily use. X11: keyboard and quick terminal shortcut tried on Xfce and MATE in virtual machines; dragging files, clipboard, and number pad without a screen. |
| Windows | Windows 11 in virtual machines, without a real GPU. |
| macOS | Finished packages were tested on macOS 14 in virtual machines with an Intel processor, without a GPU. Development builds of 0.10.0 ran on a Mac with Apple's M4 processor and macOS 27.0.1. |

On Windows, the installer includes a newer Microsoft console, used by default with no setup. Oriterm needs it for images, `tmux -CC`, text in several sizes, and kitty's protocols for the clipboard, file transfers, and dropping files onto a program. If `shell.console` is set to the system console, kitty and Sixel images do not show; iTerm2 images show, but following text lands on them and lines get out of order. File transfers over iTerm2's protocol work with both consoles.

## Build

Building Oriterm requires current stable Rust and a C compiler. No library development files are needed, including on Linux.

```sh
cargo run --release
cargo test --workspace
```

## Source layout

The `crates` folder holds each part of Oriterm as its own crate. `ARCHITECTURE.md` explains how the crates fit together, and `SECURITY.md` states the rules the code keeps.

| | |
| --- | --- |
| [`ori-api`](crates/ori-api) | Drives a running Oriterm from outside with one JSON message per line over a private socket. |
| [`ori-app`](crates/ori-app) | The `ori-term` program: windows, input, and wiring for the other crates. |
| [`ori-com`](crates/ori-com) | What a Windows shell runs for `ori-term`; it starts the app and waits when an answer is needed. |
| [`ori-config`](crates/ori-config) | Reads and watches the settings file, names every problem, and edits one line at a time. |
| [`ori-core`](crates/ori-core) | Registry of actions, settings, and events that the other crates read. |
| [`ori-daemon`](crates/ori-daemon) | Owns the shells so they outlive the windows that show them. |
| [`ori-font`](crates/ori-font) | Finds fonts, falls back to other fonts, shapes text, and draws glyphs. |
| [`ori-lua`](crates/ori-lua) | Runs Lua plugins, each on its own thread, with limits and permissions. |
| [`ori-mcp`](crates/ori-mcp) | Offers Oriterm actions over the Model Context Protocol. |
| [`ori-mux`](crates/ori-mux) | Windows, tabs, and panes as plain data, and moving any part anywhere. |
| [`ori-pty`](crates/ori-pty) | Starts programs on a pseudo-terminal on Unix and Windows. |
| [`ori-render`](crates/ori-render) | Draws terminals and the interface on the GPU. |
| [`ori-setup`](crates/ori-setup) | Per-user installer for Linux and Windows with Oriterm packed inside; it also replaces and removes the app. |
| [`ori-theme`](crates/ori-theme) | Reads color schemes from other terminals. |
| [`ori-tmux`](crates/ori-tmux) | Shows running tmux sessions over control mode. |
| [`ori-ui`](crates/ori-ui) | Interface as data: a UI tree goes in; what to draw and where to click come out. |
| [`ori-vt`](crates/ori-vt) | Terminal state: parser, cell grid, scrollback, and VT modes, without I/O or GPU. |

## Plugins

The `extensions` folder holds example plugins that are not part of Oriterm. Plugin documentation is on the website.

[Plugin documentation on oriterm.com](https://oriterm.com/docs/plugins/)

## License

Oriterm's source is under MIT. Four parts are by others. IBM Plex Mono in `assets/fonts` uses the SIL Open Font License. In `assets/themes`, `collection.json.gz` has over 700 color schemes under free licenses, and `credits.json` lists each license, origin, and author where stated. `libraries/wgpu-core` (31.0.1, gfx-rs developers; MIT or Apache-2.0) and `libraries/winit` (0.30.13, winit contributors; Apache-2.0) are each changed in one respect for Oriterm. Each package has `LICENSES.txt` beside the app with licenses for all built-in third-party work.
