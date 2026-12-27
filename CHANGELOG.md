# Changelog

What changed in each version of ori-term, newest first.

## 0.11.0 (2026-12-27)

ori-term 0.11.0 can duplicate tabs, open a tab instead of a window when started again, and be set as the default terminal on Linux and macOS (not Windows). CPU time is lower, and limits are tighter for scripts, AI assistants, plugins, and file transfers.

- With `app.new_start` set to `tab` (default: `window`), starting ori-term again opens a tab in the last window, brings that window to the front, and passes the folder and command; `--new-window` opens a new window once. Under `tab`, any program on the account can run commands in new tabs (noted in settings). Minimized windows restore on Windows and macOS; Windows administrator starts always open a new window. Tested on Linux, Windows 11, and macOS 14.
- `Duplicate tab`, in the tab menu and the command palette, opens a copy right beside the current tab with its splits, folders, profile, name, and color. Previous output is not copied. A command typed at a prompt is carried over and waits for Enter, except in `cmd`. Tabs in a tmux session cannot be duplicated. Tested on Linux, Windows 11, and macOS 14.
- Setting `tabs.numbers` to `always` (default: `never`) shows each tab's shortcut digit on the tab: 1 to 8, and 9 on the last tab when nine or more are open.
- The command palette now lists both directions of an action as separate rows, each with its shortcut, such as the next and previous tab. Actions that only return a value to scripts are no longer listed.
- Text throughout the app is clearer: every setting choice is explained, and the plugin list shows all permissions for each plugin, gravest first. Several actions have new names, such as `Open a new window sharing this tab` in place of `Mirror tab`; their IDs in settings files and scripts are unchanged.
- `window.picture_fit` now uses `center` instead of `centre`. Settings files and scripts with `centre` continue to work.
- Screen readers now announce each setting with its group, report the window title, and read only the lines of output that changed. On Linux, line-by-line printing added no measurable CPU time with a reader connected. Tested and measured on Linux using a test program that reads the window like a screen reader.
- Multi-character emoji take less CPU work to read: 35 percent fewer instructions for a stream of them, measured. An emoji with a skin tone is joined regardless of how its bytes arrive.
- Search on the settings screen uses 27 percent less CPU work, measured in instructions for typing and deleting a letter, because only visible rows are drawn.
- Updating only a list or bar takes less CPU time, because bars and what is open over panes are drawn separately.
- Lower CPU time with thousands of small images and when `colors.contrast` is set.
- For scripts: `tab.show` now requires a `tab` argument and `pane.show` requires a `pane` argument. Without that argument they fail and name what is missing instead of doing nothing silently. `tab.duplicate` is a new action.
- Security: quit ori-term and start it again after updating. Any window left open during the update keeps running the older version, so the new security limits for scripts, AI assistants, and plugins take effect only after a restart.
- Security: `files.read`, `files.list`, `settings.list`, `shell.list`, and `settings.get` for `shell.environment`, `input.keys`, and `input.modes` now require `everything` in `control.outside` instead of `reading`. Under `reading`, scripts and AI assistants still see window text, window images, and any other single setting, not files, shortcuts with typed text, or program environment variables. Update `control.outside` if needed.
- Security: `arranging` in `control.outside` now covers moving, resizing, and switching tabs and panes, and what is placed from outside never does more than outside programs may do at that moment. `keys.enter`, `view.show`, `picker.open`, `picker.items`, `picker.preview`, `input.wheel`, `input.focus`, `pane.watch`, and `settings.cancel` now need `everything` (`ori-term mcp --allow everything` for models); raise access to keep using them.
- Security: plugins receive screen text only with the `screens` permission, across every action and event. Revoking a permission takes effect at once, including for code already running. While a program asks for a password, a plugin without permission to run programs cannot open its list, and a message explains why (including the `recent` and `snippets` examples).
- Security: dropped file names are typed in a form the pane's shell reads only as a name; when no such form exists, nothing is typed and a message says so. Commands offered again after a restart follow the same rule. Tested on Linux with bash, zsh, sh, dash, ksh, mksh, fish, and tcsh, and on Windows with `cmd` and Windows PowerShell 5.1.
- Security: approving a file transfer covers only the files named in the confirmation; ori-term asks again for files named later. When no file names are known beforehand, approval covers the whole transfer and the confirmation says so. Long file names keep both their start and end visible.
- Windows and macOS: for security, files sent to this computer through file transfer now get the mark each system uses for files from elsewhere, so the system can ask before running them.
- `ori-term -e` with a command in its own window now returns that command's exit code, or 1 if the window is closed before the command ends, instead of always returning 0; `git` now knows when an editor opened that way gives up.
- Windows: `ori-term -e` with a command run from PowerShell or `cmd` now waits until the command ends and returns its full exit code instead of returning 0 immediately, so scripts can check whether it succeeded. Starting ori-term without a command still returns immediately. Tested on Windows 11.
- Linux: a first install asks whether to make ori-term the default desktop terminal (Enter accepts); updates and `--quiet` do not ask. Run `~/.local/lib/ori-term/current/ori-setup` in full with `--default` or `--no-default` to change it later; uninstalling restores the earlier terminal unless another was chosen since. On KDE Plasma, Ctrl+Alt+T still opens Konsole. Tested on Fedora 44 with KDE Plasma, Xfce, Cinnamon, MATE, LXQt, and GNOME.
- Linux (Cinnamon and MATE): ori-term appears in the menu right after installation without a new login, including on a new account. Tested on Fedora 44.
- Linux (Cinnamon): a new window takes keyboard focus when opened by the user, and leaves focus where it is when a script opens a window while the user types elsewhere. Tested with Cinnamon 6.6.
- Linux on Wayland: a window started from the menu receives keyboard focus on GNOME and KDE Plasma even when the desktop enforces strict focus rules. Tested on Fedora 44.
- Linux on X11: lower CPU time until the first draw, because dead-key and Compose tables are read only when needed.
- Linux on X11 and Windows: ori-term draws no faster than the screen can show. Measured on Linux under X11 without a GPU: printing two million short lines takes the main thread about a third of its previous work. A fully covered X11 window is not drawn at all.
- Linux without a GPU: ori-term draws directly instead of loading a CPU graphics driver, except when shaders or window opacity below 100 percent are used. Measured: 25 to 59 MB instead of 92 MB, and 5 threads instead of 73.
- Linux: ori-term raises its own open-file limit so more than about 250 terminals can stay open at once. Programs running in panes keep the previous limit.
- macOS: on the first window of a new install, ori-term asks once whether `.command` files, `.tool` files, and ssh links should open in ori-term; updates do not ask. `app.default_terminal` toggles this setting, and turning it off restores the earlier apps unless another was chosen since. An ssh link only places the command at the prompt waiting for Enter. Tested on macOS 14.8 with an Intel processor in a virtual machine.
- After an ori-term crash, a returning shell now keeps the cursor shape, title, mouse and keyboard modes, and the terminal's own colors last set by a program: default text color, default background color, and color table (not the colors of text on screen).
- ori-term now starts and stays usable when the service behind background sessions stops responding. The first window opens after about 5 seconds instead of failing to appear within 30. New tabs work, though programs in them end when ori-term closes, and the status bar reports that state. Existing background sessions keep running and return once the service responds. Tested and measured on Linux.
- A link covering very long output no longer stalls the window. Checking a link spanning 100,000 rows now takes 0.67 ms instead of 1.36 seconds, and showing jump labels on a screen covered by one link takes 0.9 ms instead of 7.6 seconds, measured.
- A pane opened with scrollback in an editor now closes when the editor quits, even when panes are set to stay open after their program ends. If the editor exits with an error, the pane stays open.
- Linux: a pane whose folder was deleted no longer shows `(deleted)` after the folder name.
- In a short window, the list of sections on the settings screen now scrolls with the mouse wheel while the pointer is over it, and a scrollbar shows there is more; before, the wheel could not reach the last sections. Tested on Linux in a window 420 pixels high.
- Windows: with the newer Microsoft console bundled by the installer (used by default), a new tab or split occasionally showed a prompt in 0.10.2 and ignored all keys because that console started the shell before it was ready. ori-term now waits for it. Measured on Windows 11: 5 of 1,400 new shells failed before, none of 1,400 now. Trade-off: a single new tab usually opens 2 to 13 ms later, and restoring 20 tabs takes about 0.36 s longer.
- Windows: a `.bat` or `.cmd` file started as a shell or command now receives its arguments as given, including characters such as `&` and `%`. Any argument with a line break is rejected.
- Windows: when a window ends abruptly, such as in a crash, surviving `cmd` and PowerShell panes now restore their last screen, including the prompt and a half-typed line, instead of opening empty. Restored screens use 16 colors only, show some PowerShell grays in the normal text color, and replace most emoji with a replacement character. Tested on Windows 11.
- Windows: after such a crash or abrupt exit, scrollback returns only when `app.restore` is set to `text`. Lines saved by `app.restore` that are still on screen appear once, not twice. Tested on Windows 11 with `cmd`.
- Windows: uninstalling ori-term with settings removal while a window is open no longer recreates the data folder or notification entries when that window closes. The final screen of the uninstaller names the folder Windows will delete at the next sign-in. Any window still open keeps working without showing further notifications. Tested on Windows 11.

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
