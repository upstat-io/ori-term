# Changelog

What changed in each version of Oriterm, newest first.

## 0.12.2 (2026-12-28)

0.12.2 has everything listed under 0.12.1, including the color schemes. It also fixes one more bug on macOS. Because tests on a Mac found this bug in 0.12.1, that version has no packages of its own, only source.

- macOS: If a window ended its connection while staying open, the service that keeps background sessions running could fail to notice. The shell still counted as in use until the window process exited, blocking other windows from taking it over. Nothing was lost, the bug was seen only in tests, and windows that closed or crashed were not affected. Earlier versions had this bug. Now the service detects the disconnect and lets another window connect to the shell.

## 0.12.1 (2026-12-28)

Oriterm 0.12.1 includes more than 700 color schemes. This update is worth installing on Linux, Windows, and macOS because it fixes bugs, some of which could end a running program without asking.

- More than 700 color schemes now come with Oriterm, including Dracula, Nord, Gruvbox, Solarized, Catppuccin, and TokyoNight. Earlier versions had only Brutal and Brutal Light, so any other color scheme had to be imported. Brutal remains the default for new installations, and any color scheme you already chose is kept.
- The `Choose color scheme` action lists Brutal and Brutal Light first, then any color schemes you added, and then the rest by name. Each entry is marked as dark or light. Typing finds a color scheme, and the window shows the colors of the selected one.
- A color scheme you added takes the place of an included one with the same name, such as Dracula. Only Brutal and Brutal Light cannot be replaced. Importing color schemes from other terminals works as before.
- The included color schemes were made by many people, and most come from the public iTerm2-Color-Schemes collection. Each is under a free license. The license list that comes with Oriterm gives each color scheme's license, a link to its source, and its author where the source states one. Not every source names an author.
- macOS: A new shell or program could hang permanently on startup. This rare bug affected versions 0.9.0 to 0.12.0 and was seen only in tests when several programs started at the same time. New shells and programs now start without hanging.
- On macOS, the background session service could fail to exit after its last shell ended and its last window closed. It sat idle until the app that started it quit. Rare, and seen only in tests. No shell or output was lost. Affected versions: 0.8.0 to 0.12.0. The service now exits.
- macOS: Closing a tab, a window, or Oriterm ended another user's running program, such as `sudo` or `top`, without asking. Versions 0.8.0 to 0.12.0 had this bug only in shells that do not report commands: macOS `bash`, `sh`, `dash`, `ksh`, `tcsh`, or any with shell integration off; default `zsh` was unaffected. Oriterm now asks and names the program. In those shells it also asks at the prompt of a `sudo -s` shell, as macOS does not say whether that shell is waiting.
- On Linux and macOS, closing a tab, a window, or Oriterm ended a pipe without asking when its first program had finished while a later one still ran. That bug affected the same shells that do not report their commands. Oriterm now asks before closing and shows the name of the last program.
- A second window could hang permanently when attaching to a shell on a remote host. That very rare bug happened when the shell was starting or being attached at the exact same moment. The second window now gets the shell.
- Windows: A Git shell could close without asking while a Git program, such as `vim` or `ssh`, was still running in it. In version 0.12.0, Oriterm missed those programs if the computer's clock was set back while Oriterm was open, for example by the time service or on a computer that also runs another system. Oriterm now finds those running programs.
- Windows: process IDs are reused, so versions 0.7.0 to 0.12.0 could mistake an unrelated program for one in a shell. Oriterm then asked needlessly before closing or showed a wrong name. Now it compares process start times. Processes older than the shell, such as Windows `wininit`, can still be misidentified if the clock was set back after they started or Oriterm cannot read their start time. In that rare case, it asks once too often or names the process; nothing is ended.
- Windows: Oriterm could still ask occasionally when closing a Git shell waiting at its prompt in version 0.12.0. A copy of the shell that ended moments earlier was mistaken for a running program. Up to version 0.11.1, Oriterm always asked if the shell was started through Git's `bin\bash.exe`, and 0.12.0 fixed most cases. An idle Git shell now closes without asking.
- On Linux and macOS, a tab left running in a background session could have its scrollback cut to the smaller size of a closed copy. This rare bug affected versions 0.10.0 to 0.12.0 when the same tab was shown twice with different scrollback sizes, and one copy was closed right after opening or right after its scrollback size changed. That tab now keeps its own scrollback size.
- A broken connection to a remote host could show an internal read error instead of saying the connection was closed. On Linux, Windows, and macOS in versions 0.8.0 to 0.12.0, that message appeared when the connection dropped while output was arriving and `ssh` gave no reason. Nothing was lost. The message now says the connection was closed.

## 0.12.0 (2026-12-27)

Version 0.12.0 of Oriterm centers on tabs. They can now be grouped, selected several at once, given their own background and text colors, and titled from a format.

- Tabs can be grouped with a name and a color in the tab bar and the list on the side; groups are created only by hand. Click a group header to collapse or expand it, right-click for its menu, drag the header to move the whole group, or drag tabs into or out of a group. With `tabs.new_tab_in_group`, off by default, new tabs open in the current tab's group.
- Select several tabs at once with Ctrl+click (Command+click on a Mac) to add or remove a tab, or Shift+click to select all tabs up to the clicked one. Once selected, those tabs can be closed, colored, grouped, dragged, or moved to a new window together. Escape ends the selection.
- A tab now supports its own background color and text color in addition to the existing stripe, and text stays readable on the tab. For all tabs of a profile, `tabs.background` and `tabs.text` set both colors.
- Tab title formats now combine parts such as the folder, the running program, the user, and the host using Konsole's format letters. Use `tabs.title` for local shells, `tabs.title_remote` for ssh, or `Set tab title format` in a tab's menu for one tab. A tab name given by hand overrides any format, and the window title follows the tab title.
- Duplicating a tab keeps the copy in the same group as the original tab. When the original tab runs a program that fills the screen, such as an editor, its command now waits at the copy's prompt too. Before, that prompt stayed empty.
- Tabs, panes, and windows closed shortly before a crash can still be reopened afterward, with their name, color, and shell.
- When Oriterm is closed with its programs left running, the windows and tabs from that moment come back even if the computer restarts before Oriterm is opened again.
- On Linux and macOS, Oriterm now asks before closing a tab, closing a window, or quitting, even when a loop is running in a shell that does not report its commands. Such shells include the old bash shipped with macOS. In those shells, loops using only the shell's own commands were previously ended without asking.
- Windows that reopen on startup are shifted slightly if they would sit directly behind another window, so each one can be seen.
- The settings button is now a gear icon next to the window buttons, replacing the three-slider icon after the last tab.
- The cursor now keeps blinking in the active window when `cursor.blink` is set to `always`. Previously, it stopped after 15 seconds without a key press.
- Menus, windows, and messages now show Oriterm instead of Ori Term. The command `ori-term`, the settings folder, and the names of downloaded files are unchanged.
- On Linux and Windows, the installer now shows a notice after an update if a window from the previous version is still open. That window keeps running the older version until it is closed and reopened. Passing `--quiet` omits this notice.
- macOS: The app is now `Oriterm.app`, so it does not replace an older `Ori Term.app`; both sit side by side. The new app uses existing settings and takes over running shells. Links and `.command` files open in it. On launch, `Oriterm.app` asks once whether to move `Ori Term.app` to the Trash. A Dock icon for the older app is not updated. Add `Oriterm.app` to the Dock manually.
- Windows: An existing taskbar pin still works and opens the new version, but keeps the old name.
- Windows: Ctrl+Break now reaches the program in the pane instead of holding up the output and swallowing the next key. In a Git Bash tab, it ends the shell and closes the tab, as in the Windows console.

## 0.11.1 (2026-12-27)

Oriterm 0.11.1 is a small release: Ctrl+C stops programs on Windows again.

- Windows: Ctrl+C again stops a program running in a pane, such as `ping -t`. When `Shells survive crashes` was on (the default), the program kept going. With that setting off, Ctrl+C worked. Cause: the background process that keeps shells running was launched so that it and everything it started ignored Ctrl+C. Seen in 0.11.0. Earlier versions back to 0.8.0 start shells the same way, so their code has this bug, though they were not tested. Linux and macOS were not affected.
- Windows: install 0.11.1, then close Oriterm and start it again. The installer leaves an open Oriterm on the old version until closed. New tabs and splits stop programs with Ctrl+C only after you reopen it. If you chose `Keep running in background` when closing, old tabs return with shells and programs still running. Those tabs keep the bug until closed, even for programs started in them later. Close each once and open a new one. If you let shells exit, nothing more to do.
- Security: an `ori-term mcp` client limited to reading or arranging remains restricted even when Oriterm stayed open during the update on a version before 0.11.0. Before, what an open settings screen shows and settings file error text could still reach that client and repeat a password in the settings. Both are now omitted, and `settings.file` is refused with a message to restart Oriterm.
- `app.state`, which scripts and plugins use to read Oriterm's state, no longer holds up program output. If the system does not report in time which program runs in a pane, Oriterm does not wait: `running` is empty, and that pane's new `unknown` field names `running`.
- Plugin authors: A setting declared under `[[settings]]` in `plugin.toml` or with `ori.setting` accepts `secret = true` for a password or token. Only the plugin itself, plugins with the `processes` permission, and scripts and AI assistants at level Full can read the setting's value. Older versions of Oriterm ignore `secret = true`.
- The example shortcut for the quick terminal on the settings screen and in the docs is now `ctrl+alt+j`. The previous example, `ctrl+alt+t`, is taken on many Linux desktops, where it opens a terminal.

## 0.11.0 (2026-12-27)

In version 0.11.0, you can duplicate tabs, open a tab instead of a window when starting Oriterm again, and make it the default terminal on Linux and macOS (not Windows). Oriterm uses less CPU time, and scripts, language models, plugins, and file transfers have tighter limits.

- Set `app.new_start` to `tab` to open a tab in the last window when started again (`--new-window` opens a window). Programs in your account can then run commands in tabs.
- `Duplicate tab` in a tab's menu and the command palette opens a copy right beside the original tab with the same splits, folders, profile, name, and color. Output is not copied. If a pane is running a program, its command appears at the prompt in the new pane and waits for Enter, except in `cmd` or for programs that fill the screen. Tabs from a tmux session cannot be duplicated.
- `tabs.numbers` set to `always` (default `never`) shows each tab's shortcut digit: 1 to 8, and 9 on the last tab when nine or more are open.
- The command palette gives each direction of an action its own row and shortcut, such as next and previous tab. Actions that only return values to scripts are not listed.
- Every choice for a setting is now explained. The list of plugins shows all permissions for each, riskiest first. Several actions have new names, such as `Open a new window sharing this tab` in place of `Mirror tab`. Their IDs are unchanged.
- `window.picture_fit` now uses `center` instead of `centre`; settings files and scripts with `centre` still work.
- Screen readers now announce each setting with its group, report the window title, and read only the lines of output that changed.
- CPU use is lower when lists or bars update, when searching settings, with multi-character emoji, with thousands of small images, and with `colors.contrast` set.
- In scripts, `tab.show` now requires a `tab` argument and `pane.show` requires `pane`, failing and naming what is missing when omitted. `tab.duplicate` is new.
- Security: Quit Oriterm and start it again after updating. If Oriterm was open during the update, it keeps running the older version. The new limits for scripts, language models, and plugins apply only from the next start.
- Security: Read only bars scripts or language models from files, environment variables, and all shortcuts (not only text-typing). Window text/images and other single settings stay open. `files.read`, `files.list`, `settings.list`, `shell.list`, and `settings.get` (`shell.environment`, `input.keys`, and `input.modes`) need Full (set after each start in settings: Permissions, External control; the settings file cannot).
- Security: Rearrange lets scripts and language models move, resize, and switch tabs and panes. Nine actions now need Full: `keys.enter`, `view.show`, `picker.open`, `picker.items`, `picker.preview`, `input.wheel`, `input.focus`, `pane.watch`, and `settings.cancel`. Set Full in settings (Permissions, External control) after each start; for language models, also start `ori-term mcp` with `--allow everything`.
- Security: Plugins get text from the screen only with the `screens` permission, in every action and event. Removing a permission takes effect at once, even for code still running. While a program asks for a password, lists from plugins without permission to run programs do not open, and a message says why.
- Dropped file names are escaped for the pane's shell, or skipped with a message if no safe form exists. Commands offered again after a restart follow the same rule.
- When a program requests a file transfer, approval now covers only the files named in the question. Oriterm asks again for later files. If no file name is known, approval covers the whole transfer, and the question says so. Long file names in the question are shortened in the middle so their endings stay readable.
- Windows: files received through a file transfer are marked as coming from elsewhere, so Windows can ask before running them.
- macOS: files received through a file transfer get the system mark for external files, so macOS can ask before running them.
- `ori-term -e` with a command in its own window now ends with the command's exit code instead of 0, or 1 if closed early, so `git` sees when an editor gives up.
- Windows: `ori-term -e` with a command in PowerShell or `cmd` now waits until it ends and returns its full exit code. Starting without a command still returns at once.
- Linux: new installs ask to make Oriterm the default terminal; run `~/.local/lib/ori-term/current/ori-setup` (`--default` or `--no-default`) later. On KDE Plasma, Ctrl+Alt+T still opens Konsole.
- Linux on Cinnamon and MATE: Oriterm now appears in the application menu right after installation without logging out, including on new accounts.
- Linux on Cinnamon: a new window takes keyboard focus when you open it, and leaves focus alone when a script opens one while you type elsewhere.
- Linux on Wayland: a window started from the menu now gets keyboard focus on GNOME and KDE Plasma, even under strict focus rules.
- Linux on X11: Oriterm uses less CPU time before drawing the first window.
- Linux on X11: heavy output uses less CPU, and fully covered windows no longer draw.
- Windows: Oriterm does less drawing work during heavy output.
- Linux without a GPU: Oriterm uses less memory and fewer threads, except with shaders or windows below full opacity.
- Linux: Oriterm can now keep more than about 250 panes open at once, while programs inside panes keep the original open-file limit.
- macOS: `app.default_terminal` registers `.command` files, `.tool` files, and ssh links (new installs ask). An ssh link puts the command at the prompt, waiting for Enter.
- After a crash, a restored shell now keeps its cursor shape, title, mouse and keyboard modes, and program-set terminal colors (not existing on-screen text colors).
- Oriterm starts even if the background session service hangs; background sessions return once it responds. Programs in new tabs end on quit (shown in the status bar).
- A link spanning very long output no longer stalls the window, including when showing jump labels.
- A pane showing scrollback in an editor now closes when the editor quits, even when panes are kept open after programs end. It stays open after an error.
- Linux: a pane whose folder was deleted no longer shows `(deleted)` after the folder name.
- In a short window, the section list on the settings screen now scrolls to the end with the mouse wheel while the pointer is over it, and shows a scrollbar.
- Windows: with the bundled Microsoft console, new tabs and splits no longer occasionally show a prompt without reacting to keys.
- Windows: `.bat` and `.cmd` files started as a shell or command now receive arguments intact, including `&` and `%`. Arguments with a line break are rejected.
- On Windows, a `cmd` or PowerShell pane shows its last screen again after Oriterm crashes, including the prompt and any partially typed line. The pane came back empty in 0.10.2 and earlier, even though its shell kept running. The restored screen uses 16 colors, and most emoji appear as a replacement character.
- Windows: after a crash, scrollback returns only with `app.restore` set to `text`, and saved lines still on screen appear once rather than twice.
- Windows: uninstalling with settings removed while open no longer recreates the data folder or notification entries. Open windows keep working without notifications.
- Windows: with `app.new_start` set to `tab`, starting Oriterm as administrator still opens its own window.

## 0.10.2 (2026-12-26)

This small release fixes Oriterm startup on Linux under X11.

- Linux under X11 only: Oriterm now starts on desktops without the `libxkbcommon-x11` package, such as plain Fedora 44 with Xfce or MATE. On those desktops, 0.10.0 and 0.10.1 exited at startup before a window opened, with the message `Library libxkbcommon-x11.so could not be loaded`.
- Without `libxkbcommon-x11`, Oriterm reads the keyboard layout from the desktop and follows layout changes while running. Tested in virtual machines on Fedora 44 with Xfce and MATE: Shift, Caps Lock, AltGr, dead keys, Compose, Ctrl shortcuts, several layouts at once, and the quick terminal shortcut.
- Keyboard changes made with `xmodmap` or `xkbcomp` have no effect in Oriterm without `libxkbcommon-x11`. Oriterm prints a note about that limit to the terminal it was started from. With `libxkbcommon-x11` installed, behavior matches 0.10.1, so anyone who installed the package by hand can keep it.
- Nothing changed in Oriterm under Wayland, on Windows, or on macOS.

## 0.10.1 (2026-12-26)

This small release after 0.10.0 fixes bugs when restoring windows and shells.

- Shells in a background session returning at another pane width show all scrollback lines. Older lines used to stay out of reach until window width or font size changed again. The fix also covers shells started in 0.9.1 or 0.10.0 and tmux session tabs.
- After an Oriterm crash, saved output returns above a shell in a background session as well. Until now, it was lost there. This change applies only when `app.restore` is set to `text`, which saves pane output.
- When a remote host rejects the folder that Oriterm is to be copied into, the message always shows the folder before the reason. Oriterm previously relied on remote hosts to name the folder, and some returned only the reason.

## 0.10.0 (2026-12-26)

Oriterm 0.10.0 adds save and undo for settings, tab colors and mirroring, pane restart, and per-character fonts. Its Windows installer brings a newer Microsoft console; Oriterm uses less memory on macOS and less CPU to read output.

- 0.9.1 does not self-update or report newer versions. Get 0.10.0 manually from https://oriterm.com/install/: run the Linux or Windows installer over 0.9.1, or replace Ori Term in Applications from the macOS disk image. Settings are kept.
- macOS: quit Oriterm first (Finder refuses while in use), drag the new app onto Applications, and choose Replace. If the close setting keeps programs running, active ones go on, idle shells close, and the window returns at next start.
- macOS asks about every version installed by hand, as at first start; the Install page has the steps.
- Changes on the settings screen apply together only when Save is pressed, unlike 0.9.1 where each applied at once. Cancel discards them. Any exit with unsaved changes asks first: closing the screen, its tab, the window, or the app.
- On Linux, macOS, and Windows, shells still open from 0.9.1 keep running in 0.10.0 after installation. Shells opened afterward get everything new. Tested on Linux, and in virtual machines on macOS and Windows.
- Going back to 0.9.1 does not show shells opened in 0.10.0. Those shells keep running and appear again in 0.10.0.
- The last settings save can be undone and redone until you quit Oriterm. Use `Undo last save` on the settings screen or run the `Undo or redo last settings save` action.
- The color scheme editor follows the same rule: its sample shows each color as it is picked, while open tabs and panes get the color scheme once saved.
- The `Keep exited panes` setting controls which panes stay open after their program ends: failed ones (as before), all, or none. In a pane that stayed open, Enter runs the program again.
- The `Restart pane` action starts a pane's program again in the same place and folder. Previous output stays above. If something is running in the pane, Oriterm asks first.
- Dragging a tab along the tab bar shows an outline of where it will land when released.
- The window can also be moved by dragging tab bar buttons such as the plus, so a full tab bar still has a place to grab it.
- Linux and macOS: the `Mirror tab` action shows a tab's programs in a new window too. You can type in both windows; the size follows the one typed in last. Not on Windows yet. Unavailable for tabs with panes on a remote host or in tmux.
- Stop typed keys from reaching a pane with the `Toggle read-only pane` action.
- Tabs can display a color stripe chosen from a list, from the tab menu, or by a per-profile setting so tabs of one profile stand out at a glance.
- macOS: window buttons work in full screen, blurred and reduced-opacity backgrounds render in every window, and resizing no longer leaves a duplicate status bar at the edge.
- Oriterm windows on macOS can be tiled from the green button and a new Window menu.
- Lower memory use on macOS than in 0.9.1. A build from 0.10.0 development, not the final release, used 39 MB with an 800x500-pixel window, 64 MB at 2400x1400, and 69 MB with 31 tabs. Measured on a Mac with an M4 processor and macOS 27.0.1.
- On macOS 27, Oriterm no longer exits on its own when the system changes a list, such as the clipboard, while Oriterm reads it.
- The Windows installer adds a newer Microsoft console for Sixel and kitty-protocol images, `tmux -CC`, and multi-size text. The `Windows console` setting picks it or the system console, also used if the newer one cannot start.
- With that newer console on Windows, 100 MB of plain text finishes in 1.2 seconds instead of 8.1 (measured in a virtual machine), and resizing the window while a program prints no longer drops lines.
- Windows: dragging an Oriterm window by its bar keeps it under the pointer.
- If Oriterm on macOS must ask before quitting while no window is visible, the window that asks comes to the front.
- A hidden quick terminal is not closed without asking first.
- Programs can query more terminal state, including cursor state, tab stops, and colors, restore them later, and receive a more exact report of what Oriterm supports.
- On Windows, Ctrl and Alt no longer stay stuck after switching to another window, and a key held during the switch types nothing in the new window.
- Windows: a maximized Oriterm window entering full screen also covers the taskbar, no old Windows edge shows through a reduced-opacity window, and the system title bar is dark when Oriterm is dark.
- OpenGL windows on Linux using Mesa drivers honor lowered opacity instead of staying solid. If a window stays solid after its opacity is lowered, the settings screen states why.
- On Linux X11, the quick terminal gets keyboard focus on its shortcut, hides on the first press, honors `Hide when inactive`, and avoids desktop bars reported by the window manager. Tested on KWin, xfwm4, and IceWM, not GNOME.
- Linux X11: Oriterm no longer hangs at startup or while typing when an input method (ibus or fcitx) starts, exits, or does not respond.
- The tab close cross is larger, with a 24-pixel click width instead of 16 pixels except in narrow tabs.
- The plus button in the tab bar no longer stays lit after a click shifts it away from under the pointer.
- Without a GPU, Oriterm redraws only changed lines; drawing a typed letter takes less than half the processor work.
- On Linux, the installer no longer deletes a running version when the home folder is reached through a symbolic link.
- Chinese, Japanese, and Korean text renders italic or bold only where requested; showing a script in italics first no longer slants all later text of that script.
- New text settings cover letter spacing, underline thickness, bright or chosen bold text colors, and centering text in its pane. Importing a color scheme brings its bold text color along.
- Individual characters or character ranges can use a dedicated font, such as for icons, emoji, or Chinese.
- Consecutive flags are told apart correctly, Latin letters beside Indic words stay in their columns, and zero-width marks no longer widen the letter before them.
- Fonts installed while Oriterm is running are detected on the next start.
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

This small release after 0.9.0 gives Oriterm a new icon.

- The icon on Linux, Windows, and macOS has a white prompt arrow folded from a strip of paper with a gray shaded side, and a green cursor, on black. A thin light edge keeps it distinct from dark task bars.
- On Linux, windows show the app icon in the task bar even if Oriterm was copied to the computer without being installed. An installed icon or one from your icon set still takes priority.

## 0.9.0 (2026-12-25)

Oriterm 0.9.0 brings per-user installers, a color scheme creator, multi-file settings, and lower CPU time for heavy output and keystrokes.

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

Oriterm 0.8.0 adds background sessions, workspaces, remote hosts over ssh, tmux sessions, floating panes, file transfers, images, and shaders.

- Background sessions on Linux, macOS, and Windows keep programs running if Oriterm crashes or is killed, showing them on reopen. Reboots end them. Closing a window ends them unless you leave them running.
- Windows, tabs, splits, names, and folders return after a restart of Oriterm or the computer. A window can be saved as a named workspace and opened again.
- Open panes on remote hosts over your own ssh. They stay when the connection breaks, then reconnect.
- tmux sessions in control mode (`tmux -CC`) show their windows as tabs and their panes as splits, on Linux and macOS.
- Floating panes. One system-wide shortcut shows and hides a quick terminal. Tab layouts place panes in columns, rows, a grid, or one large pane with others beside it.
- Oriterm finds every installed shell and offers it for new tabs, with no profile required.
- Programs can use the clipboard, send notifications, and accept dropped files, including over ssh. Reading the clipboard requires your permission.
- File transfers with iTerm2's protocol let programs send files to this computer or request them from it, including over ssh, on Linux, macOS, and Windows. Oriterm asks first unless set otherwise.
- kitty's `kitten` tools for files, the clipboard, and dragging work in panes, on Linux and macOS.
- Background images or shaders behind text, and window opacity. iTerm2 inline images work on Linux, macOS, and Windows; Sixel images and kitty animations work on Linux and macOS.
- Right-to-left and Indic text, plus 123 older character sets. On Linux and macOS, programs can print output larger or smaller than the rest of the pane.
- Shortcuts can depend on the pane they are pressed in. Text matching a pattern can be given its own color.
- Window buttons match those of the desktop on KDE, GNOME, and Windows 11.
- Another example plugin switches between vim splits and surrounding panes with the same keys. Example plugins are not included with Oriterm.

## 0.7.0 (2026-12-23)

Oriterm 0.7.0 adds a settings screen, scrollback search, keyboard selection, input broadcast, kitty graphics on Linux and macOS, and plugin installs from git.

- Settings screen with every setting, profiles, and a preview. Oriterm watches the settings file for changes. A mistake in the file is named and affects only that setting.
- Import color schemes from other terminals. Light and dark match the desktop. Pick fonts from a list that previews each one.
- Scrollback search finds text and marks every match.
- Ctrl+click opens links and file names in the output. The status bar shows where each leads before it opens.
- The shell marks its own prompts. Move from prompt to prompt. Select, copy, or collapse a command's output, and get a notification when a long command ends.
- Selection and copy by keyboard alone: use vi or editor keys, or pick links and file names with jump labels.
- Name tabs and place the tab bar on any side of the window. A closed tab can be reopened with its programs still running.
- Input broadcast sends typed keys to several panes at once. Any paste that would run lines asks first.
- Images using kitty's graphics protocol, on Linux and macOS only.
- Install plugins from git. They reload as their code changes and can add lists, panels, and parts of the status bar.
- External programs can control Oriterm only after you give permission.

## 0.6.0 (2026-12-23)

Oriterm 0.6.0 adds Windows and macOS support, a command palette, Lua plugins, Model Context Protocol control, and limits on what program output can do.

- Oriterm also runs on Windows and macOS. On macOS, it uses the system window with tabs in the title bar, including in full screen.
- Type a few letters in the command palette to find any action or tab.
- Lua plugins each run under limits and hold only the permissions you give them.
- Screen readers and dictation have access to the whole window. Shortcuts work on keyboard layouts with other letters.
- Over the Model Context Protocol, language models can drive Oriterm within what you allow.
- Program output has less reach, with limits on memory, replies from Oriterm, the clipboard, and network paths.
- When the graphics driver fails, Oriterm keeps running. A program that cannot start leaves its message readable.

## 0.5.0 (2026-12-22)

Oriterm 0.5.0 adds tabs and splits, shows windows sooner, uses less memory, and stays idle when nothing happens.

- Tabs sit in a tab bar, and splits have draggable dividers between panes.
- Drag a tab or pane into a split, onto another tab bar, or out into its own window.
- Hovering the pointer over an inactive tab shows a live preview.
- While the graphics driver starts, the CPU does the initial drawing so a window appears sooner.
- Scrollback takes less memory, and closing a tab frees its memory. Oriterm does no work when idle.

## 0.4.0 (2026-12-22)

Oriterm 0.4.0 is the first version to open a window with a shell inside.

- Typing, selection, clipboard, scrolling, and a blinking cursor.
- GPU text drawing, with only changed rows redrawn.
- Color emoji, plus lines, blocks, and box characters drawn to fit each cell exactly.
- Control from external scripts: type, wait for output, query state, and take a screenshot of the window.

## 0.3.0 (2026-12-22)

Oriterm 0.3.0 can run shells and draw fonts; it still has no window.

- Starts shells and other programs and talks to them on Linux, macOS and Windows.
- Font lookup, shaping and drawing, with IBM Plex Mono included.
- Text without special codes is read faster, and memory for long strings from programs is capped.

## 0.2.0 (2026-12-22)

Oriterm 0.2.0 adds the terminal core without a window.

- Program output parsing, including colors, styles, and escape sequences.
- Screen and scrollback: long lines wrap again when the width changes, and wide and combining characters are supported.
- Mouse reports and kitty's keyboard protocol.
- A single list of all actions and settings that later parts are built from.

## 0.1.0 (2026-12-22)

The first version of Oriterm had no terminal yet, only groundwork for writing one. There was nothing to run.
