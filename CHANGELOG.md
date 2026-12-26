# Changelog

What changed in each version of ori-term, newest first.

## 0.10.2 (2026-12-26)

This small release fixes ori-term startup on Linux under X11.

- Linux under X11 only: ori-term now starts on desktops without the `libxkbcommon-x11` package, such as plain Fedora 44 with Xfce or MATE. On those desktops, 0.10.0 and 0.10.1 exited at startup before a window opened, with the message `Library libxkbcommon-x11.so could not be loaded`.
- Without `libxkbcommon-x11`, ori-term reads the keyboard layout from the desktop and follows layout changes while running. Tested in virtual machines on Fedora 44 with Xfce and MATE: Shift, Caps Lock, AltGr, dead keys, Compose, Ctrl shortcuts, several layouts at once, and the quick terminal shortcut.
- Keyboard changes made with `xmodmap` or `xkbcomp` have no effect in ori-term without `libxkbcommon-x11`. ori-term prints a note about that limit to the terminal it was started from. With `libxkbcommon-x11` installed, behavior matches 0.10.1, so anyone who installed the package by hand can keep it.
- Nothing changed in ori-term under Wayland, on Windows, or on macOS.

## 0.10.1 (2026-12-26)

This small release after 0.10.0 fixes bugs when restoring windows and shells.

- Shells in a background session returning at another pane width show all scrollback lines. Older lines used to stay out of reach until window width or font size changed again. The fix also covers shells started in 0.9.1 or 0.10.0 and tmux session tabs.
- After an ori-term crash, saved output returns above a shell in a background session as well. Until now, it was lost there. This change applies only when `app.restore` is set to `text`, which saves pane output.
- When a remote host rejects the folder that ori-term is to be copied into, the message always shows the folder before the reason. ori-term previously relied on remote hosts to name the folder, and some returned only the reason.

## 0.10.0 (2026-12-26)

ori-term 0.10.0 adds save and undo for settings, tab colors and mirroring, pane restart, and per-character fonts. Its Windows installer brings a newer Microsoft console; ori-term uses less memory on macOS and less CPU to read output.

- 0.9.1 does not self-update or report newer versions. Get 0.10.0 manually from https://oriterm.com/install/: run the Linux or Windows installer over 0.9.1, or replace Ori Term in Applications from the macOS disk image. Settings are kept.
- macOS: quit ori-term first (Finder refuses while in use), drag the new app onto Applications, and choose Replace. If the close setting keeps programs running, active ones go on, idle shells close, and the window returns at next start.
- macOS asks about every version installed by hand, as at first start; the Install page has the steps.
- Changes on the settings screen apply together only when Save is pressed, unlike 0.9.1 where each applied at once. Cancel discards them. Any exit with unsaved changes asks first: closing the screen, its tab, the window, or the app.
- On Linux, macOS, and Windows, shells still open from 0.9.1 keep running in 0.10.0 after installation. Shells opened afterward get everything new. Tested on Linux, and in virtual machines on macOS and Windows.
- Going back to 0.9.1 does not show shells opened in 0.10.0. Those shells keep running and appear again in 0.10.0.
- The last settings save can be undone and redone until you quit ori-term. Use `Undo last save` on the settings screen or run the `Undo or redo last settings save` action.
- The color scheme editor follows the same rule: its sample shows each color as it is picked, while open tabs and panes get the color scheme once saved.
- The `Keep exited panes` setting controls which panes stay open after their program ends: failed ones (as before), all, or none. In a pane that stayed open, Enter runs the program again.
- The `Restart pane` action starts a pane's program again in the same place and folder. Previous output stays above. If something is running in the pane, ori-term asks first.
- Dragging a tab along the tab bar shows an outline of where it will land when released.
- The window can also be moved by dragging tab bar buttons such as the plus, so a full tab bar still has a place to grab it.
- Linux and macOS: the `Mirror tab` action shows a tab's programs in a new window too. You can type in both windows; the size follows the one typed in last. Not on Windows yet. Unavailable for tabs with panes on a remote host or in tmux.
- Stop typed keys from reaching a pane with the `Toggle read-only pane` action.
- Tabs can display a color stripe chosen from a list, from the tab menu, or by a per-profile setting so tabs of one profile stand out at a glance.
- macOS: window buttons work in full screen, blurred and reduced-opacity backgrounds render in every window, and resizing no longer leaves a duplicate status bar at the edge.
- ori-term windows on macOS can be tiled from the green button and a new Window menu.
- Lower memory use on macOS than in 0.9.1. A build from 0.10.0 development, not the final release, used 39 MB with an 800x500-pixel window, 64 MB at 2400x1400, and 69 MB with 31 tabs. Measured on a Mac with an M4 processor and macOS 27.0.1.
- On macOS 27, ori-term no longer exits on its own when the system changes a list, such as the clipboard, while ori-term reads it.
- The Windows installer adds a newer Microsoft console for Sixel and kitty-protocol images, `tmux -CC`, and multi-size text. The `Windows console` setting picks it or the system console, also used if the newer one cannot start.
- With that newer console on Windows, 100 MB of plain text finishes in 1.2 seconds instead of 8.1 (measured in a virtual machine), and resizing the window while a program prints no longer drops lines.
- Windows: dragging an ori-term window by its bar keeps it under the pointer.
- If ori-term on macOS must ask before quitting while no window is visible, the window that asks comes to the front.
- A hidden quick terminal is not closed without asking first.
- Programs can query more terminal state, including cursor state, tab stops, and colors, restore them later, and receive a more exact report of what ori-term supports.
- On Windows, Ctrl and Alt no longer stay stuck after switching to another window, and a key held during the switch types nothing in the new window.
- Windows: a maximized ori-term window entering full screen also covers the taskbar, no old Windows edge shows through a reduced-opacity window, and the system title bar is dark when ori-term is dark.
- OpenGL windows on Linux using Mesa drivers honor lowered opacity instead of staying solid. If a window stays solid after its opacity is lowered, the settings screen states why.
- On Linux X11, the quick terminal gets keyboard focus on its shortcut, hides on the first press, honors `Hide when inactive`, and avoids desktop bars reported by the window manager. Tested on KWin, xfwm4, and IceWM, not GNOME.
- Linux X11: ori-term no longer hangs at startup or while typing when an input method (ibus or fcitx) starts, exits, or does not respond.
- The tab close cross is larger, with a 24-pixel click width instead of 16 pixels except in narrow tabs.
- The plus button in the tab bar no longer stays lit after a click shifts it away from under the pointer.
- Without a GPU, ori-term redraws only changed lines; drawing a typed letter takes less than half the processor work.
- On Linux, the installer no longer deletes a running version when the home folder is reached through a symbolic link.
- Chinese, Japanese, and Korean text renders italic or bold only where requested; showing a script in italics first no longer slants all later text of that script.
- New text settings cover letter spacing, underline thickness, bright or chosen bold text colors, and centering text in its pane. Importing a color scheme brings its bold text color along.
- Individual characters or character ranges can use a dedicated font, such as for icons, emoji, or Chinese.
- Consecutive flags are told apart correctly, Latin letters beside Indic words stay in their columns, and zero-width marks no longer widen the letter before them.
- Fonts installed while ori-term is running are detected on the next start.
- Unfocused panes can be dimmed; off by default.
- Backgrounds set by programs such as nvim or tmux can share the pane's opacity; off by default.
- Per-pane image memory is now a setting, 160 MB by default.
- On macOS, items offered by a program can be dragged out of a pane into other apps, matching Linux since 0.9.0; not yet available on Windows.
- A link under the pointer is marked without holding a key, and the status bar shows how to open it: Ctrl+click, or Command+click on a Mac.
- Shells in background sessions keep as many lines as the scrollback setting allows, up to 256 MB each, rather than stopping at the last 10,000.
- Clearing a pane also clears its stored lines in the background session and on a remote host, so cleared lines do not return later.
- Windows: clearing a pane also clears the screen when only Command Prompt runs in it with the newer console. In PowerShell, other programs, or the system console, only scrollback clears; the status bar says so and how to clear the rest.
- The code that reads output uses less CPU than in 0.9.1: about two-thirds less for plain text lines, and 18% to 28% less for non-Latin text (such as Chinese and Cyrillic) and box-drawing characters. Measured in CPU instructions, not time.

## 0.9.1 (2026-12-25)

This small release after 0.9.0 gives ori-term a new icon.

- The icon on Linux, Windows, and macOS has a white prompt arrow folded from a strip of paper with a gray shaded side, and a green cursor, on black. A thin light edge keeps it distinct from dark task bars.
- On Linux, windows show the app icon in the task bar even if ori-term was copied to the computer without being installed. An installed icon or one from your icon set still takes priority.

## 0.9.0 (2026-12-25)

ori-term 0.9.0 brings per-user installers, a color scheme creator, multi-file settings, and lower CPU time for heavy output and keystrokes.

- Small dedicated Linux and Windows installers (per-user, no admin rights) and a macOS disk image. The app appears in the menu with its icon. On removal, settings, plugins, and saved data stay unless deleted too.
- The settings screen adds new groups, search, and previews. A color scheme creator edits every color by eye or by number and shows changes on real text at once.
- Both the interface and text use system fonts by default. Bold and italic text can each have their own font.
- New settings: a scrollbar with marks for commands and search matches, copy on selection, actions on mouse buttons, a right-click menu, cursor shape and blinking, and a font size for each pane.
- You can open a pane's scrollback in your own editor.
- In full screen, the tab bar and status bar can stay visible, stay hidden, or appear only while the pointer is at their edge.
- One settings file can include another, so you can keep settings in several files.
- On Linux, drag what a program offers out of its pane into other apps.
- Programs written for old terminals can use double-width and double-height lines, characters they supply themselves, and older sequences for rectangles and pages.
- Heavy output and each key press use less CPU time than in 0.8.0.
- Resizing a window on Windows no longer loses lines. Known limit: in PowerShell, after a window is made smaller and larger again, what you type may appear some rows below the prompt.

## 0.8.0 (2026-12-24)

ori-term 0.8.0 adds background sessions, workspaces, remote hosts over ssh, tmux sessions, floating panes, file transfers, images, and shaders.

- Background sessions on Linux, macOS, and Windows keep programs running if ori-term crashes or is killed, showing them on reopen. Reboots end them. Closing a window ends them unless you leave them running.
- Windows, tabs, splits, names, and folders return after a restart of ori-term or the computer. A window can be saved as a named workspace and opened again.
- Open panes on remote hosts over your own ssh. They stay when the connection breaks, then reconnect.
- tmux sessions in control mode (`tmux -CC`) show their windows as tabs and their panes as splits, on Linux and macOS.
- Floating panes. One system-wide shortcut shows and hides a quick terminal. Tab layouts place panes in columns, rows, a grid, or one large pane with others beside it.
- ori-term finds every installed shell and offers it for new tabs, with no profile required.
- Programs can use the clipboard, send notifications, and accept dropped files, including over ssh. Reading the clipboard requires your permission.
- File transfers with iTerm2's protocol let programs send files to this computer or request them from it, including over ssh, on Linux, macOS, and Windows. ori-term asks first unless set otherwise.
- kitty's `kitten` tools for files, the clipboard, and dragging work in panes, on Linux and macOS.
- Background images or shaders behind text, and window opacity. iTerm2 inline images work on Linux, macOS, and Windows; Sixel images and kitty animations work on Linux and macOS.
- Right-to-left and Indic text, plus 123 older character sets. On Linux and macOS, programs can print output larger or smaller than the rest of the pane.
- Shortcuts can depend on the pane they are pressed in. Text matching a pattern can be given its own color.
- Window buttons match those of the desktop on KDE, GNOME, and Windows 11.
- Another example plugin switches between vim splits and surrounding panes with the same keys. Example plugins are not included with ori-term.

## 0.7.0 (2026-12-23)

ori-term 0.7.0 adds a settings screen, scrollback search, keyboard selection, input broadcast, kitty graphics on Linux and macOS, and plugin installs from git.

- Settings screen with every setting, profiles, and a preview. ori-term watches the settings file for changes. A mistake in the file is named and affects only that setting.
- Import color schemes from other terminals. Light and dark match the desktop. Pick fonts from a list that previews each one.
- Scrollback search finds text and marks every match.
- Ctrl+click opens links and file names in the output. The status bar shows where each leads before it opens.
- The shell marks its own prompts. Move from prompt to prompt. Select, copy, or collapse a command's output, and get a notification when a long command ends.
- Selection and copy by keyboard alone: use vi or editor keys, or pick links and file names with jump labels.
- Name tabs and place the tab bar on any side of the window. A closed tab can be reopened with its programs still running.
- Input broadcast sends typed keys to several panes at once. Any paste that would run lines asks first.
- Images using kitty's graphics protocol, on Linux and macOS only.
- Install plugins from git. They reload as their code changes and can add lists, panels, and parts of the status bar.
- External programs can control ori-term only after you give permission.

## 0.6.0 (2026-12-23)

ori-term 0.6.0 adds Windows and macOS support, a command palette, Lua plugins, Model Context Protocol control, and limits on what program output can do.

- ori-term also runs on Windows and macOS. On macOS, it uses the system window with tabs in the title bar, including in full screen.
- Type a few letters in the command palette to find any action or tab.
- Lua plugins each run under limits and hold only the permissions you give them.
- Screen readers and dictation have access to the whole window. Shortcuts work on keyboard layouts with other letters.
- Over the Model Context Protocol, language models can drive ori-term within what you allow.
- Program output has less reach, with limits on memory, replies from ori-term, the clipboard, and network paths.
- When the graphics driver fails, ori-term keeps running. A program that cannot start leaves its message readable.

## 0.5.0 (2026-12-22)

ori-term 0.5.0 adds tabs and splits, shows windows sooner, uses less memory, and stays idle when nothing happens.

- Tabs sit in a tab bar, and splits have draggable dividers between panes.
- Drag a tab or pane into a split, onto another tab bar, or out into its own window.
- Hovering the pointer over an inactive tab shows a live preview.
- While the graphics driver starts, the CPU does the initial drawing so a window appears sooner.
- Scrollback takes less memory, and closing a tab frees its memory. ori-term does no work when idle.

## 0.4.0 (2026-12-22)

ori-term 0.4.0 is the first version to open a window with a shell inside.

- Typing, selection, clipboard, scrolling, and a blinking cursor.
- GPU text drawing, with only changed rows redrawn.
- Color emoji, plus lines, blocks, and box characters drawn to fit each cell exactly.
- Control from external scripts: type, wait for output, query state, and take a screenshot of the window.

## 0.3.0 (2026-12-22)

ori-term 0.3.0 can run shells and draw fonts; it still has no window.

- Starts shells and other programs and talks to them on Linux, macOS and Windows.
- Font lookup, shaping and drawing, with IBM Plex Mono included.
- Text without special codes is read faster, and memory for long strings from programs is capped.

## 0.2.0 (2026-12-22)

ori-term 0.2.0 adds the terminal core without a window.

- Program output parsing, including colors, styles, and escape sequences.
- Screen and scrollback: long lines wrap again when the width changes, and wide and combining characters are supported.
- Mouse reports and kitty's keyboard protocol.
- A single list of all actions and settings that later parts are built from.

## 0.1.0 (2026-12-22)

The first version of ori-term had no terminal yet, only groundwork for writing one. There was nothing to run.
