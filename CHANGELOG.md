# Changelog

Each ori-term version, newest first, with its number, date, and changes.

## 0.9.1 (2026-12-25)

ori-term 0.9.1 introduces a new icon on Linux, Windows, and macOS, with taskbar display on Linux even without installation.

- New icon on all three systems: a prompt arrow folded from a paper strip, white with a gray shaded side, and a green cursor on black. A thin light edge sets it apart from dark taskbars.
- Linux windows display the icon in the taskbar even when ori-term was copied to the computer and never installed. An installed icon or one from your icon set still takes precedence.

## 0.9.0 (2026-12-25)

ori-term 0.9.0 adds per-user installers, a color scheme editor, new font and pane settings, lower processor use, and a Windows resize fix.

- Small per-user installers for Linux, Windows, and macOS require no administrator rights. Each adds ori-term with its icon to the application menu and leaves no trace when removed.
- The settings screen adds new groups, search, and previews. A color scheme editor adjusts every color by eye or by number and shows changes on real text right away.
- System fonts apply by default to the interface and text. Bold and italic text can each use a separate font.
- New settings: a scrollbar with marks for commands and search matches, copy on select, mouse-button actions, a right-click menu, cursor shape and blinking, and per-pane font size.
- Open a pane's scrollback in your own editor.
- In full screen, the tab bar and status bar can stay visible, stay hidden, or appear only when the pointer reaches their edge.
- Settings can be spread across multiple settings files, with one including another.
- On Linux, what a program offers can be dragged out of its pane into other apps.
- Added for programs written for old terminals: double-width and double-height lines, program-supplied characters, and older sequences for rectangles and pages.
- Heavy output and each keystroke use less processor time than in 0.8.0.
- Resizing a window on Windows no longer loses lines. Known limit: in PowerShell, shrinking and enlarging a window may place typed text a few rows below the prompt.

## 0.8.0 (2026-12-24)

ori-term 0.8.0 adds background sessions, workspaces, remote host panes, `tmux -CC` support, floating panes, a quick terminal, and Sixel and iTerm2 images.

- Background sessions keep programs running after a crash or kill on Linux, macOS, and Windows, and return when ori-term opens. A window can also close with programs left running. Reboots end them.
- Windows, tabs, splits, names, and folders are restored after restarting ori-term or the computer. Any window can be saved as a named workspace and reopened later.
- Open panes on a remote host over your own ssh. If the connection drops, those panes stay running and reconnect.
- Running `tmux -CC` shows a tmux session's windows as tabs and its panes as splits.
- Tabs now support floating panes and layouts in columns, rows, a grid, or one large pane with others beside it. A system-wide shortcut shows and hides a quick terminal from any app.
- Every installed shell is detected and offered when opening a new tab, without writing a profile.
- Programs can access the clipboard, send notifications, start file transfers in either direction, and accept dropped files, over ssh too. Reading the clipboard and file transfers require permission.
- Sixel and iTerm2 images and kitty animations now appear in panes. You can also place an image or shader in the background and lower window opacity.
- ori-term now renders right-to-left and Indic text, 123 older character sets, and text in several sizes.
- Shortcuts can vary by the pane where they are pressed, and text matching a pattern can be given its own color.
- Window buttons match the desktop on KDE, GNOME, and Windows 11.
- A new example plugin moves between vim splits and neighboring panes using the same keys. Example plugins are not included with ori-term.

## 0.7.0 (2026-12-23)

ori-term 0.7.0 adds a settings screen, scrollback search, keyboard selection, input broadcast, kitty images, plugins, and permission checks for outside programs.

- A settings screen covers every setting with a preview and profiles. The settings file reloads as it changes. Any mistake in the file is named and affects only that one setting.
- You can import color schemes from other terminals, and light and dark follow the desktop. Choose fonts from a list that previews each one.
- Search the scrollback for text, with all matches marked.
- Hold Ctrl and click to open links and file names in the output. The status bar shows where each one leads before it opens.
- The shell marks its prompts on its own. Move from prompt to prompt, and select, copy, or collapse a command's output. ori-term also tells you when a long command ends.
- Keyboard selection and copying work with vi or editor keys, or through jump labels on links and file names.
- Name tabs and place the tab bar on any side of the window. A closed tab can be reopened with its programs still running.
- Input broadcast sends typed keys to several panes at once. Pasting text that would run lines asks for confirmation first.
- Panes can show images using the kitty graphics protocol.
- Plugins install from git and reload when their code changes. They can add lists, panels, and status bar items.
- Outside programs can control ori-term only after you give permission.

## 0.6.0 (2026-12-23)

ori-term 0.6.0 runs on Windows and macOS and adds a command palette, Lua plugins, Model Context Protocol control, and tighter output limits.

- Windows and macOS support. On macOS, ori-term uses a native window with tabs in the title bar, including in full screen.
- The command palette finds any action or tab from a few typed letters.
- Lua plugins, each with limits and only the permissions given to it.
- Screen readers and dictation can use the whole window. Shortcuts work on keyboard layouts with other letters.
- Language models can drive the terminal over the Model Context Protocol, as far as you allow.
- Program output has less reach, with limits on memory, terminal replies, the clipboard, and network paths.
- ori-term keeps running when the graphics driver fails. If a program cannot start, its message stays readable.

## 0.5.0 (2026-12-22)

ori-term 0.5.0 adds tabs and splits, shows windows sooner, uses less memory, and does no work when nothing happens.

- A window can now hold tabs and splits, with a tab bar and dividers you can drag.
- Drag a tab or pane into a split, onto another tab bar, or out into its own window.
- When the pointer rests on a hidden tab, a live picture of it appears.
- New windows appear sooner: the processor draws the first pictures while the graphics driver starts.
- Scrollback uses less memory, closing a tab frees its memory, and nothing runs when nothing happens.

## 0.4.0 (2026-12-22)

ori-term 0.4.0 is the first version with a window and a shell in it.

- You can type, select text, use the clipboard, and scroll. The cursor blinks.
- The GPU draws text, redrawing only rows that changed.
- Color emoji are shown, and lines, blocks, and box characters are drawn to fit each cell exactly.
- Scripts can drive ori-term from outside. They can ask for its state, type, wait for output, and take a picture of the window.

## 0.3.0 (2026-12-22)

ori-term 0.3.0 can run shells and draw fonts, though it still has no window.

- On Linux, macOS, and Windows, ori-term starts shells and other programs and talks to them.
- The app finds, shapes, and draws fonts. IBM Plex Mono comes with it.
- Reading text without special codes is faster, and memory for long strings from programs is capped.

## 0.2.0 (2026-12-22)

ori-term 0.2.0 adds the terminal core, without a window.

- The core reads program output with colors, styles, and escape sequences.
- It keeps the screen and scrollback, rewraps long lines when the width changes, and handles wide and combining characters.
- Mouse reports and kitty's keyboard protocol are included.
- One list holds all actions and settings that later parts are built from.

## 0.1.0 (2026-12-22)

The first version contained only the groundwork for ori-term. There was no terminal yet and nothing to run.
