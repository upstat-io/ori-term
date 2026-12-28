# Architecture

## One registry, many front ends

Everything the app can do, be configured with, or report is declared once, as
data, in `ori-core`:

- a **command** has an id, a title, typed arguments, and a mark for what it may do:
  only read, arrange things in a way that can be taken back, or run, type, close or
  overwrite something
- a **setting** has a key, type, default, limits, scope and description
- an **event** has an id and a typed payload

A command also says there what a plugin must have been allowed to run it, what it would end,
whether an open list stays, and whether lists offer it (`Traits` in
`crates/ori-app/src/commands.rs`). The palette, the question before closing and the check of
rights go by that and know no command by name.

Key bindings, the command palette, menus, the settings screen, the control API,
the command-line client and Lua are all generated from those declarations. None
of them keeps its own list. Adding a command makes it bindable, searchable,
scriptable and testable at once, and a plugin's commands and settings join the
same registry as the built-in ones.

`crates/ori-app/src/surface.json` holds all of it as it is now, with the keys and with what
a plugin needs for each command. A test compares the two, so nothing that others rely on
changes unseen.

## Layers

A crate may use only the crates in lower rows. A commit that breaks this is refused.

| Crate | Owns |
| --- | --- |
| `ori-app`, `ori-com` | event loop, windows, wiring of implementations to interfaces; what a Windows shell runs, which starts the app |
| `ori-theme` | colour themes of other terminals, read into ours |
| `ori-lua`, `ori-api`, `ori-mcp` | script and remote front ends over the registry; the last for language models |
| `ori-ui` | declarative view tree, layout, focus, widgets |
| `ori-render` | GPU drawing and capture |
| `ori-font` | discovery, shaping, rasterising |
| `ori-mux` | windows, tabs, panes, sessions, domains |
| `ori-tmux` | what tmux says and is asked in its control mode |
| `ori-daemon` | owns the programs in the panes for as long as they run |
| `ori-config`, `ori-pty` | settings files and live reload; processes |
| `ori-core` | registry, values, events |
| `ori-vt` | terminal state machine: bytes in, grid and replies out |

`ori-vt` has no I/O, clock or GPU. Lower layers declare the interfaces they need
and `ori-app` supplies the implementations, so each layer is tested without the
ones above it.

## State

- The app is made of parts, such as finding, transfer or notifications. What each adds
  stands in one row of `crates/ori-app/src/parts.rs`: its commands, events and settings, what
  it does at a time, and what it says in the status bar. That file alone names all of them;
  `main` hands the rows to `App`, which knows none by them. Keys, output and drawing do not go
  through the rows, but call what they need themselves.
- What a part does at a time instead of when something happens is a `Timer` in its row: when
  it is due, and what to do. The event loop sleeps until the first of them, or until something
  happens if there is none.
- How many modules of the app need each other in a circle is counted by a test
  (`crates/ori-app/src/circle.rs`), and may only become fewer. The same file holds a list of
  the modules that name `App` beside things that do not need it. What acts on the whole app
  belongs into a module `acts` below the one it acts for, so that the rest does not depend on
  the app. Whoever parts a module takes it off the list, and none is added.
- A pane does not know who feeds it. `ori-pty` declares what it asks of whoever does (`Source`)
  and who starts programs and owns them (`Host`); the app holds one, and no pane starts a
  process by itself.
- `ori-mux` alone owns windows, tabs and panes. A tab is a value that moves
  between windows, so tearing one off never touches its process or its grid.
- Changes go through commands; views are functions of state. The UI holds no
  copy of application state.
- Resolved settings are one snapshot, layered from defaults, plugins, the user's
  file, the profile and the window. A reload swaps the snapshot.

## Settings

The file is data and never a program: TOML, in which
`size` under `[text]` is the setting `text.size` of the registry. Nobody needs one.

- It belongs to the person. A setting that is changed from the app changes its own
  line, and every other byte stays, comments and line ends too. It is written
  whole or not at all, and through a link to what that leads to.
- What is wrong costs only itself: one bad value keeps its default, and a file that is
  no TOML changes nothing. The status bar says the line and why.
- Changes count at once. Only the directories of files that were read are watched,
  not what is below them. That costs one thread, which sleeps, started once the
  window is up. 600 changes in a row left nothing behind.
- What there is to set is data (`crates/ori-app/src/settings/declared.rs`), and so are the pages.
  Settings and plugins name a page and a heading by id; what these are called stands in one table (`PAGES`).
  With a setting stand its unit, what each choice is called and does, and other words that
  people search for; a plugin can give the same. The printed defaults, the API and the screen
  tell them from there. A setting that
  is one of a few words has a type that names them once, for the screen that offers them
  and the code that goes by them (`crates/ori-app/src/choice.rs`).
- When a choice gets a new word, the old one is declared with it. It still counts in the
  settings file, in files that one takes in, in profiles, through the API and in drafts. The
  present word is the one that is shown and written.
- Everything that follows from the file (`crates/ori-app/src/settings/store.rs`) is worked
  out in one step into one snapshot (`crates/ori-app/src/settings/now.rs`), which panes and
  windows are then given. Programs
  keep running, and keep the colours that they set themselves.
- A profile holds only what differs in it. A pane remembers its profile, and a split
  takes that of the pane it comes from.
- Keys are a setting like any other. The person's come first, several keys may follow
  one another, and a key that can never be reached is told with the one in its way. All
  of ours can be turned off, by key, by command or at once.
- A plugin may change only settings of its own, since others choose what the shell is.
- `settings.defaults` prints every setting with its default and what it is for, from
  the registry.

## Composition

The app changes the session and nothing else, and then makes programs, windows
and the keyboard follow it in one step (`crates/ori-app/src/workspace.rs`). A failed step puts the
old session back, so nothing is left half done. The chrome is made anew from the
session as trees of views; their parts name the commands they run, so a click, a
key and a call from outside take one path.

What is around the panes comes about in three steps, of which only the last needs a
window. `crates/ori-app/src/room.rs` works out from plain numbers where the bars, panels
and panes are; hit testing, dragging and drawing all ask it. `crates/ori-app/src/painting.rs`
lists what stands there as pieces, those on top last. Then they are drawn, on the GPU
or without one.

What the systems do each in their own way is in `crates/ori-app/src/system.rs` and the
folder of that name: one file for Linux, one for macOS, one for Windows, with the same
names in each. The rest of the app calls those, and asks for the system
itself only where a rule about paths, shells or folders differs;
only habits stay with what they are about, such as which key the shortcuts begin with.

Where a key goes is decided in the same way: `crates/ori-app/src/typing.rs` is given the
bindings, the mode that is on and the key, and answers with a command, the program or
nothing, which the app then does. Each such part keeps its own state, and
`crates/ori-app/src/app.rs` hands events on to them.

A drag is tried on the session itself, with a copy kept from before, so that
Escape undoes whatever it did (`crates/ori-app/src/drag.rs`). On Wayland no program knows where its
windows are, so a tab that leaves its bar becomes a drag of the compositor's own
(`xdg_toplevel_drag`, `crates/ori-app/src/system/linux/tearoff.rs`), which hangs the new window on the pointer and
says which window is beneath. It costs a second listener for the pointer while
that is on a tab, and a thread while a drag goes on. Without the protocol, a part
let go outside opens its window there and then. The compositor ends an app that
hangs a second window on a drag, so a new one waits, undrawn, until the last is
gone.

Where a drag would lead is worked out on a copy, so a tab that is out stays in one and
the same window however far it is carried. A closed window is let go between two turns
of the event loop, and what comes until the next one ends is held back, pictures
excepted: the window library ends the app when it hears of a window that it has let go,
and it hears of all of them whenever one is made. An app that ends in a drag takes every
shell along, which is among the most discussed faults of Windows Terminal (wt#15689).

Elsewhere (Windows, X11) we move the window ourselves. The system is asked where the
pointer is on the desktop, since a place inside a window that is being moved is out of
date. The window that was pressed gets the pointer's news until the button is let go,
so if it becomes empty it waits off the screen instead of closing.

A **session** holds windows; a window holds tabs in order and knows which is
active; a tab holds a tree, and those that float over it. An inner node of the tree is a split: a direction
and two or more children, each with a share of the room. A leaf is a pane. A
split never holds a split of its own direction, so dividing a pane again adds a
sibling instead of a deeper level. Levels stop at 48, far past what a screen can
show, so that every session can be saved and read back.

Everything has an id that never changes and is never used again. A split that
joins another of its direction is gone, and its id with it. A pane names its
content (a terminal, the settings, a plugin's view) by id and owns none of it, so
moving a pane moves an id: the process, the grid and what is drawn from them are
not touched, and cannot tell.

There is one operation behind every rearrangement: **take** a part out, **put** it
somewhere. The part is a pane, a whole split or a tab. The place is an edge of a
pane or of the whole tab, the middle of a pane (to swap), a position in a tab
bar, or a new window. So these are one thing with different places:

- dragging a pane beside another, or to the edge of the tab
- dragging a pane onto a tab bar, where it becomes a tab, or out of the window,
  where it becomes a window
- pulling a tab off its bar into a window of its own, and dropping a window with
  one tab on a bar, where it becomes a tab again
- dropping a tab into another tab's splits, which brings its whole tree along

What is left behind closes up: a split with one child becomes that child, a tab
with no pane goes, a window with no tab goes. Focus follows what moved, and after
closing returns to what was used before. A move that cannot be, or that would
leave everything where it is, is refused and changes nothing, sizes included.

An **arrangement** (`crates/ori-mux/src/arrange.rs`) builds the tree of a tab anew from its panes in
their order: columns, rows, one large pane with the others beside it, or a grid. It is a word and no state: a tab does not remember one. Where
`panes.arrangement` names one, the app arranges again after a pane came or went, and says which
pane was the large one and what share it had, so that a new pane never takes its place and a size
set by hand stays. A tab of tmux is arranged by tmux itself, with its own word for each.

What the person closes is taken out with the place it had, and goes back there if that
is as it was left; else it is a tab at the end. Its programs run on for
`tabs.keep_closed` seconds, and one deadline of the event loop ends them; there is no
timer while nothing is closed. After that only the command, the directory and the
profile are kept, and it starts anew. The question before closing stands in the
person's path alone: a command from the outside is not asked about. On a Mac the menu, its keys and the Dock end an app past its
windows, so `crates/ori-app/src/system/mac/frame.rs` answers the system no and runs our own command instead; a logout is
not held up. A tab's name belongs to the tab and not to a console, so
it survives moves, merges and a restart.

What is closed and still runs is written down beside the windows, at once and apart from them (`shut` in
`crates/ori-app/src/restore.rs`), and its programs' owner is told as well. After a crash it does not stand
there again: the next start takes its programs up without a window for them, and it waits to be brought back
as before, for `tabs.keep_closed` seconds from then. A tab then comes back at the end of the bar, and one of a
group in a group of its own with the same name, as the numbers of windows and groups are new after a start. A
pane of a split comes back as a tab. A program that is written down nowhere gets a tab, so that none runs unseen.

`crates/ori-app/src/sending.rs` is the one way for what the person types and pastes. Panes typed into
together are a set of consoles, so a pane stays in it wherever it is dragged, and a new
one is never in it by itself. A key is written anew for each of them, since two
programs may want the same arrow in different ways. A paste with a line break is
asked about if any program that gets it has no bracketed paste. Dropped files go the
same way, as words that the shell in the pane reads back as their names
(`crates/ori-app/src/dropping.rs`, 28). Each kind of shell has a form of its own
(`crates/ori-app/src/quoting.rs`). Windows does not say which of several programs reads, so if
different shells run in a pane there, the form is one that each of them reads right. A name that has
none is not typed, and the person is told. The window library hears of them everywhere but on
Wayland, where `crates/ori-app/src/system/linux/tearoff.rs` listens with a thread of its own. It runs only while
the pointer is over no window of ours and another program has the keyboard: all who read from
the compositor wait for each other at every event, and typing must not.

A program that asks for what falls on it, by kitty's OSC 72, is told of it and then asks for
its parts (`crates/ori-app/src/handing.rs`, 29). They are read on a thread that is there from
the fall until the program is done, and no more of a file is held than the terminal has not
taken yet. The core only reads what the program says. A program that takes them but has not
answered what hangs over it may be gone, so its pane gets the names instead.

Things go out of a program the same way round. The person presses and
pulls in a pane whose program offers something, and only then it is asked what it has
(`crates/ori-app/src/dragout.rs`, 8). The drag begins only while the button is still held, and else the
program hears that it cannot. With Shift held the mouse selects text as always.

- The desktop carries it: on Wayland `crates/ori-app/src/system/linux/gift.rs`, with a queue and a thread that
  live as long as that drag. A target may read long after the fall, and neither tabs nor drops
  wait for it. Under X11 the program that a drag comes from does all of it:
  `crates/ori-app/src/system/linux/xgift.rs` finds the target under the pointer and talks with it by the rules in
  `crates/ori-app/src/system/linux/xgift/talk.rs`. It has a connection and a thread of its own for that drag, so
  the pointer, the one key it takes (Escape, 14) and the data are free however it ends. No answer is waited for by
  the clock, and a silent target keeps only its own drag. A drop before the first answer waits for that
  answer. Only a target that speaks version 5 and names the move is believed when it says it moved. A
  target that says no is asked again every 350 ms while the pointer rests on it, since Chrome answers before its
  page has decided. It is the only clock, and at rest there is neither thread nor connection.
  On macOS the system does the work (`crates/ori-app/src/system/mac/gift.rs`). A target asks for data on the
  thread of our windows, which must not wait for a program, so all of it is asked for as the drag begins, up to
  64 MB of a kind, and the drag goes up once the list of files is there. What has not come when a target
  wants it is missing for that drag. Files go as their addresses, and their end never names a move, since Finder
  moves them itself and may still be at it. What came whole stays until something else is on the
  system's board for drags, as Safari reads after the end. The system has no call to end a drag, so one that
  its program ends gets the key by which a person would, and its board is emptied. At rest there is neither
  thread nor timer.
  Windows has no such part yet, so no drag begins there and the mouse selects text.
- The data goes from the thread that reads the program to one that writes to the target, with
  1 MB between them at most (`crates/ori-app/src/giving.rs`, 5). A target that does not read holds back that
  program and no other. Whoever ends the drag ends the wait: a closed pane, a new drag, a target that is gone.
- A program hears that something was moved only from the target itself, as it deletes the file then.

`Window::bars` is the one place that knows where the tabs are; panes, drops, pictures
and the pointer ask it. A selection held beyond the text goes on by steps of 30 ms, by
the event loop's deadline and only while it is held there.

One pane can fill its tab. This zoom follows the focus and survives a swap; it
ends when a pane comes or goes, so a new pane is never hidden.

Over its tree a tab can have others that **float** (`crates/ori-mux/src/floating.rs`), and
over a tab is one more place that a part can be put. So a floating pane is no other kind of
pane: it splits, zooms, is searched, saved and dragged into a split, a tab or a window as
any does, and closes with its program. Its place is kept as
shares: its size of the tab, and how much of what that leaves is before it. What is in the
middle or at an edge is there at every size, and an edge that is pressed but not moved
changes nothing. It stays on top while the keyboard is below, hides without ending
anything, and hidden panes come last in the order of use, so the keyboard never goes to
one that cannot be seen. When nothing is left under it, it comes down and is the tab's
tree. The commands and the grips are in `crates/ori-app/src/floats.rs`. Each layer is
drawn with its own lines before the next, and the pointer goes through them from the top;
without a float there is one layer, and nothing more to do.

The **drop-down window** (`crates/ori-app/src/dropdown.rs`) is a window of the session like
any other, so tabs, splits and settings need nothing new, which is what people miss most. Hidden, it is in the session and has no window on the
screen: its programs go on, its canvas is freed, and no system has to know how to hide a
window, which Wayland does not. The one fact is whether there is a window for it.
A shortcut of the desktop runs `ori-term --dropdown`, which asks the app that has the window
through a socket of its own, or becomes that app. The socket takes that one
command, so it needs no leave from the person, and it is only there once the window was asked
for. Its size is kept as a share of each screen in `dropdown.json` beside what is open, and
no longer once the settings say another. Where it goes is each system's own affair:
`crates/ori-app/src/system/linux/dropdown.rs` tells KDE its place, and Windows, macOS and
X11 make it there. It is not among the windows that a start brings back.

Its key is claimed by the `Claim` of each system: the desktop's service on Wayland, a grab on
X11, `RegisterHotKey` on Windows and Carbon's hot keys on a Mac, none of which sees anything
else that is typed. Each is a thread that sleeps, or none, and only with a key in the settings;
there is none by default, since it would be taken from every program. Of several apps the first
has it. The others wait at its socket, and the next takes over when that closes. On a Mac the
app leaves the Dock while this is its only window: that is what lets it show over a program in
full screen, and the keyboard goes back to the program it came from.

A **second start** can open a tab in the app that runs (`crates/ori-app/src/handover.rs`), if
`app.new_start` says so. Many ask for it, as a choice, and others want a program for each
window, since a crash takes all windows of one along, so it is off by default. Off, there is no socket and no thread, and a
start looks for nobody. On, the new start sends its folder, command and variables through a
socket that only the same person's programs reach, and the tab goes to the window used
last.

- What a person started must neither be lost nor run twice, whichever of the two hangs or dies.
  So the app asks right before it opens the tab, and is told to go on once at most. Until then
  the new start may still open a window of its own, and it does so if nobody answers in time, or
  if version, settings file or desktop differ. If the app was told to go on and then falls
  silent, nobody knows whether the command ran: it is typed in a new window and not run.
- With a command the new start waits and gives back its code. It waits for the program and
  not for the tab, which may go to another window.
- The variables may hold secrets, so they are kept only in memory, with the pane, for its
  program to run once more, and nothing prints them. They take the place of the app's own, and
  what tells a program its terminal is put right after them, as for any tab.

A start with a command that has a window of its own gives back the code of that command too, and
1 if its window was closed or the app quit before that; without a command it gives 0. So git
hears that its editor was left with an error.

`tab.duplicate` opens a **tab once more** beside itself, from the same record that brings tabs
back after a restart. Its splits and their sizes, profile,
name, color, folders and what each pane was opened with go along. A program that the pane was
opened with starts again; a command typed at the prompt stands there and waits for Enter. It
works for tabs that still sleep after a restart and is refused for tabs of tmux.

`tabs.numbers` shows on a tab the digit of the usual key that leads to it, and is off by default. The digit is the tab's place and no part of its name. The
first eight tabs have 1 to 8. With nine or more, the last has 9, as that key goes to the last
tab, and those between have none. A number gives way only when five letters of the name,
measured in the font, no longer fit beside it; a tab that shows progress needs room for that
too. Narrow tabs without a key keep the same indent while a tab in sight has a number. The count
of tabs out of sight has a plus sign, so that it is not taken for such a digit. The widths are
measured only while numbers are on.

A **group** is a name, a colour and whether it is folded; each tab names the group it is in, and the
tabs of one always stand together (`crates/ori-mux/src/groups.rs`). Only the
person makes one. It goes with its last tab and comes back with it. Tabs that are folded away
are passed over by keys and by numbers, as in iTerm2, but the active one stays in sight, and a new
tab joins no group unless `tabs.new_tab_in_group` says so (part 3). In the file on what is open, and in
workspaces, every pane carries the whole of its tab's group. So neither can be lost without the
other, a version without groups still reads the tabs, and a file opened twice makes two groups. tmux
knows nothing of groups, so they end when it is left.

A group is dragged by its id as a tab is, on the session itself, so a tab of it that ends meanwhile
takes no other along. Its place is found among the headers and tabs in sight
(`Session::target_in_bar`), and `crates/ori-app/src/tabgroup.rs` says where it goes as a page turns.

A tab's **title** can be put together by a format with the letters of Konsole (`tabs.title`, and
`tabs.title_remote` for work on another machine). `crates/ori-mux/src/title.rs` has no system in it: it
reads a format once into its parts and fills them from what is known, so what a program says is never
read as a format. No format language is needed, since the one condition
people want is a fixed rule: a separator goes with its empty part. `crates/ori-app/src/titles.rs`
says which format counts, a typed name before all of them, and finds out what goes in. A format
says which facts it needs, and the system is asked for no others; without a format it is asked nothing.
Of the arguments of a program only those of ssh are read. The command among them can hold a secret, so
it is left out of titles that go outside the app.

While something is dragged, nothing has moved yet. The same operation runs on a
copy to show where it would land, and dropping it does the same to the session;
Escape drops the copy. Layout is a function from a tree and a rectangle to
rectangles in whole pixels, so what is shown while dragging is exactly what you
get. Panes get whole cells, and the last pane of a split the pixels left over.

A tab's preview draws the panes it already has, from their live grids, at a
smaller size. It is not a stored picture, so it is always current.

## Plugins

A plugin is a directory with a manifest and Lua modules. It may add commands,
settings, key tables, themes, views (tabs, status bars, sidebars, overlays,
whole panels), pane types, and console hooks (output triggers, link matchers,
input filters, escape-sequence handlers). Built-in features of the same kinds
use the same interfaces.

- Each plugin has its own Lua environment and the rights that its manifest asks for
  and the person grants: processes, network, files, clipboard, input, screens.
  Every command of the app is judged: it is bound to a right, or stands on the list of
  those that need none, and a test fails for one that is on neither. State, views and
  events keep back what is on the screen, selected or typed from a plugin that may not
  read screens. A right that is taken away counts at once, also for code that still runs or
  is loading.
- One lies in the folder `plugins` beside the settings and runs once the setting
  `plugins.enabled` names it with its rights, so they can be granted in the file too. An update that asks for more waits. No plugin can turn
  one on, or save what the person changed and has not saved.
- The manifest names the version of the interface it was written for. Host updates
  break plugins everywhere, so that number grows only when
  something plugins rely on changes, and one from a version not served does not run.
- git fetches them, without the person's settings for it, on which WezTerm's loader
  stumbles, so there is no network code of ours. Each stays at
  its version until the person updates that one, and nothing looks for versions by itself. Files that someone changed since are not overwritten.
- They start after the first picture, and one that fails is named in the status bar
  and holds up nothing.
- Everything a plugin registers carries its owner. New code loads beside the old, with
  a copy of what that keeps in `ori.state`, while the old one goes on with its keys and
  events. Once loaded it takes over all at once; if it fails, the old one stays.
- The engine is `omnilua`: Lua 5.4 in Rust, so no C is built. Of the Rust engines
  tried on our compiler it alone stopped every script written to escape its limits,
  such as endless loops inside `pcall`, coroutines and patterns.
- Every plugin runs on its own thread (`ori-lua`), which sleeps until there is an
  event, a timer or a command for it. A call into the app waits for the answer; the
  app never waits for a plugin. A handler that goes past its instructions or memory
  is stopped and not called again.
- `ori.tab.new{}` runs the command `tab.new`. No list of names is kept for Lua, and
  the type information for editors is made from the registry too, as WezTerm's users
  miss it.
- What a plugin shows around the panes is a tree handed over as data (`view.show`), which
  the window keeps and draws until the next one. So drawing never waits for a plugin, as
  it does where bars run code for each frame, and a tree that
  says the same again draws nothing. It is a command like any other, so a shell script can
  use it too. A click does what whoever showed it may do at that moment: the rights of the
  plugin, or the leave of programs outside. To show one from outside takes full leave.
- A manifest can promise commands, settings and the events that wake its plugin. Its code
  is loaded by the first of them, which then waits for it; until then the plugin is a few
  lines in the registry. A loaded one takes 1.6 MB and a thread, too much for what may
  never be used, since people count both.
- Features of ours that fit are such plugins (`assets/plugins`), with no way of their own to
  anything: key hints, projects, status segments. What draws, takes keys or runs at launch
  stays in Rust. Measured: none of their threads runs after launch, hints come 11 ms after
  their pause with the code loaded for it, the list of projects in 30 ms.
- A list that a plugin opened under a name tells it what is typed and selected, and only
  that plugin: what the person types is nobody else's business. Rows and preview are
  handed over when they are ready, so a slow source never holds up typing.
- Which program runs is looked up 100 ms after a pane fell silent, or twice a second while
  it does not, and only if somebody listens. No system reports the change, and others ask
  `ps` on each key press. Hidden panes wake the app for it
  then. The name comes from the terminal's foreground group; no tree of processes is walked.
- Timers of what shows something (`ori.while_seen`) go by the clock, so that those of all
  plugins wake a processor together, and rest while no window can be seen. Wayland does not
  say that, but asks for no pictures then; a window whose picture is not wanted for 0.9 s
  counts as hidden. Measured: no wake-up in 10 s with a clock that shows seconds.
- A key mode (`keys.enter`) is a list of bindings with a name. Users of others add a mode
  that locks all keys for the program; here that is `others =
  "program"`, refused without a key that ends it. The keys of a mode do no more than whoever
  turned it on may, which from outside takes full leave. That of a plugin ends with it.
- Handing all keys to a multiplexer inside is among the most wanted things in others
  ([Zellij 387](https://github.com/zellij-org/zellij/issues/387),
  [775](https://github.com/zellij-org/zellij/issues/775)); `keep` leaves some keys with
  the terminal. A mode for held keys (`while_held`) ends also when the window loses the
  keyboard, since nobody then tells what is let go.
- What a plugin keeps (`ori.storage`) is one file of at most 1 MB for each, in the state
  directory of the desktop and not beside the settings, which people share. It is written
  whole and then renamed.
- Light or dark follows the desktop, and is dark where that states no preference. A scheme the person chose is never taken away: it
  gives way only to its own light half or to the one named for it. On Linux the thread that
  waits for screen readers listens for this too, so nothing more wakes, and the first
  window waits at most 20 ms for the answer, or it would flash. Programs that asked are
  told (mode 2031). Everything printed in our own two themes has a contrast of 4.5:1.
- The buttons beside the tabs are the desktop's. On Linux it says on the message bus
  which there are and at which end, and it is heard on the thread that listens already. KDE
  keeps drawings of those of its window theme in `gtk-3.0/assets` in the folder of settings,
  and GNOME's symbols are in its icon theme. `crates/ori-font/src/drawing.rs` reads such
  files, which are shapes in plain colours, and draws them at the size in pixels that they
  are shown at. It refuses a file with anything else in it, and then the buttons are ours
  in the desktop's order. A drawing of one colour that would be lost on our bar takes the
  colour of text. Windows has no drawings to read, so those of Windows 11 are in
  `crates/ori-app/src/system/windows/frame.rs`. It also tells the system where the button
  for maximizing is, without which Windows does not offer its places for windows there, and
  passes on what the system then says of the pointer.
- The frame, the bars and the size of everything around the panes are settings, since people
  part ways there; the design is the default. What
  is hidden stays in reach: every command is in the palette, and a problem still shows at
  the bottom. A new tab, split or window starts where the pane with the keyboard is, each
  with a setting of its own. The least contrast is 1 at first,
  for a scheme's colours are its author's.
- `font.choose` lists the installed fonts that fit a grid, and each counts while it is
  selected, as with schemes. Every font has to be opened to know its widths, so that is done
  on a thread that ends with the list; nothing of it stays. The system's own list is kept
  between two fonts and read again only for one that is not on it.
- Themes of other terminals become files in our own format (`theme.import`), so that there
  is one reader, the built-in theme included, and one file to edit. The person's files are
  never replaced unasked, and every guess is told. A list
  tries each theme on what is open: the change stays unsaved until it is chosen.
- A theme that is being made (`theme.make`) is known to its panel alone until it is saved.
  Nothing of it exists while no theme is being made, but for one that was left with changes,
  which waits to be taken up again.
- Plugins see output as `pane.printed`: whole lines, once each, never again when a screen is
  redrawn or rewrapped. A plugin has one batch at a
  time, of at most 500 rows; what comes faster is passed over and counted, so that a slow
  plugin costs neither memory nor output. The rows are read from the grid after the
  parser is done, and only while a plugin listens: a flood of three million lines then
  took about a third longer.
- What a plugin says of a pane (`pane.flag`) stands on its tab, since a mark there when a
  program waits is what people ask for ([Warp
  8851](https://github.com/warpdotdev/warp/issues/8851),
  [8112](https://github.com/warpdotdev/warp/issues/8112)). The words may come from
  hostile output, so they are cleaned like titles, cut to 14 signs, and at most 8 for a
  pane.
- A tab has the name of `OSC 1`, the window that of `OSC 2`. The next
  title for the window ends the tab's name, so that a program that knows only `OSC 0` or
  `OSC 2` does not run under the one the shell gave. A name that the person gave stands above both.
- A program that asks hears how large the window, its text and the screen are. Where the
  window stands is not told: Wayland tells it nobody, and elsewhere each move would have to wake
  every pane. The title is never told, since a program could have the shell read it as typed.
- What the terminal can do is told as it is: each number in the answer to `CSI c` is of something that works, texts for
  keys and the status line only while programs may have them, and devices that there are not are told as missing. There are never more than 16, as Neovim reads no more.
- A program can take the cursor with its looks and sets, the tab stops and the table of colors along and bring them
  back (`crates/ori-vt/src/terminal/state.rs`). A report that is not whole changes
  nothing. A set that a program loaded is told as ASCII or Latin-1, since the program chose its name. The colors are
  told in hundredths, so only those that would be told otherwise are set, and one that is the theme's again follows
  the theme. Tab stops and the table of colors are not told while more than 64 KB of answers wait: the question is
  passed over, and the program may ask again.
- Controls of one byte (0x80 to 0x9F) are read only after a program left UTF-8 by `ESC % @`, since
  in UTF-8 such a byte is a part of a letter. Keys, the mouse and answers are sent with them if it
  asked for that too, by `ESC SP G`. Text
  without them takes the same path as before; the slow one is entered for that mode alone.
- `pane.asked` uses the look that follows output for `pane.program_changed`; there is
  none unless a plugin listens. `hidden` means that the terminal reads whole lines and
  shows none of what is typed; a program that reads single keys, as ssh does, may show
  or hide them itself, so there it is not known, nor on Windows and other machines. A
  plugin that types an answer does so only where it is known that the line shows.
  Measured with 50 lines a second in a hidden tab: 5.0 ms of processor and 72 wake-ups a
  second with a listening plugin, 1.7 to 3.3 ms and 53 without.
- A key that depends on what runs is looked up when it is pressed, and only for such keys.
  Others start `ps` for each key and lose input ([vim-tmux-navigator
  417](https://github.com/christoomey/vim-tmux-navigator/issues/417)). The look is on a
  thread of its own and is waited for at most 50 ms; without an answer neither `running`
  nor `not running` holds. At most four looks may be stuck at once. Measured: about 2 ms
  for such a key on a busy machine, against 0.1 to 0.5 ms for one that does not ask.
- Whoever names a pane to type into means that program. So `edit.paste` and `input.key`
  with `pane` reach it alone, run no key binding, and fail if it is gone, has ended, is
  cut off, or is one that tmux speaks in.
- `ori.regex` is the `regex` crate the app has already, whose time grows only with the
  text; it adds 22.5 KB to the program. A compiled pattern is refused above 1 MB. Five
  ordinary ones took 9 to 438 KB each.
- Lua never runs inside the parser or the GPU pass. Console hooks run on batches
  with an instruction budget, so a slow plugin cannot stall output.

## Leave for programs outside

Any program of the same person can reach the control socket, so typing from outside was
refused elsewhere, or wanted behind a leave that no program can give itself, with a sign
on the window (wt#9368, wt#20403).

- `control.outside` says how much is allowed: nothing, reading, arranging or everything,
  by the effect that each command declares. At first it is nothing, and there is no socket.
  Reading covers what the windows show, pictures of them too, and single settings. What a
  plugin has to be allowed beyond that takes full leave: the person's files, and the
  variables their programs get, where keys and passwords are kept. Reading tells nothing of
  settings and shortcuts that may hold a password, and arranging can leave nothing behind
  that acts later.
- Its scope is `Hand`: only the settings screen changes it, it ends with the app, and in
  the file it counts as a mistake. What a program or a plugin types and clicks can take
  leave away and never give more. `--control` gives all of it to a terminal that whoever
  starts it wants driven, such as a test.
- While somebody drives the app every window says so, in the status bar or, without one,
  in the title bar, and until three seconds after the last caller left. That takes one
  wake-up; a caller that waits takes none.
- It is no wall against a program that already runs as the person and can read other
  programs' memory or press keys through the desktop. It keeps out what merely finds the
  socket.

## Language models

`ori-term mcp` lets the client of a language model drive a running terminal, over the
Model Context Protocol. It is a process that the client starts and speaks to through
its input and output. It opens no port, and a terminal that nobody drives has nothing
of it. No model, account or request to the network is part of the program.

- Its tools are made from the registry, so a new command is a tool at once, a
  plugin's too, and every pane keeps the id by which it is named.
- The terminal has to let programs in, and without `--allow` a client may only
  read. Arranging and everything else are steps that the person takes where the client
  is set up. A command of a plugin counts as one of the last kind.
- Each tool says whether it only reads or may destroy, for the client to ask first.
- Text is typed byte for byte, with no shell on the way and no Enter added. Keys are
  a tool of their own. The screen comes back as it stands, and a picture shows what
  text does not, with words beside it, since some clients drop pictures.
- A client waits for text to show or for an event, such as the end of a command as the
  shell tells it. Nothing of ours is typed around a command. What only reads runs
  side by side, so waiting holds up nobody; all else runs in the order it came.
- Clients of the newest version of the protocol and those that begin with `initialize`
  are both served. Errors go into the answers and nothing is logged.

## Windows that come back

Losing a session is the fear behind most wishes. What people miss
most are tabs, names and folders, more than text.

- `crates/ori-app/src/restore.rs` keeps one small file for each running app, only for its user:
  windows, tabs, splits, names, folders, profiles, sizes and what had the focus.
  It is written by a thread, five seconds after the first of some changes, and by its end once
  more. At rest nothing wakes for it. What cannot be written, as on a full disk, is said once and
  tried again after 5 s, then ever later up to 5 minutes, together with what is newer by then;
  only then does the app wake for it (`crates/ori-app/src/restore/writing.rs`).
- The app makes the folder for all it keeps once, at its start. Whoever writes later makes only what lies below it, so a
  window that is still open brings nothing back after the app was removed.
- The app holds a lock beside its file for as long as it lives. A start takes over the files
  that nobody holds, so a crash looks like any other end. While another one runs, or if a
  folder or a command was given, it opens what was asked for and leaves the files alone.
- Files of the app are put in their place by `replace` in `crates/ori-config/src/file.rs`: written
  beside it and renamed, so nobody reads a half. A file with the state of the person is readable
  only by them. The settings file, and the first file after a crash, before those it was read
  from go, are on the disk before they take the place; others are not, as that can take long.
- What closes within three seconds of another closes together, and comes back together: a
  system that shuts down ends one shell or window after the other. The last shell that
  a person ends by hand leaves nothing.
- The shell of a tab starts when the tab first comes into sight, so 50 tabs start one shell.
- Panes that come back have their folders asked all at once, each on a thread that ends with
  its answer. They are asked before the windows are made, as on a busy machine a thread may take
  longer than 10 ms until it runs. Once the windows are there the start waits at most 10 ms more;
  a pane whose folder has not answered by then sleeps until it does, or for 2 seconds from there,
  one limit for all, and then starts at home and says so. Losing a pane's folder is worse than a
  pane that comes late. When all have answered in time, no thread and no timer is left. The home
  folder is not asked.
- No command runs by itself. What ran is put at the first prompt, for the person to run or
  not. A command begun with a space is not kept, as shells do. Variables of the shell never
  are, as they may hold secrets.
- With `app.restore = "text"` the last 2,000 lines of each pane come back as well. It is not
  the default, as many do not need it and some call it a risk. `Terminal::written` in
  `crates/ori-vt/src/terminal/written.rs` puts them down as bytes that print them again at any
  width, with looks, links and what the shell marked, but without the prompt that waits.
  `crates/ori-app/src/restore/texts.rs` has a file for each pane, which only its user can
  read, and writes those that changed whenever the file on what is open is written: 3.5 ms
  for each that has its 2,000 lines full. One is
  read again when somebody looks at its pane, and goes with it. Where text is not wanted
  any more, the next writing takes it away.
- On a Mac a window that was in full screen goes there once it was seen, as the system wants.
- `workspace.last` opens what another run left, for a start that was given a folder or a
  command. It leaves alone what is held by one that still runs.
- `crates/ori-app/src/restore/named.rs` keeps windows under a name, in `workspaces` beside
  the settings, one file each in plain JSON. A folder at home is written with `~`, and one that
  begins nowhere is meant from where the app starts or the pane with the keyboard is. A pane
  has `"run": true` only by the person's own hand, and that is not carried over into what
  comes back after a restart. One opens in windows of its own, or as tabs of the window
  in use, or with `--workspace <name>` instead of the usual first window.

## How a program comes up

On Linux and macOS this is code of our own (`crates/ori-pty/src/unix/start.rs`); on Windows
a console has a way of its own (`crates/ori-pty/src/windows/console.rs`).

- Both ends of a terminal are opened so that nothing else inherits them. If they were marked
  a moment later, a program that another thread starts in between would hold the terminal, and
  its tab would not hear that its shell has ended.
- The file, the folder and the shell are settled before the fork. The child then only makes
  system calls, as it may hang on memory that a thread held which it does not have.
- It leaves the program nothing that is open here, whichever library opened it.
- What keeps a program from starting is said in words that tell what to do about it: that a
  file does not exist, is a folder, may not be run, or names a program that is missing.
- The terminal is told that letters are UTF-8, so that taking one back where lines are read
  takes back all of its bytes.
- Linux adds " (deleted)" to the folder of a process once that folder is gone. It is taken off where
  the path is read, unless a folder of that very name exists.
- The app and the daemon raise their own limit of open files as far as the system allows, up to 10,240.
  Whatever they start gets the old limit back, which is why every program is made by
  `ori_pty::program`; a test finds any other way.
- Each door that callers come to keeps one file in reserve. At the limit of open files it is let go of to
  take the caller and turn them away, so they hear it at once and nothing is woken again and again. At
  rest this costs one descriptor for each door and no wake-up.

On Windows a console stands between a program and the app. The system's own leaves out what it does
not know, such as pictures and `tmux -CC`. So the app brings Microsoft's newer one, `conpty.dll` with
`OpenConsole.exe`, in a folder named by its version beside the app, and loads it by its full path from
there alone. The system's is taken if a setting says so, if the
files are missing or do not start, and for the rest of the process once a newer one has ended by
itself. The newer one passes output on unchanged and never draws again: the terminal alone knows where
the cursor is. So the prompt keeps its row at every size and goes back to it once there is room, as
PowerShell goes on typing there, and the talk with tmux answers the console when it asks for the
cursor in between. Measured in a VM, system's and newer: 100 MB of plain text 8.1 and 1.2 s, coloured
6.9 and 1.6 s; 1.4 and 2.2 MB of memory for each console; 92 and 0 of 20,000 lines lost while the
window changes size; the first prompt of cmd after 23 and 21 ms. On Linux and macOS there is none of it.

The newer console lets a program in before it has set itself up, and is then deaf to what is typed.
So a program starts only when the console's first thread has ended, which says that it is done; after
3 s it starts all the same (`crates/ori-pty/src/windows/console.rs`). That puts the prompt off by some
2 to 13 ms. A `.bat` or `.cmd` file gets a line of its own form, for the system's shell by its full
path, as that reads a line by other rules than programs do.

The console is not told which window shows it, though the library can be. The window would then own
a hidden window of the console's process, and Windows has it wait for that process: with a console that
stands still it could not be restored or brought up, and lost clicks and keys. A sign-in dialog that opens
behind the window is the smaller evil.

## Programs that outlive the app

People want what they run to survive a crash of the terminal. Where
a second terminal stands in between and draws for the first, lines and sizes go wrong, so here
none does.

- `crates/ori-daemon` is a small process that owns the programs: it starts them, holds their
  terminals and knows how they ended. On Linux and macOS it hands the terminal itself to the
  window over a socket. Output goes from the program to the window as it does without a daemon,
  and is as fast; the daemon hears of a pane when it opens, ends or is left. While windows are
  open it sleeps.
- It is this same program, started with a word that `crates/ori-app/src/main.rs` looks for before
  anything else, so it loads no settings, fonts or graphics driver. The app starts it from the
  file it runs itself (`crates/ori-app/src/owner.rs`). On Linux that is `/proc/<its number>/exe`, which still leads there after an update has
  deleted or replaced the file. On macOS and Windows there is only the path, which leads to the new program after an
  update; if that one speaks another protocol, it refuses, and the app says that programs end with the window. With one shell it has 2.7 MB of
  its own, 1.3 MB of which nobody shares, and a thread more for each
  window. One thread waits for the end of all shells, by a descriptor for each: with 50 tabs the daemon has
  3 threads and 1.3 MB of its own, where a thread for each shell made it 52 and 2.1 MB. That costs one more
  open file a tab. Where the system has no pidfds, each shell has a thread for that
  (`crates/ori-daemon/src/ends.rs`). It ends with the last of them.
  The program grew by 0.4 MB for it. On the test laptop the first window shows after 17.6 ms with it and
  15.0 ms without, later ones after 14.0 ms, and foot's after 26.1 ms (medians of 25).
- `crates/ori-app/src/owner.rs` looks for it in a thread while the first window opens. If it can
  neither be found nor started, the app owns its programs itself, and the status bar says so.
  `app.outlive = false` does the same without a word.
- A daemon that lives and says nothing must not keep the window from opening. So each question to it waits 5 seconds
  at the most (`PATIENCE` in `crates/ori-daemon/src/lib.rs`): on a machine with three times the work it can do, the
  longest of thousands of answers took 0.11 s. The text of a terminal may take longer to write down, so whoever wants it
  asks something short first and then waits up to a minute, and after a long state was sent the limit grows with its
  length. Daemons of older versions are asked side by side and cost the time of one.
- Once one was silent it is not waited for again until it answers. New programs begin in the app itself, and the status
  bar says so once. If it hangs already when the app starts, the app owns its programs for that whole run, even if the
  daemon wakes. A daemon that hangs is never replaced and its line is not closed: once it wakes it would read the same
  shells beside the window. A window whose programs nobody can tell of stays in its file for another start.
- While an answer is still owed nothing else is asked, so that it is not taken for the answer to something else (`owed`
  in `crates/ori-daemon/src/client.rs`). A shell that comes with it is given back: a new one is ended, one that was to be
  taken up is left again with its text. If a message went only in part, nothing more is sent on that line, as it would be
  read as the rest of that one (`torn`). `crates/ori-daemon/tests/hangs.rs` holds this with stand-ins that do one thing
  wrong and, on Linux and macOS, with real daemons that the system has stopped.
- Folder and variables come from the window with each start, never from the daemon.
- What is long goes to the daemon as raw bytes behind the message and not inside its JSON: the
  variables of a shell and the description of the windows.
- Taken up is what a killed window left, by the next start that would bring windows back. The daemon
  is told of the windows, tabs and splits in the next turn of the event loop after a change, once for all that changed together and only if it differs, which is newer than the file; what
  stands in neither gets a tab. Panes out of sight are taken up as well.
- While nobody shows a program, the daemon reads what it prints, or it would stand still, into
  a terminal of its own with as many lines as `scrollback.lines` allows. `Terminal::again` in
  `crates/ori-vt/src/terminal/again.rs` puts down the state of a terminal as bytes that bring another
  one there exactly, in the middle of a sequence or a letter too. Nothing is answered meanwhile, or
  again.
- What a window that dies had set in its terminal is known to the daemon by a note that the window left with
  it: `Terminal::manner`, the part of `Terminal::again` without text. Whether a new note is due is told by
  `Terminal::manner_key`, a sum of that same text, so nothing can be in the note and missing in the
  question. Left out are what passes as a program draws (whether the cursor shows, pictures drawn in one
  go, the pen), and loaded letters and macros, which may be large.
  The sum is made when the pane is looked at, once for all that came since, and never by a timer. Reading
  output only clears it: every sequence does but those listed as drawing, so one that nobody classified
  counts as a change. If the app dies, what can be lost at the worst is what was set after the last look.
  A sum costs 2,000 to 3,000 instructions. A key at a prompt makes none, a command one or two, and 3
  million lines three.
- Several windows can show one shell. With one window the daemon only passes the terminal on and holds nothing of what is shown.
  While several show it, the daemon reads (`crates/ori-daemon/src/shared.rs`), keeps a screen of its own and writes to each
  window by a thread for each, so that a slow one holds nobody up; the last one gets the terminal back. That costs about
  3 MB with 10,000 lines and 0.1 MB for each window beyond the second, of which 2.1 MB stay when it is one window again.
  Which window gets, answers and sizes the shell is decided in `crates/ori-daemon/src/views.rs`. `tab.show_again` shows the
  program of a tab in another window, and `pane.watch` makes a pane read-only. The window typed in last sets the size.
  Where that is larger than a pane, the pane shows the part with the cursor, and the status bar says so. A service says in its greeting that several can show a shell (`shares`). On a Mac one
  that does not is not asked to, as the program could stand still for good.
- **What a crash loses** is the text of the window that died, its scrollback too (on Windows all but the last screen),
  and what it had read and not shown. How the terminal was set is not lost: the window notes it in a shared piece
  of memory whenever it changes. The program is told of another size when its window
  dies and of its own when the next one is there, since two sizes told at once are one signal and change nothing for
  it. A full-screen program then draws itself anew, and a shell its prompt, under the last 2,000 lines if
  `app.restore = "text"`. On Windows neither `cmd` nor PowerShell draws a prompt at another size, and the newer console
  never draws its screen again. So a short-lived process of the service reads the last screen from that console, with
  16 colors and the cursor, when the next window takes up the shell or the service begins to keep it
  (`crates/ori-daemon/src/windows/picture.rs`). Saved lines that are on that screen too are shown once.
- If the daemon dies, the windows go on: they have the terminals. Those shells then end with their
  window, which the status bar says at the next tab. That one begins another daemon.
- Closing a pane or a tab ends what is in it. Where something runs in a window that is closed, some want to be asked
  and others want it to go on, so the question offers both, and `app.on_close = "leave"` does the second
  unasked. `crates/ori-app/src/restore/left.rs` leaves a window: each program goes to the daemon with the
  state of its terminal and with how the window was. The next start brings all of it
  back, and `window.take` one window at once; `window.left` lists them. A window whose shells only wait
  is just closed. The state has as many lines as the setting allows, up to 256 MB, and is cut at its older end beyond
  that. If it is longer than 16 MB, it goes in parts to a side that says it takes them; an older version gets the last
  16 MB, or the 10,000 lines that it holds.
- If a shell cannot be handed to a window, the daemon keeps it and reads on. A window that a message does not reach
  counts as gone. One whose own line ends asks the daemon whether it still has the shell before it reads by itself, so
  that two never read one terminal.
- **Shells of another machine** (`crates/ori-daemon/src/far.rs`): the person's own `ssh` starts this program there with a
  word of its own, and that is a window of the daemon there. Everything goes over its two streams, one
  login for all panes of a machine. The machine belongs to the pane.
  - The window waits for nothing: a pane opens at once, and what is asked for goes on its way. Which program
    runs and where is told by the other side, 200 ms after it printed; at rest nothing is sent.
  - A shell may print 256 KB more than was read here, so a flood neither fills memory nor holds up another pane.
  - The other side passes the bytes on and reads them into a terminal of its own too. If the line goes, it leaves each shell
    in exactly the state it had.
  - A pane whose line has ended stays, takes no typing, and is shown again once there is a line. That is tried after 1 s and then
    ever more seldom, up to once a minute, without a question. If the machine refuses, only Enter in the pane tries again, which may
    ask. A line can be dead for hours without the other machine knowing, so its daemon asks the old end to give up what
    a new one wants.
  - What ssh asks comes to the window by `SSH_ASKPASS` and a socket only the user can open
    (`crates/ori-app/src/hosts/ask.rs`). What is typed there is neither shown, copied nor told to programs that drive the app.
  - It is the same from Linux, macOS and Windows. The other machine is Linux or macOS: on Windows the program
    refuses to be the far end, and says so.
  - Two versions join each other if the number in their greeting is the same (`LANGUAGE` in
    `crates/ori-daemon/src/far/frames.rs`), whatever their versions are, in both directions. **The number goes up**
    only if an older side would take a message for something else than it is, or could not go on without what is new.
    The two then say which version is where and do not join, so this takes the shells of other machines from everyone who has
    not updated both ends. **A field of the greeting** is for everything else: a side says in it what it can read, a side
    of before leaves it out, and it is then not sent what it does not know. That holds for a new kind of message too,
    as an unknown one ends the line. `any_folder` is the first such field, and `clears`, by which the far end
    says that it knows `Order::Clear`, the second.
  - A folder goes over the line as its bytes, since Windows and Unix write paths down differently. A name that is no
    text is told only to a side that said `any_folder`. On Windows its bytes are kept as lone surrogates, so that a
    split opens in the same folder.
  - A pane that is shown late has the size that it was given in the meantime.
  - If `ssh` is not there, no pane opens, and the message names `app.ssh` and where Windows has one.
  - **A machine without the app** can be given this very file (`crates/ori-app/src/hosts/copying.rs`). What finds no app there says what machine it is, which changes nothing. Only if it has the
    same system and processor, no file of that name and a folder that can be written to, the person is asked. A yes sends
    the file through ssh's input: nothing is downloaded, as many such machines reach no other. It gets its name only
    once all bytes are there and it has run, so one that cannot run there leaves nothing. Then it is started
    over the same connection, and the panes that waited go on by themselves: each connection more may ask for a
    password or a key once more. All that is said passes through the shell of the login to `sh`, in single quotes.
  - It asks each time a pane is opened there, as without the app nothing comes of that pane; a "no" ends the matter for
    this pane. At rest there is no thread and no list for it.
  - Links to files, folders and the scripts that mark prompts are matters of the other machine: nothing it prints opens a
    file here.
- What counts as running is a program in front of the shell, or a command of which the shell told that it began
  and not that it ended: a loop is run by the shell itself. The terminal knows the second
  (`Terminal::runs_command`), also after it was taken over.
- A system that ends all processes of a person who signs out (`KillUserProcesses` of systemd) ends the daemon too.
- Each version of the protocol has a socket of its own. A newer app starts nothing in an older daemon, but
  takes up what was left there, in the words of that version, from number 3 on; `Older` in
  `crates/ori-daemon/src/client.rs`. It has a line there only while it shows one of its shells, so that
  daemon ends with its last. The number also goes up when new shells are to have what an older daemon cannot
  do: an update ends no daemon, and with the same number the old one would be asked for new shells for as long
  as one of its own is open. A daemon of a number that is not known is said to be there and left alone. One
  that is started at the socket of another number refuses, which happens if the file of an app that runs is
  replaced; that app then runs its shells itself.
- A new window comes up normal, maximized or in full screen (`window.start`), and the first one at a place if one
  is set (`window.place`); later ones are placed by the desktop, so that none hides another. With
  `window.remember` a new window looks like the one that closed last, kept in `window.json` beside the other state
  and written only when a window goes. Windows that come back with their tabs keep their own look, and their place
  where the system tells it, which Wayland does not. A place counts only while a screen is there.
- **Ended panes.** `panes.ended` says which panes stay when their program has ended: those that
  failed before anything was typed there, all, or none. A line
  below the output names the program, its code and two keys: Enter runs the same command again, in
  the same pane, folder and profile, below what the last one printed; Ctrl+D closes.
  Ctrl+C does nothing there, as whoever presses it twice to stop a program would lose the pane.
  The editor that `scrollback.edit` opens is an exception: left with code 0, its pane closes, also
  under `always`. After an error it stays under `always` and `failed`, also if something was typed into
  it. Under `never` it closes in any case.
- **Starting again.** `pane.restart` runs the program of a pane once more in its place, with its
  command, folder, profile, host and size, and what was printed stays above. The pane gets a new
  content id, so that neither late output nor the late end of the old program reaches the new one.
  It asks first whenever closing the pane would. Panes of tmux refuse, as their programs belong to
  tmux.
- **Clearing.** `scrollback.clear` clears a pane whatever runs in it, with Cmd+K on macOS and no key elsewhere.
  `all` moves the prompt and what is typed there to the top and drops everything above; `history` drops the
  scrollback only and leaves the screen. In a program that fills the pane both drop only the scrollback. The
  terminal does it itself and types nothing to the shell, so that it works while a program runs. On Windows a console has a copy of the screen. The newer one can drop
  it but for the row with the cursor, which is done only while nothing but `cmd` runs in it: any other editor of
  lines would go on at its old row. There `all` keeps that one row, of a longer prompt too. Everywhere else on
  Windows `all` drops only the scrollback, and the status bar says so.
  Our own copies are told (`Source::clear` in `crates/ori-pty`), or the lines would be back when a window takes the
  shell up: the screen of the daemon while several windows show a shell, which passes it on to the other windows, and
  that of the far end for a shell of another machine. A window alone with a shell of this machine has the only copy.
  An older far end does not know the order and would end the line at it, so it is not sent, and the status bar says
  that the lines may still be there. What is printed in the moment before the order arrives is cleared in the copy
  too. If a pane is cleared while its line is down, the far end does not hear of it, and its text comes back with
  the line. What tmux itself keeps of a pane that it shows here is not cleared.
- **Settings from other files.** `include = ["colors.toml"]` at the top of a settings file takes in others. Of
  those the later counts more than the earlier, and the file that names them most. Names count from the
  folder of the file that says them, and `~` works. A missing file is told with its line and stops nothing;
  it counts as soon as it is there. At most 64 files, 8 deep and 4 MB together; a circle is told and not
  followed. All of them are watched like the settings file itself, and while one is half written, what it said
  before stays. What is wrong in one is told with the file it stands in, to scripts by `settings.file` as well.
- On Linux each program in a pane, and the daemon, gets a scope of its own from the person's systemd
  (`crates/ori-app/src/system/linux/scopes.rs`), as Konsole and VTE do it
  and [people asked of tmux](https://github.com/tmux/tmux/issues/428).
  If memory runs out, what is ended is one program, and with `OOMPolicy=continue` not even its shell. The app
  asks on a thread that ends with the answer; nobody waits for it, and without systemd nothing happens. While the
  kernel moves a process, no process and no thread begins anywhere, for some 10 ms. So a program is moved only
  once a picture shows what it printed, or, if it is silent, with any picture two seconds after it began; until
  then a handle to it is held, as its number could go to another. It is not
  done where the app does not itself run under the person's systemd, as over ssh or in a session begun from a
  console: there programs go on after the last logout, and in a scope they would not. What a shell starts before
  it is moved stays in the old group. It costs 1 to 2 ms more from asking for a tab to its prompt (55 instead of
  54 ms on a laptop at rest), and systemd 3 ms of processor time a tab.
- On Windows the daemon keeps the pseudo console and the app fetches copies of the two ends of its
  pipes, so the bytes do not go through the daemon there either. A new size is asked of the daemon.
  If the daemon dies, the shells there end.

## Newer versions

What people fear of an update is that it closes their sessions, nags, or acts without having
been asked, and that it leaves them without a terminal.

- `crates/ori-setup` installs, updates and removes. It lies beside the app where our installer put
  it, and the app starts it and does none of this itself. A copy without it belongs to a package
  manager or to whoever built it: that one never offers an update and never looks for one. Neither does a build without a key, which could take none.
- On Linux a first installation asks whether the app shall be the terminal that the desktop opens, with yes as
  the answer to Enter. An update and `--quiet` ask nothing and change nothing, and where no desktop runs, or one
  that cannot be told, the question is left out.
  `crates/ori-setup/src/desktops.rs` has one table with a row for each desktop: how it is known, which values it
  reads and what they become. Only the desktop that runs is changed. What was there before is noted first, in a
  file of its own beside the list of what was installed, since an older version writes that list anew. Removing
  the app, `ori-setup --no-default` and going back to a version that knows nothing of the note put it back, but
  only where the value is still ours: a terminal chosen since stays.
- On Linux a desktop finds the icon by the name of the app, among installed files. The program gives its
  windows the same icon (`crates/ori-app/src/system/linux/icon.rs`), for a copy that was never installed. The installed one comes first, as a set of icons may have its own.
  It is given after the second picture of a window, as asking the desktop and unpacking it would hold up
  the first by more than a millisecond.
- **Consent**: `app.updates` stands at `ask`, and nothing goes out before a yes, as a terminal has
  to work without the network. The installers of Linux and Windows ask when
  a person runs them; in all other cases the app has one sign in its status bar, once. An answer
  given to the installer is taken over into the settings, which count from then on.
- **When**: `crates/ori-app/src/updates.rs` looks at the clock after the first picture and whenever
  something opens, and at most once a day has the installer look. There is no timer, so an app at
  rest does not wake for it, and a thread lives only while the installer runs.
- **What is sent**: one request for the file `ori-term.latest` on the release page, made by the
  system's own `curl` without a name, a version or the person's settings for it. The page sees the address of
  the computer, and the question says so.
- **What is believed**: `crates/ori-setup/src/update.rs` reads nothing in that file before its
  signature is found good by a key inside the program. Others fetched updates in the clear or
  unsigned (iterm2#4166, zellij#2237); a sum from the same server would only say that the server agrees with
  itself. The list names the size and the sum of each package. One that was signed before the
  last one seen is refused, as is a version that is not newer than the one that looks. A list can
  name a further key, for the version that reads it alone, so a lost key does not end all updates.
- **The change**: the new version is unpacked beside the old one and started once with `--version`
  before it takes its place. On Linux a link is exchanged, on a Mac the two bundles are; on Windows the
  three files are renamed, and what broke off there is undone, at the latest by the next run. Nothing
  is closed or started again: the open app runs on from its old files, and the new version comes
  with the next start.
- **The way back**: the version before stays, and no older one unless it still runs. `ori-setup --back` or `app.go_back` exchanges the two. The one that was left is not
  installed again unless the person looks for updates themselves.
- After an update the sign says once which version is there, and what it brought. A look that
  fails without having been asked for says nothing on the screen; `app.show_update` has the day
  of the last one that succeeded.
- **The earlier name on a Mac**: whoever drags the app to the others replaces only one that is called the same, so
  "Ori Term.app" would stay beside it, and its icon in the Dock would go on opening the old version. The app looks for
  it once at a plain start (`crates/ori-app/src/oldapp.rs`), only in its own folder, and asks whether it is to go to the Trash. A no
  holds for good. One that is open is left alone and asked about at the next start. The Dock is the
  person's, so the app only says what is to be done there.


## tmux

Servers have tmux where nothing else may be installed, and people stay with a terminal that shows
its windows as tabs. `tmux -CC`, typed in any pane here or over ssh, does that.

- `ori-tmux` is the talk and knows no window: bytes come in, and news, output and lines to send come
  out. The thread that reads the pane has it, so a flood is parsed there and holds up nobody.
- **What a pane prints never chooses what is typed.** Any file can look like tmux, its first answer
  included, and the lines for tmux then reach a shell. So lines are made of fixed words, numbers and what the person
  typed, nothing is sent before tmux seems to have answered once, and what is typed where tmux was started is dropped
  while the talk lasts.
- The pane it was started in stays as it is and stands by. Escape there detaches.
- A tab of tmux is arranged by tmux alone, in its cells (`crates/ori-mux/src/exact.rs`). What the person
  does to it goes to tmux as a command and shows once tmux says so. The room that is asked for depends
  on our window and on how the panes lie, never on sizes that tmux sent, or it would shrink by itself.
  Of several sizes only the last is sent once the one before was taken.
- A terminal gets its new size on the reading thread, before the output that was made for it.
- Closing a tab or a pane ends it in tmux as it does here, after the same question. Closing the window or
  the app detaches, and a restart does not bring those tabs back: the shell is offered its command again.
- After a crash, or once a line to a machine is back, the shell still talks with tmux and nobody listens.
  What is written down of the pane says so, and the talk goes on: one question is asked, and all
  before its answer is dropped. Where the shell is back in front, nothing is typed.

- A new tab beside one of tmux is a window of tmux while `shell.new_tab` follows, and a split
  likewise. What names a machine, a profile, a folder or a command is an ordinary tab.
- **The end** is seen by what tmux says, by a prompt mark or an escape between its answers, and by a time that
  is counted only while tmux owes an answer: if the shell is back in front by then, the talk is
  over. Over ssh that cannot be seen from here, so the person is told after some seconds.
- At its end tmux waits for an empty line and drops what comes before it (`wait-exit`). What
  was on its way at that moment would otherwise be typed into the shell and run there. If tmux
  is killed, nothing can hold that back.
- A pane that is left waits a moment for tmux to let go, as what is still to be written is lost with
  its reader. If the line is dead, the window goes on, and what tmux still says is not shown as text.
- Titles at the border and scrollbars take room that the layout does not tell of. A subscription tells
  when they change, and another what runs in each pane. They cost the tmux server a look every second,
  and us nothing.
- tmux 3.2 is the oldest that is taken, as those before cannot hold back the output of one pane. It gives all windows one size.

## Text with a colour of its own

People who read logs want words and addresses coloured whatever printed them (warp#4646,
wezterm#1759), all the time and not only in a search (wt#9965).

- `crates/ori-app/src/highlights.rs` looks for the patterns of `text.highlights`, and those
  a script gives one pane, in the lines on show. It uses the matcher of the search, so a
  match may go over the end of a row, and wide letters count right (kitty#9705).
- Nothing is kept for lines out of sight. A new width or cleared text needs no care, and
  no plugin wakes for it.
- It looks again only when the pane changed: 0.1 ms for a full screen of 200 by 60 with
  four patterns, and nothing at rest. Programs that fill the screen are left alone.

## Text from right to left

- The cells keep the order in which the text was printed: programs, searches and copies count on
  it. Only what is drawn, and what the pointer meets, goes by the order in which it is read
  (`crates/ori-vt/src/bidi.rs`). So the cursor, the selection and links go by the letter.
- A wrapped paragraph is put in order as one, by Unicode's rules, and each field between
  frame lines by itself, or two fields of a table would change places.
- What a program puts over such a text, as a counter over a page, is put in order by itself too: the
  cursor was sent there, it looks unlike what it follows, and it does not begin with a letter from
  the right.
- It is on without a setting. A program that puts its text in order itself says so with `CSI 8 l`, and which way a line runs is kept with the line.
- A line without such a letter is looked through once when it changes, and costs nothing more.

## Character sets

- A program can put sets into four slots and choose which of them a byte is read from. Bytes from
  80 on are UTF-8 all the same, until a program asks for ISO 2022 with `ESC % @`.
- A set is a number. What it holds is written as what differs from an earlier one, so that 123
  sets take 7 KB, and the cursor of a screen keeps 11 bytes for the four slots and what waits for
  the next letter (`crates/ori-vt/src/charsets.rs`). Plain text asks one flag whether any of it matters.
- When a command ends in a shell that marks its prompts, the usual letters are back, without a
  setting: a binary file that was shown leaves no shell in line drawing. A mark in
  hostile output can bring about nothing but ASCII.
- Sets of two bytes are left out: three of them alone take 40 KB, and people want whole streams
  converted instead. Their pairs show as two letters of ASCII, so that columns stay in place.
- What is in force goes along when a terminal is handed over (`crates/ori-vt/src/terminal/again.rs`).
  Text that is kept is written as the letters that were seen.

## Letters of several characters

- A letter that has no room, because wrapping is off or its line is too narrow, is left out with all
  that joins it, and the letter before it stays as it was. Whoever takes over
  the terminal in the middle of it leaves out the rest too.
- A picture and what is joined to it are set once if they come in one read. In pieces each character
  is asked about by itself, with the same result.

## Signs

- What has to meet its neighbour is drawn at the size of the cell and never taken from a font, since fonts
  leave gaps: lines, blocks, Braille, Powerline and the signs of commit graphs. Their
  lines are as thin as all others.
- Characters of the private use area mean what each font likes. They come from the fonts that the
  person named, then from an installed one that has icons, the one with the most of them first, and only
  then from any other. Otherwise an icon could be a letter of some other script.

## Colours that programs set

`Palette` in `ori-vt` holds the colours of the theme and, over them, those that a program
set, by whatever sequence: xterm's numbers, kitty's names (OSC 21) and iTerm2's keys all end
there. It also has the colour of the tab and what was saved, 16 at most, of which the oldest
goes. So one reset takes all of it back, and a theme that changes keeps it.

A colour can follow the text instead of having a value: the cursor, the letter under it and
the selection then take the colours of the cell, and with neither for a selection the two
are exchanged. The colours of the scrollbar, of links and of the tab bar can be asked for
and not set. Text may have one colour for a light ground and one for a dark one, as in
iTerm2. A cell has room for a number only, so such pairs are in a table of fixed size,
48 KiB, whose pages are not touched before one is used.

## Notifications

What a program announces reaches the person wherever it runs, over SSH too, and people
want it from every terminal.

- `crates/ori-vt/src/terminal/notice.rs` reads OSC 9, 777 and 99, kitty's protocol with its
  pieces, buttons and reports. What ConEmu has under the numbers of OSC 9 is never shown,
  progress above all: that stands on the tab. A piece may end within a character.
- `crates/ori-app/src/notices.rs` decides: shown unless that very pane is being looked at,
  which `notices.show` changes. A long command that ended is told of the same way.
- A click brings the pane, its tab and its window to the front and tells the program,
  if it asked for that. It never runs or opens anything the sequence named
  (kitty/CVE-2022-41322): icons are names, never files, and text is never read as markup.
- A pane has at most eight on show. While the desktop has not answered for one, only the
  newest that would take its place is kept, so a flood is a few calls.
- `crates/ori-app/src/system/linux/notices.rs` speaks to the desktop's service through `crates/ori-app/src/system/linux/bus.rs`, in one thread that
  begins with the first notification and sleeps between them. Without a service nothing
  is shown and nothing waits.
- `crates/ori-app/src/system/windows/notices.rs` shows them as toasts. Windows takes them only
  from an app it knows, so the first one puts our name into the person's registry, and a copy
  that nobody installed shows them too. One in the list still leads back while we run.
- `crates/ori-app/src/system/mac/notices.rs` asks the person at the first one. Refused, or
  outside of a bundle, nothing comes in their place.
- Wayland lets a window forward only with the token that came with the click
  (`crates/ori-app/src/system/linux/forward.rs`). The first window uses the one that the menu gave
  its start, or strict desktops leave the keyboard where it was.
  A browser that already runs needs one that
  names the press it was asked for with. The window library leaves that
  out, so `crates/ori-app/src/system/linux/tearoff.rs`, which hears of presses for drags, asks
  for it. It hears of keys only while letters lie on links.

## What a program says it is doing

- A program can say that it works, waits for the person, is done or has failed, for itself and for parts
  of what it does (OSC 7501, `crates/ori-vt/src/terminal/status.rs`). One word for the most urgent stands on
  its tab: who waits for the person comes before who goes on without
  (`crates/ori-app/src/doing.rs`).
- A pane keeps 256 of them, each of 4 KB at most, and the one not heard of for longest goes for
  a new one. Works and waits are over once the program is; done and failed stay to be seen.
- A program may also ask whether anyone can see it (mode 2033), and save itself the work if not.

## What a program may change outside its pane

A program can ask for another size of its window, or to have it moved, minimized or raised.
Old programs set 132 columns and break without them, and others want a way to forbid it, so `window.control`
says how far it goes: the size alone at first, everything, or nothing. Only the pane that is alone in its window gets
it, without other tabs too, as each could want another size, and the text never gets fewer than 40 columns and
10 rows or outgrows the screen. A program that wants to be raised only has the window marked, so that it never takes
keys that were meant for another.

`Terminal` only says what was wanted (`crates/ori-vt/src/terminal/window.rs`). Of all that arrives between two turns of
the app's loop, the last of each kind counts, so a program that asks a thousand times moves the window once
(`crates/ori-app/src/hearing.rs`, `crates/ori-app/src/wishes.rs`).

It can also give function keys a text of its own. That is off at first (`input.key_overrides`),
since such a key types what the person never saw. Turning it off forgets the texts.

A sum of the screen (DECRQCRA) lets a program work out what others printed there, so it is given only if the person
allows it (`panes.checksums`), which tests of terminals need.

## The bell, and tunes

The core hands on what a program wants to be heard: that it rings, in which tone if it chose
one, and notes, whether they came as DECPS or in the language of `PLAY`. It knows no lengths of
samples and no devices. The string of a tune has a state of its own in the parser, so plain
text pays nothing for it, and any character that is no music ends it and is printed.

Sounds are off at first, as most ask for that; those who want one mostly want that of their
desktop. On Wayland and X11 the desktop rings its own bell. Files
and tunes go to whichever player the system has, started when there is something to hear: a
library for it would add to everybody's start and hold a device open. One sound is played at
a time. Bells that come meanwhile are dropped, as a program for each has stopped other
terminals, and notes that come meanwhile are the next tune, 4,096 at most and a minute long.

A pane can light up instead. That is one plain colour over it for 120 milliseconds and
never more than twice a second, as three flashes a second can bring on a seizure.

## Text of several sizes

Headings and large emoji are asked for wherever terminals are discussed, and one protocol has
them: kitty's OSC 66.

- A block of cells holds such text (`crates/ori-vt/src/block.rs`). Each of its cells knows
  which one it is, so any row can be drawn, kept in the scrollback or moved by itself. Only
  the first has the text; the others are spacers as the second half of a wide letter is, so
  what reads text finds it once.
- No operation leaves a part of a block: what cuts one erases it. Rows with a block of
  several rows keep their columns when the width changes, as lines of their own.
- The grid knows whether any tall block may be on the screen. Without one, printing costs a
  single test for each run of text.
- The renderer lays the letters on the cells' grid times the scale, not whole pixels, so
  pieces of a line join without gaps (kitty#11129), and draws of each row only its slice. A
  cursor, a selection or a hit covers the whole block.

Letters that are rarely asked for are drawn in `crates/ori-render/src/rare.rs`, and a row without them takes a way that
knows nothing of them. Raised and lowered ones (SGR 73 and 74) have 0.6 of the size and stand off the line, as mintty
has them; users of others asked for the same ([Ghostty](https://github.com/ghostty-org/ghostty/issues/4303),
[Contour](https://github.com/contour-terminal/contour/issues/904), where letters that are only moved are called broken).
None is smaller than 10 pixels. Black letters, frames, circles, the marks of ideograms and the ruled lines of DECDRLBR are
drawn too. Fonts 11 to 19 are not, as they would need a setting for nine fonts that nobody asked for.

## Many cursors, and the pointer

Editors that change many places at once want real cursors there, not painted cells, and
programs want the pointer to say what a click does.

- `crates/ori-vt/src/terminal/cursors.rs` keeps kitty's extra cursors as one byte for each
  cell of the screen, and nothing before the first is set. They belong to places, not to
  text: scrolling leaves them, clearing the screen or changing to the other one removes them.
- The renderer draws them with the cursor, in the same phase of its blinking and hollow
  without the keyboard, over both halves of a wide character. They share one colour,
  which the program may set apart from that of the first.
- A sequence may have 256 numbers instead of 32, so that a hundred cursors fit in one.
- `crates/ori-vt/src/terminal/shapes.rs` knows the pointer's shapes by their names in CSS, with
  a stack of 16 for each of the two screens. Other names change nothing.
- Over a link or folded lines the pointer is ours, and with Shift held too, unless the program asked for
  Shift. The shape changes at once, not with the next movement.
- A program may say when typing hides the pointer. If it says nothing, the person's setting holds.
- `crates/ori-vt/src/terminal/locator.rs` is DEC's locator, which few ask for. It takes clicks only if the program wants them
  reported, and never the wheel. The terminal hears of the pointer even while nobody asked,
  as a program may turn the locator on and ask at once. Like the mouse modes, it goes off
  when its command ends. What a button sends
  is not for a program to choose: a click would type it into the shell.
- To a program its pane is the window, so the pointer that goes to another pane has left.

## What shows through

- The plain ground of the panes lets through what is behind. Text, floating panes and all that is
  around the panes stay solid. Cells with a colour of their own do too, unless
  `window.opacity_colors` is on: people whose editor or tmux paints its own ground ask for that. Their ground then covers as much as the plain one and stands in
  its place, as two see-through grounds over each other would let less through and mix their
  colours. What marks something, a selection, a match or the cursor, stays solid.
- `window.opacity` and `window.blur` are two settings. `window.solid` makes one window
  solid for a while.
- The app's own colour is cut to what is around the panes (`crates/ori-render/src/quad.rs`),
  as nothing may lie under what shows through. In a solid window it also stands in for a
  pane that has painted nothing yet.
- The surface has an alpha channel only while something shows through
  (`crates/ori-app/src/backdrop.rs`). A solid window is what it was: the desktop knows that
  nothing behind it needs drawing.
- The blur is the desktop's work: the common protocol or KDE's under Wayland, KDE's
  property under X11 (`crates/ori-app/src/system/linux/blur.rs`), and what macOS and
  Windows 11 have. Without it, the window is see-through and sharp.
- Drawn by the processor, as in the first frames and without a GPU, a window is solid.
- On Windows every window is drawn through a composition surface, as Windows Terminal does
  it. What was shown on a window by the usual way stays under it for good and would shine
  through once it is made see-through. What the processor drew does so too, and is wiped.

A picture behind the text is one for all panes of a window. The ground of each pane lies
over it and dims it, so that a program with a ground of its own keeps that. It is read and
brought to the size of the window on a thread that ends then, one at a time, while the last
one stays. What is kept are the pixels of the window, four bytes each, and as much again on
the GPU; without a picture nothing of it is there.

Effects are programs for the GPU in the form that Shadertoy and Ghostty have, so that
those which people already share work as they are (`crates/ori-render/src/effect.rs`). They
are given what the panes show; tabs, menus and the status bar are drawn after them. Each is
compiled on a thread that ends then, and one that is wrong is told with its line and left
out. If the GPU fails while there are any, they are off until the settings change.

What moves is where others cost the most: a shader that asks for the time is drawn for ever
elsewhere. Here one that follows the cursor is drawn for a second after that moved, and one
without an end only when something changed, unless `window.effects_move` has it otherwise
(`crates/ori-app/src/effects.rs`). Without effects a window is drawn in one pass, as before.

## Pages, and a row for the status

Hardly any program asks for either, so nothing of them is there before one does.

- `crates/ori-vt/src/terminal/pages.rs` has six pages, as a VT420 has at 24 lines, and the status line that a program writes to. The rest of the core works on one screen, the one that text goes to; what is not written to waits behind one pointer.
- The first page keeps the scrollback and the others have none. Each has its margins. One with nothing on it is dropped when it is left, and a full reset or DECSCL drops them all. There are none beside the alternate screen.
- Five more pages of 50 x 200 cells take 0.8 MB of plain text, and 107 MB at worst.
- What is written to a page that does not show changes nothing that is seen, so no picture is drawn for it.
- The status line is a row of its own and never in the scrollback. It is taken out of the size that the terminal is given, as soon as the bytes that ask for it are read, so that all who read the same bytes agree on the size. A screen of one row keeps it, and then there is no line.
- Without `panes.status_line` no program gets the line, and one that is there goes at once. What a program then writes for it lands on the screen, as on a terminal that never knew the line.
- Whoever takes a terminal over gets the pages and the line as well.

## Pictures

Pictures in the terminal are among the most wanted things there are (wt#448,
alacritty#910). They come by kitty's graphics protocol, by
Sixel and as iTerm2 sends them.

- `ori_vt::graphics` holds the pictures of a screen and where they are shown, and knows
  no protocol. Each protocol has one file that does: `crates/ori-vt/src/terminal/kitty.rs`,
  `crates/ori-vt/src/terminal/sixel.rs` and `crates/ori-vt/src/terminal/inline.rs`. They meet
  in `crates/ori-vt/src/terminal/pictures.rs`, which puts a picture among the text and has it
  give way to what is written there. A picture hangs on the number of its line, so it
  scrolls, leaves and goes with its text.
- What a program sends is never trusted. A picture has at most 10,000 pixels a side and
  4,096 frames, a screen 4,096 places. All screens, pages and the status line together keep
  as much of pictures as `panes.picture_memory` says, 160 MB unless set. When that is full, pictures out of sight go first, then the oldest of
  the screen that shows; a page that does not show never pushes out what does. Data is
  unpacked no further than the size it was announced with.
- A picture whose program gave no id gets the highest that is free, and the search for it goes
  on where the last one ended. Whether one is shown nowhere any more is only asked after a
  placement went.
- A program may name a file or shared memory in place of sending pixels. The core has no
  files, so it asks whoever owns it (`Terminal::read_files`), off the lock like all long
  work, and refuses them if nobody does. `crates/ori-app/src/given.rs` reads for the app.
  Other terminals were made to read, delete or wait for the wrong file
  (rio/GHSA-m926-9wrf-jr8w, rio/GHSA-gpqv-v5wv-3frf), so it opens plain files only, none
  of the system's own places, and deletes only what lies in a folder for temporary files
  and says that it is for this. Every failure is answered alike. Output that was written
  down before and is printed again reads nothing.
- A film moves only while somebody looks. `Terminal::play` is asked before each look at a
  pane, brings the films in view to their frame, and returns when the next one is due. There
  is no thread and no timer of its own: that time joins the others that a window waits for,
  so a film out of sight, one that stands still or one that has ended wakes nobody. What
  comes late is caught up with, and not shown frame by frame.
- A placement either has a row, or is tied to another, or shows in cells of text that stand
  for it (`crates/ori-vt/src/graphics/placeholder.rs`). The last is how multiplexers and
  editors move pictures as text. Rows are read for such cells only while there is such a
  placement, and the character that stands for a picture is never drawn.
- No answer repeats a word a program chose, and none gives pixels back: a picture may be
  private, and nobody can be asked yet whether a program may have it.
- Sixel is decoded as its bytes come, and its text is never kept. The decoder stops after
  about a quarter of a million pixels and the reader lets go of the lock (`Terminal::advance_some`). Such a
  picture belongs to its cells: it grows with them, and what is written or erased there cuts
  it.
- Whatever takes long and needs nothing of the terminal is handed out as `Work`
  (`crates/ori-vt/src/terminal/work.rs`). Whoever feeds the terminal runs it without the
  lock and gives the result back, so the terminal can be drawn meanwhile.
- `crates/ori-vt/src/picture.rs` turns a file into pixels and knows no protocol. JPEG costs
  171 KB of the program and has no unsafe code. GIF and BMP have readers of their own, 26 KB
  together. Of a film each frame is kept as the numbers of its colours, for the part that it changes, and
  is drawn when it is due and seen. One that takes more than the memory for pictures, or is larger than
  any usual display, shows its first frame.
- iTerm2's pictures belong to their cells like Sixel's. They take the room that was asked
  for, and shrink to the columns that are left.
  Downloads are refused.
- `ori_render::image` cuts a picture into parts of at most 2,048 pixels, the least
  every GPU takes, and draws them in three layers: under the backgrounds, under the
  text and over it. The software renderer gives the same pixels.
- Nothing is made for pictures, on either side, before the first one is shown.

## Files from programs

kitty's file transfer (OSC 5113) in both directions, and iTerm2's `File` and `MultipartFile`
where they are not to be shown.

- The core takes the sequences apart and puts the answers together. It opens nothing and
  decides nothing: a plain function gets each piece, with the number of the terminal, on the
  thread that reads the pane and without its lock. A disk that is behind thus holds back that
  one program, and neither the window nor another pane.
- At rest a pane has that number and nothing else for it. What is under way is in one table, and
  a thread is there for as long as one transfer runs.
- What comes is written to a part file in the folder that it goes to, and gets its name when it
  is whole. Folders are opened one within the other by handle, no link is followed at any
  step, and a name is taken only if nobody has it, in the same step that gives it. Links that
  are sent are refused.
- A path that a program names counts for the names in it only. Each part is made plain: no
  separators of either kind, no controls, no names that mean a device on Windows, and at the top
  no hidden file, so that nothing becomes `~/Downloads/.bashrc` by a yes to a picture.
- A stop, a closed pane and a program that is killed take the parts away. A note in the state
  folder says where there are any, and is locked while they are written: the next start clears up
  after an app that died.
- What a program asks for is listed on a thread before the person is asked, and nothing of the
  list goes out before the yes, not even that a path does not exist. Only what was on the list is
  sent, and only if it still is the same file.
- A yes covers the files that the question named. Those named later are asked about once more, and a no
  there leaves the first yes as it was. Where no name is known before the yes, it covers the whole
  transfer, and the question says so.
- What comes gets the mark of the system for files from elsewhere before it gets its name, so that
  Windows and macOS can ask before it is run. Linux has none. Our own program, copied to another machine,
  gets none either, as it would not start there.
- `--transmit-deltas` gets whole files. When a program sends, it is told so and sends plainly.
  When it receives, there is no such word, and it gets a difference that is all new data.
- Every count has a bound: 8 transfers at once, 32,768 files in one, 1,024 paths asked for,
  32 files that are open together, 48 MB held before the answer for programs that do not wait
  for one, and the size of a file if its program said one.

## Scrolling

Text follows the fingers by pixels, the thing most asked for in this field.

- A view of the history is a line and the part of it that is out of view. Only the
  drawing knows of the part: lines keep their quads and are placed further up, and one
  more line than fits is kept for when the first and the last are cut. The end of the
  output is always on whole lines.
- Only what the system sends moves it. Nothing coasts or snaps on our account, so at rest
  no frame is drawn. A notch of a wheel moves whole lines at once.
- Who wants more sets `mouse.motion`: notches then glide, and on Linux text goes on when
  fingers leave the touchpad while they move, as macOS and Windows see to by themselves.
  `crates/ori-app/src/gliding.rs` has the way that is left and no timer: it says when the
  next pixel is due, and the window is drawn then. A key, a click or anything else that moves
  the view ends it there.
- Parts of a notch count as fine steps too, as X11 and Windows tell of touch pads that
  way. Programs that take the wheel get whole notches, added up.

## Finding text

`crates/ori-app/src/find.rs` looks through a terminal and knows nothing of the person;
`crates/ori-app/src/finding.rs` is the bar and the match they are at.

- The scrollback is gone through once, newest lines first, in bites of a millisecond with
  the terminal free in between, so output goes on. A million lines of 60 characters
  take about 60 ms on the workstation, and the nearest match shows after about 10.
- Of a block of 256 lines only the number of matches is kept: 4 bytes, however many there
  are. Places are worked out again for the block they are asked about. Lines not yet in
  the scrollback are looked at again when they changed.
- Marks are made under the same lock as the picture, so they never lie beside their text. A match is checked whenever something changed, and is gone when its text is.
- A line is as long as it was printed, however the width cuts it, up to 1,024 rows:
  a match across that border is not found.
- The regular expressions are those of the `regex` crate, whose time grows only with the
  text, so no pattern hangs the terminal. It has none of the features that would, such as
  references back.
- With the bar open and nothing printed, no frame is drawn.

## The scrollbar

`crates/ori-app/src/scrollbar.rs` works it out and draws it.

- The bar lies in the room between the text and the right edge of the pane, which is there
  whether it shows or not, so no grid changes its size when it comes. It takes hold in
  all of that room, and before the edge of the window and a divider do.
- It is worked out only while it shows. A pane whose bar does not show costs one look a
  picture at whether there is a scrollback, and with the setting `never` not even that.
- Of commands the lines where they began are kept, the newest 10,000, and gone through once
  in bites of a millisecond. Of what was found, a bit for each row stands beside the counts
  of the search. Both are read for each pixel of the bar, so it is never made of more pieces
  than it has pixels.
- What the person does shows at once. What only output changes shows four times a second at
  most, and nothing wakes for it once the output has ended.
- A pull goes by the text as it is at that moment, not as it was drawn, so output cannot
  take the bar out of the hand.

## The person's own cursor

- The core keeps what a program chose apart from the usual cursor, which the app tells it. So
  a program that ends, a reset and a window that takes over a terminal all come back to the
  person's, and a program that asks is told what shows.
- Programs reset the mode for blinking whenever they show the cursor. That alone is no choice. `never` holds whatever they ask.
- The pointer is hidden by a key that goes to a program, and by nothing else. It is back when
  its place changes: some systems tell of movements that were none.

## Buttons in the table of keys

A chord ends in a key or in a button of the mouse, notches of the wheel among them
(`crates/ori-app/src/keys.rs`), so all that a key can depend on holds for both.

- `crates/ori-app/src/menu.rs` asks the table before a press or a notch does what it usually
  does. A program that has the pointer is asked first, unless
  Shift is held, and that Shift is then no part of the binding. A program that asks for Shift gets it,
  but only while it has the pointer.
- Fingers on a pad add up to notches; what is left over counts for the next.
- The menu is the list of the palette with a place of its own, so keys and screen readers
  work it. Its rows are commands of the registry by their names.

## Single panes

`crates/ori-app/src/panecare.rs` has what a person may want of one pane.

- The keyboard follows the pointer if `mouse.focus` says so, and then only when a move
  crosses into another pane as the panes lie now. A layout that changes under a pointer at
  rest, a held button, an open list and a search that is typed leave it where it is.
- The text size of a pane is kept as steps from that of its window, so the keys for the
  window's size change all of them. Each size in use has glyphs of its own on the GPU.
  Panes of tmux have one size, as tmux decides on their columns and rows.

## Commands in the output

Shells mark their prompts (OSC 133), and the marks stay with the rows in the core at any
width. `crates/ori-app/src/marks.rs` reads from them what was typed, what came of it and
how it ended, when somebody asks and not before.

- **Folds**: `crates/ori-render/src/folds.rs` is the one place that goes from rows of a
  view to lines and back, for drawing, pointer, scrolling, search and screen readers.
  Without folds it adds and subtracts. Which outputs are folded is kept with their first
  row in the core, as numbers change with the width; the pane keeps the lines that follow
  from it. A program that writes into a fold opens it, and so does a search.
- **Shells mark their prompts by themselves**: a shell that is known
  and was told nothing else is started so that it reads a few lines from `assets/shell`
  beside its own files (`crates/ori-app/src/shells.rs`). They stand in the folder of the
  sockets, which is this user's alone, and are written only if they are not there. On
  Windows they are part of the command. They change the prompt and nothing else.
- sh, dash, ash, ksh and mksh read the file that `ENV` names when they start for a person. They get
  `assets/shell/ori.sh` by it, which reads the person's own first and gives `ENV` back.
  As login shells they are left as they are. They never say that a
  command begins, only how the last one ended. So what runs in them is not saved, nor told of when
  it ends, and a command that waits for their prompt comes from a file that somebody wrote.
- The bash that comes with macOS is 3.2 and is started as it was asked for, with no prompt marked. The way
  into a newer one, `--posix` with a file in `ENV`, would have it read neither our lines nor the person's own
  files. It is known by the file that is run and not by its name, so `bash` from a `PATH` with a newer
  one in front of it is marked.
- WSL starts whichever shell the person has there, so nothing can be said to it: bash finds our
  lines in its environment, and takes them out of it at its first prompt. Others in WSL are not marked.
  A bash that is marked on Windows also says in which folder it is, as the system cannot tell.
- When a command ends, the core puts the reports of mouse, focus and keys and the cursor
  back to how the shell had them when it began. Nothing has to guess whether a
  program died.
- When the width changes, the prompt that is being typed at is cut and not rewrapped, as
  far as its shell draws it again. The shell goes up by the rows it drew, and would
  leave a piece at each step otherwise.
- A click in the line being typed becomes as many arrow keys as there are characters in
  between, and only where letters were typed. A shell may say that it can go into other
  lines too, or that it wants to be told of the click. Keys that it names for that are not
  sent: any file that is printed could name some, and a click would type them.
- `crates/ori-vt/src/terminal/osc/marks.rs` has what a shell says of itself. One that gives
  itself a name is told from those that it runs, so the end of a command in an inner shell
  is not taken for the end of the one outside. Our own lines name the shell by its process.
- The line that a shell says it runs is what notifications and plugins call the command.
  What stands ready again after a start is only what stood on the screen, where the person
  could read it.
- `crates/ori-vt/src/terminal/osc/contexts.rs` keeps what a program says it runs in, by
  systemd's OSC 3008: 64 at most, and the outermost stay. They are in the state of a pane and allow nothing. A
  reset does not end them, so that nothing can hide where it runs; the end of the program
  does.
- The time a command took is counted from its start to its end. A shell that tells of an
  end at every prompt has not run anything then, and nobody is told.

## Shells that are installed

`crates/ori-app/src/installed.rs` lists them with the person's profiles.

- Nothing is looked for before somebody asks, and nothing is written down or remembered: what
  was removed is gone and what was left out stays out. A thread lives while it looks,
  as a disk or a program may be slow, and there is one at most.
- `crates/ori-app/src/system/unix/shells.rs` reads `/etc/shells` and looks for a few that people
  install without it. `crates/ori-app/src/system/windows/shells.rs` reads the registry and the disk. Neither starts a shell or
  `wsl.exe` for it, which may hang. Only podman is run, and only where toolbox or
  distrobox is there; its containers join the open list.
- A program is started by the whole path where it was found, and only folders with a whole path are looked
  in. A relative one would mean whatever folder the app is in.
- A profile that runs the same stands for what was found. Names from outside are shown without
  what does not show, and go on as one argument each, never through a shell.
- A folder that a program inside WSL tells of may be any text. It goes to `wsl.exe` as the one word
  after `--cd`, only if it is a whole path without quotes or breaks, and else the home there is
  taken.
- A split runs the shell that was chosen for the pane beside it, a new tab the usual one.
- Closing asks nothing only if the shell inside marked its prompt and waits at it. That
  `wsl.exe` or a container runs says nothing of what runs in it.
- What comes back after a start is a file that others may have changed: a chosen shell is started only if it
  is found again at that moment, and else stands at the prompt and never runs by itself.
- It is part of the app and no plugin, as the button must work without plugins.

## Selecting by keys

- The keys are a mode like those that people write (`crates/ori-app/src/modes.rs`), which
  is there from the start; `crates/ori-app/src/selecting.rs` has its keys and what the
  commands behind them do, and `crates/ori-app/src/steps.rs` where each step leads, from
  the grid alone. While there is a caret the view stays where it is, whatever is printed.
- **Letters**: `crates/ori-app/src/picking.rs` reads the lines on show once, when asked,
  and nothing beyond them. The same text has the same letters, the last on show the
  shortest. The renderer writes them over the cells, so nothing moves.

## Links

`crates/ori-app/src/links.rs` reads what is under the pointer, and
`crates/ori-app/src/opening.rs` goes there.

- What a program marked is looked up in the cell under the pointer, which costs next to
  nothing. Text is read only while the key is held, for the one line there. Whether a
  file is there is asked on a thread that ends with the answer, as a disk may hang.
- A program can mark all that it ever printed as one link, and it is looked up whenever the pointer moves.
  So it is followed 1024 rows up and down and no further.
- What is printed decides where a link leads, so nothing here can start a program.
  Addresses open only if their kind is allowed; folders go to the file manager and text
  to the editor, which is told by its content and not by its name; any other file is
  only shown in its folder. Everything is a word of its own and no shell sees it.
- A link is gone as soon as its lines change or the view moves, so a click never goes to
  what was there before.
- What a program marked counts before what the text says.

## The scrollback in an editor

`crates/ori-app/src/scrolledit.rs` writes what a pane holds to a file and opens it in the
editor that links open files with.

- There may be passwords in it. The file is for this user alone (0600), in folders that are
  as well (0700), where the system keeps what ends with the session: `XDG_RUNTIME_DIR`,
  which is in memory. Without that it is the folder for temporary files, and on Windows
  `LOCALAPPDATA`, which does not go to other machines. An editor may still keep copies in
  places of its own.
- Each file has a folder to itself, and all of it goes: what the editor put beside it goes
  too. It goes with the pane of the editor, or when an editor with a window of its own says
  that the file is closed, which those that are known are told to wait for. An editor
  that is not known, and ends within two seconds, may have handed the file over to a window:
  then it stays until the app ends, as it does for one that cannot be told to wait.
- After a crash the next start takes away what was left, but for files that an editor which
  outlived the crash still has open. Each app holds a lock, by which others know that it lives.
- The text is read by a thread, 512 rows at a time with the terminal free in between. What
  is printed after it began is left out. If the width changes meanwhile it begins again.

## The window on a Mac

`crates/ori-app/src/system/mac/frame.rs` has all that the window library lacks there.

- The window is titled, with a clear title bar over our whole area. Without a title the
  library changes the window's style for a moment whenever it is asked for its state,
  which moved the window and ended every drag.
- An empty toolbar makes the title bar as tall as ours. It would also take every press
  on the bar, so those go to our view directly, except on the buttons and the edge.
- The system moves a window by its title bar before the app hears of the press. Our tabs
  lie there, so our view claims the whole title bar through
  `_opaqueRectForWindowMoveWhenInTitlebar`. Apple documents this nowhere; Chromium relies
  on it too. At the start we ask whether the system's views still know the name. If they do
  not, the window is made unmovable: tabs and moving by the bar keep working, but the system
  no longer tiles the window. If Apple keeps the name and stops heeding it, we cannot
  notice, and dragging a tab moves the window. So that is tried on each new macOS.
- To move a window by our bar the system is given the press that began it, which each
  window keeps until the button is let go. The window library gives it the latest movement,
  with which the window follows only for a part of the way, or not at all.
- In full screen the system puts its title bar into a window of its own. What that shows
  is hidden, and standard buttons from the system stand in our bar instead.
- How far the menu bar is out is read from `revealAmount`, which is not public; browsers
  read it too. Without it our bar stays and the menu bar covers
  it. Nothing is watched outside full screen.
- A new size is drawn before the system shows it, so that its animation begins with the
  final layout.

## Option, AltGr and keys that nobody else reads

- `Pressed` in `crates/ori-app/src/keys.rs` knows which modifiers went into the text that a
  key typed. Our own shortcuts go by all that are held; the program is told only of the rest,
  so `@` typed with Option is `@` and no Alt+@, in every encoding. This departs from kitty,
  which tells programs that ask for all keys of Alt beside the sign, and people take it for a
  fault there.
- `input.option` is `layout` unless set: both keys are Alt if the layout is for English and
  types all of ASCII without Option, and neither is elsewhere. The layout itself is asked, once for each
  that is chosen, so there is no list of names but for those that exist for their accents.
- The window library settles Option for a whole window, and too late for keys that begin an
  accent. `crates/ori-app/src/system/mac/keys.rs` sees each key before the window does and settles
  it for that key: by the setting, as Alt if the key is one of our shortcuts, and as the
  layout has it while an input method composes, which else loses a syllable. Nothing is done
  for a key without Option.
- A Korean input method ends a syllable with the key that follows it and hands over the syllable and then that
  key's sign. The window library drops the sign ([Ghostty 13750](https://github.com/ghostty-org/ghostty/issues/13750)),
  and for a space tells of the key as well as of the text ([Alacritty 8079](https://github.com/alacritty/alacritty/issues/8079)).
  `crates/ori-app/src/system/mac/composing.rs` listens to what the library's view is given, so that `crates/ori-app/src/typing.rs`
  types what was dropped before anything newer and leaves out what comes twice. With Option as Alt such a key is
  still Alt with what the layout has for it. Nothing runs for this but at a key or text. The first syllable after a
  program starts falls apart ([Ghostty 13235](https://github.com/ghostty-org/ghostty/issues/13235)), and that stays.
- On Windows, a real Ctrl+Alt is a chord without a sign, though the system makes one of it, unless
  `input.ctrl_alt_is_altgr` is on. AltGr is not affected.
  A key without such a sign comes without any name then, and counts by what it gives alone.
- **Secure keyboard entry** (`crates/ori-app/src/secret.rs`) is one state for the whole desktop and
  stops the person's own tools, so it is one value that gives it back when it goes. After
  everything that happens, which is when the app is awake anyway, it is asked whether a window of ours
  has the keyboard and the program in its pane reads a line without showing it. That is one look at the
  terminal's modes, some 1,150 instructions on Linux. No path has to remember to let go: another tab,
  a closed window, a program that died and a lost focus all give the same answer. A program may
  turn its echo on again without a word, so a key that can end a line has one more look follow it after 100 ms,
  and only while it is held. The tab says `secure` meanwhile.
  What is typed on another machine, once logged in there, cannot be told from here. While it is
  held the system leaves programs that `open` starts behind our window, which is one more reason
  why `always` is not the default.

## Other terminals, other lines

How older protocols fit in. None of this is
built yet.

- **The normal mode comes first and pays nothing.** A pane reads bytes with the parser of
  today, unless the person chose an emulation for it, by profile or command. Output never
  chooses one. That is one choice for each read, not for each byte. Only ReGIS and the
  Tektronix 4014 begin in the normal mode, as the specification has it.
- **An emulation is a table.** Codes, how numbers are written, keys, answers and habits at
  the edges are data in `assets`, and one table can extend another: about four in five of
  some two hundred terminals need no code of their own. A table is checked when it is
  read, for codes that hide each other and operations that do not exist.
- **What tables cannot say is one part each**: fields and sending a screen (IBM 3270 and
  its like), one surface of dots with pens and a palette (ReGIS, Tektronix, RIPscrip), a
  page of mosaics (videotex). Drawing is done in the core, since these protocols read
  back, fill and combine the dots that are there, and is shown as a picture.
- **A pane's bytes come from a line**: a program, a TCP address, a serial port, a
  recording. Telnet and its like are codecs without files or clock between the line and
  the core. SSH stays the system's own program, with the person's keys and settings.
- **A transfer takes the line over** once the person agreed, and gives it back. Nothing is
  sent before that: a file that is merely shown can hold the start of one, and in another
  terminal the answer ran in the shell (CVE-2026-45036).
- **What waits or draws has a limit**: nested macros, fills, loops, pauses, loaded signs.
- **Sent by the terminal is only what the person sent.** Texts on keys, a screen sent
  back and answers a program loads are refused, or off until the person allows them.

Few ask for the old terminals and many for ZMODEM, and the order follows that: the normal mode in full, then lines and
transfers, then the emulations.

## Screen readers and the like

`crates/ori-app/src/access.rs` tells of the whole window through AccessKit: tabs, buttons, panes with
their text and caret, and what is open over them. There is no switch; it starts
when a reader asks.

- On Windows and macOS the system asks the window, which costs nothing until then. On
  Linux one sleeping thread (`crates/ori-app/src/system/linux/bus.rs`) hears from the desktop whether a reader is on,
  and only then is the library for it started. Started always, it cost three threads,
  two wake-ups a second and 3 MB.
- Systems find out what is new by comparing the whole text before and after. So a
  pane's text only grows at its end while a program prints, and is cut at its start in
  a step of its own; otherwise every line of output would be read as a whole new
  screen. It holds the screen and at most some 200 lines before it, a full-screen
  program's only the screen, and lines end with their text or at the cursor.
- Changes are told at most ten times a second, text and caret together. Of the lines
  only those are made and sent whose stamp in the grid is another than when they were told
  last, and the one with the caret. A line has its place below the first there ever was, and
  the pane says how far all of them have moved, so scrolling changes the pane and no line.
  Whoever begins to listen is told all of it: that is noted while the system still holds
  what it knows of the window, as a line left out that it has not got would end the app.
- What is told is made with each picture. A window that is hidden, minimized or covered may draw none, and
  a reader still has to hear what changes in it. So with a reader there, what has not been drawn after a
  tenth of a second is told without a picture. Without a reader there is no timer for this.
- What the bars warn of is read out when it changes: a problem with the settings, that
  programs outside drive the app, that several panes are typed into together, and keys
  that mean something else for now. A button beside it says only what a click does.
- Text put in by dictation is pasted, so a line break in it runs nothing.

## Threads

Each pane has a reader thread that parses into its own locked terminal. The main
thread owns windows and the GPU and draws only when something changed. Each
plugin has a thread of its own, and what it asks for is done on the main one.

A pane that closes lets go of its terminal at once, whatever its threads are at. On
Unix the system then hangs up on the programs there, so none is left behind reading
for ever, and no signal goes to a process number that somebody else may have by now.
A program that asked to outlive its terminal does.

A fault in one place must not end the others' work, since losing a session is what
people fear most:

- A driver that reports an error or loses its device ends nothing. The processor takes
  over with the same picture, and the driver is started again unless it fails twice
  within a minute. Others crashed or went blank when a monitor or driver changed
  (wt#3303, rio#1448, kitty#8983).
- A program that fails before anyone typed to it stays on the screen with its exit
  code until Enter, so what it said can be read (wt#2563). One that was typed to
  closes, whatever its code: people who had pressed Ctrl+C and then Ctrl+D were
  annoyed by panes that stayed, and WezTerm took that default back (wezterm#1004,
  wezterm#1889).

What a program prints may be made to do harm, so nothing it asks for is without a
bound:

- The reader lets go of the grid after 4 KB, and after as little as 64 bytes when the
  last piece took over a millisecond. The worst sequences known held every window for
  a quarter of a second; now a picture of one comes within about 60 ms.
- A change of width wraps only what is on show at once, and every line that still fits
  stays packed. The scrollback behind that is done by a thread that lives only for it,
  128 rows at a time, so a program that prints goes on meanwhile. A line without end,
  such as base64 makes, is cut for that where one of its new rows ends. All 10,000 lines at
  once held it for 20 to 120 ms at every new size. Slow resizing has been open at
  Alacritty since 2017 (alacritty#969).
- Scrollback has a budget in bytes beside its lines: a long link in every cell once
  took 610 MB for 375 lines, and now 77 MB at most at 200 columns.
- At its limit of lines the newest row of the scrollback is written into the oldest one's storage, and only the place
  where they begin moves on. Whoever adds or takes rows has them put in order first, which moves no more rows than
  were written over since.
- Events that nobody took, and answers that a program does not read, are dropped
  beyond a bound; what the person typed never is. Events hold at most 16 MB: each kind says
  what it weighs, with every name it carries, and a new kind does not build before it does.
- The clipboard is read on a thread of its own, since the program that has it may hang.
  A paste waits a second at most. Each system has its own code for it, with the same
  few words for data of every kind (`crates/ori-app/src/system/linux/board.rs`). Under X11 a thread serves what was
  copied, from the first copy on; it waits and wakes only for those who ask.
- Who may have the clipboard is decided in one place without the system
  (`crates/ori-app/src/clipboard/reading.rs`). Anything printed can ask, so the person answers first, and an
  answer names the request it was given to: another may have taken its place meanwhile.
- Files that programs send or ask for wait for the person's yes, which names the request it is
  for (`crates/ori-app/src/transfer/rules.rs`). A password that a program brings along changes nothing.
  See [Files from programs](#files-from-programs).
- A directory that was only printed is never looked at until a pane opens there, and
  on Windows it counts only on a drive: looking at a network path signs in to its
  server.

## Speed

The aim is to beat Alacritty, Foot, Kitty, Ghostty, Warp and WezTerm in
throughput, latency and launch time, so speed is a design constraint and is
measured from the start.

- A frame paints each pixel once before the letters go on. People run tools that redraw the
  whole window all day and ask for less waste, and most
  laptops' GPUs share their memory with the processor. The window's own colour goes only
  around the panes, a pane's ground only where its cells leave it to be seen, and large
  plain areas are written without the blender (`runs` in `crates/ori-render/src/gpu.rs`). A
  frame of 100x50 plain cells reads and writes 7.5 MB so, where it was 21, and one of
  coloured cells 9, where it was 30.
- Parsing a run of text costs one scan and one row write, not a call per cell.
- Scrolling reuses row storage and moves no cells.
- Where more plain lines come at once than there are rows that scroll, those that would have left before anybody could
  look go straight into the scrollback, or nowhere in a region and on the alternate screen that keep none (`pass_lines` in
  `crates/ori-vt/src/terminal/edit.rs`). Everything else is printed as usual, and what is there afterwards is the same.
  A flood of short lines costs 62 % fewer instructions so, one above a last line that stays 74 %, and one on the
  alternate screen 87 %.
- The renderer copies out only changed rows, under a short lock, and never holds
  the lock while it talks to the GPU.
- The shell starts as soon as the window has a size, and the first frame waits for
  neither plugins nor a font scan: both have caches or load behind it.
- After each turn of the main loop the app asks whether anything may look different from before, and goes through the
  panes only then. With 20 tabs a key costs as much as with three. Choosing a tab or a pane arranges and draws its own
  window and no other; whatever can change more than that still arranges all of them.
- The bars and what is open over the panes are painted apart. Each remembers the glyphs it was painted with, and is
  painted again only when something in it is new or those glyphs are gone. A new title below an open list costs the bars
  alone, and a step in the list costs the list alone. Opening and closing touches both, as the bars look otherwise
  beneath something open, and so does a pointer that leaves something still lit below it.
- Whatever needs a window to be looked at again later says so to one shared deadline, which keeps the soonest
  (`pace::sooner`).
- What a window shows is put together in `crates/ori-app/src/picture.rs`, which asks no system for anything. `Window` lends
  it what it needs, to the bars, the panes and what is open over them only what each uses, and takes back when to look
  again and what lies under the pointer now. So the order of the layers, dimming, flashing, blinking and deadlines are
  tested without a window.
- From the ground up a picture is: what no pane covers, the picture behind the panes, the panes with their flash and
  scrollbar, the lines between them, each floating pane with its own, the bars, the picture of a tab, and what is open
  over the panes. Effects go by where the panes end (`Picture::paned`).
- A scrolled view paints only the rows on show. Where it is scrolled to comes from the heights of its rows, for which no
  text is shaped. The areas of all rows are still given, as screen readers and the pointer go by them. A letter typed into
  the search of the settings and taken back costs 10.4 million instructions instead of 14.2.
- What buttons a window has is asked of the system only when the bars are painted.
- The sheets of letters stop at 2048 a side, 4 MB for plain letters and 17 MB for coloured ones, with a copy of the
  same size in the program's memory. A full sheet is emptied and starts small again. Only when what
  is on show does not fit does it grow further. Without the limit, a program that prints all of Unicode left
  268 MB behind on the GPU, and people see memory that is not returned as a leak.

### Cost of being open

Users judge a terminal by what it costs while it does nothing, and by how soon a
new window can be typed in.

- Nothing is drawn unless something changed. A cursor stops blinking 15 seconds
  after the last input, the time kitty and Windows Terminal use; then no timer
  is left. Only where somebody chose that it always blinks does it go on, two
  pictures a second while the window has the keyboard, as a rest looks like a
  fault to them. Program output wakes the main thread once however much arrives.
- A window has at most one picture for each that its screen shows, as people ask to follow the screen and warn of the
  power that more takes. Wayland asks for each picture itself, and on a Mac the
  system holds them back; under X11 and Windows `pace::Pictures` says when the next may go out, by the screen's own
  rate, asked once a second at the most. The first after a pause goes out at once. So do the next two after a key, one
  for the cursor and one for what the program answers, and any at a new size. Beside a program that never stops
  printing those two are gone before the answer is there, so for one period after a key the next may follow after a
  24th of it. `seq 1 2000000` drawn by the processor brings some 45 pictures instead of 1080, for 970 million
  instructions of the main thread instead of 3130. A key beside such a flood is seen after 3.0 ms instead of 2.5, and 99
  of 100 after 11.0 instead of 11.6; at rest nothing changes. That half millisecond is the price of sleeping, not of
  the wait: without the limit the main thread never sleeps beside a flood, and a key need not wake it. Spinning while a
  picture waits brought it back, and a whole core kept busy for that is no trade.
- A window that lies wholly under others is not drawn after its first picture, unless a screen reader listens or text
  is being composed in it, as the input method's list goes where the last picture had the cursor. Its titles and bells
  are heard as before, and it is drawn when it comes into view. Where things are is found out only by laying out. So
  that is done, without a picture, before any call from outside or from a plugin is answered, and when the window comes
  into view, before a click or a dropped file can meet it. For a call to a covered window with something new that is
  0.15 to 0.18 million instructions of the main thread, and 0.02 with nothing new.
- The first frames are drawn by the processor (`ori_render::software`), from the
  same quads and to the same pixels, and with the first one done the graphics driver
  starts on a thread of its own that then ends. Not before it: the system's loader holds
  a lock while it opens a driver, and a picture that needs that waits. A window shows after 15 ms on the test laptop, against
  52 ms when it waited for the driver, 26 ms for foot and 80 ms for Alacritty. A
  machine without a usable GPU goes on this way. So does one whose only driver draws on the processor itself, such as
  Mesa's lavapipe: people find those costly, and ours does the same picture with a
  fraction of the work. A changed line cost 38.5 million instructions with lavapipe and 0.45 with ours, and the app took
  92 MB and 73 threads instead of 18 MB and 5. Shaders and see-through windows need a driver, however slow it is. So
  such a one is started when the first of them is turned on, and let go of with the last. What a driver loads does not
  all go again: after one was looked at or let go of the app holds 59 to 70 MB. So where the first interface has such a
  driver and Linux knows of no hardware that draws, the second is not asked, and it is 25 MB.
- Where the processor goes on drawing, only the lines that changed are drawn, and lines that scrolled are moved
  (`Past` in `crates/ori-render/src/software.rs`). Each band of rows as tall as a line of text has one number for
  all that it is made of. The numbers of the last three pictures are kept, because desktops hand out two or three
  buffers in turn; a buffer that is older than those is drawn whole. A key then costs 0.23 million instructions
  instead of 0.51, and a line that scrolls a full window of 1920 x 1200 costs 0.70 instead of 1.48. The numbers
  take less than 3 kB at 4K. The finished picture is still handed to the desktop whole.
- The shell starts before either, so it gets ready beside them.
- On Linux only the Vulkan driver of the GPU that shows the boot screen is
  loaded, unless the person's environment names another. Loading all thirteen
  installed ones cost about 100 ms and 35 MB on the test machine, and asking each
  for its GPUs wakes the second one of a laptop. Programs in the terminal do not
  inherit the choice.
- Shaped words are kept in two generations with a bound in bytes, 2 MB in all: 40,000 lines of
  base64 leave at most 4.4 MB, everything counted. What stands in for missing signs is bounded the
  same way, at 256 kB a generation.
- The GPU's memory is taken in blocks of 4 MB: 18.6 MB held for a window of 60 x 200 cells, 41.8 MB
  at 4K.
- A sign that no set font has is looked for on a thread of its own, which ends when nothing is left
  to look for. Its cell stays empty until then. What was found is kept in a file of about 1 kB,
  which holds only as long as the font folders are unchanged.
- Where no font is set, the app has those of the system: its interface font for
  tabs, menus and settings, its fixed-width one for panes. People ask for this. The first window takes what the
  desktop's own files name, without opening a font to find it. After its picture all fonts are
  looked through once. On Linux a short-lived process of the
  same program does that (`crates/ori-app/src/fonts/own/apart.rs`), so that fontconfig and what it loads do not stay
  in the terminal's memory. If its answer is not good, a thread of the app looks itself. Font files are mapped, not
  copied: one that a package replaces by a rename stays as it was until the next start, but one that is cut short in
  place ends the app when a lost part is read. A file of about 1 kB remembers the result until a font folder, a rule of
  fontconfig or the desktop's choice changes. It also keeps
  the weights the files were picked for, and a font named in the settings has such a file too (`chosen-fonts`), so that only a
  new name is looked up before the first picture. On Windows
  and macOS these fonts are files in fixed places, so nothing is searched there
  unless one is missing. A later start costs no more that can be measured; in our
  own code it is about 1 million instructions. IBM Plex Mono stays as the last
  resort and as a choice.
- Bold and italic text can each have a list of families of its own, and italic text can be shown upright; by default
  the main family's own styles are used. Some people ask for each. A family that is named is used at the weight that is set, even if that is
  no heavier than the rest, since a font passed over for not being bold surprised those who had named it. Text that is
  both takes the list for italics, then the one for bold, slanted. A family that is not installed leaves the text to
  the next one, and at last to the main family. The files found are remembered in `chosen-fonts` with those of the
  other fonts, so that a later start looks up no name. At the defaults nothing is loaded for it, and drawing costs the
  same within 0.1 %.
- Ranges of characters can be given a font of their own (`text.ranges`), which counts even where the main font has
  them, as people change icons, emoji and Chinese characters so. Where entries
  overlap, the narrowest wins. How many columns a character takes never follows from this, since programs count on it.
  The fonts are looked for on the thread that looks for missing signs, and remembered with those; until one is found
  the text is drawn as usual. A family that is not installed is told once, as a problem of the settings with its line,
  and leaves its characters as they were. Without an entry nothing is loaded, and drawing costs the same.
- Bold text keeps its color by default. `colors.bold` turns the first eight colors into their bright ones, and only
  those: a color by a higher number or by its parts was meant as it is. Text
  without a color is the case such a switch forgets, so `colors.bold_text` gives it one of its own, which a program
  may change for its pane.
- The room between letters is a share of what the font gives (`text.letter_spacing`), since a share holds for every
  font and size and a number of pixels does not. Letters keep their size and stand
  in the middle of their columns, also where those are narrower than the letter; only what is wider than the font's own
  room is made smaller. Boxes and blocks fill the cell as always, and clicks go by the same width. Above 1 signs are not
  joined: many fonts build a joined sign from one piece for each column, and the pieces come apart. Arabic is joined by
  other features and stays whole. At the default this adds nothing to what drawing costs.
- Where the first cell of a pane is, only `Site::corner` says. With `text.centered` it goes by the grid there is room
  for and not by one that was given, so that text does not move when another grid is given. It is reckoned when asked for and keeps nothing.
- On a Mac the library that shows what the processor drew leaves its layer in the window for good. `system::taken_over`
  takes it away once the GPU's second picture is there: it would hide the desktop behind a see-through window and keep a
  picture of the window in memory.
- On a Mac an app that draws with Metal costs some 60 MB before it shows anything, and another 42 MB from the first
  copy its GPU makes, however small. Where both share one memory none is needed: `gpu::Direct` lets the processor write
  letters and pictures into their textures (`crates/ori-app/src/system/mac/shared.rs`), and each frame's quads go in a
  new buffer, since the GPU may still read the last one. A window of 800 x 500 takes 90 MB instead of 134, at the same
  speed. wgpu makes one such copy itself when it starts, so `libraries/wgpu-core` is the published source with that
  place changed; `Cargo.toml` names it.
- `libraries/winit` is the published source with one change under X11: libX11 waits for an input method without a limit,
  and one that ended at the wrong moment stopped the app for good. So the app starts with what is built into libX11, a
  thread with an X connection of its own asks an input method whether it answers before it is opened, and a call to one
  takes a second at the most. Without `XMODIFIERS` there is neither the thread nor
  the connection. A new window there is raised by request only where no window manager runs, and asks for a level only if
  it wants one of its own; it carries the time of the last press or of the start. Some desktops come without
  libxkbcommon-x11, and winit ends at the start there. So the app makes the keymap from the names of the layout then,
  which the X server keeps, and says so once. What else is changed is listed in `libraries/winit/README.md`.
- macOS keeps large pieces of memory that were given back for the next time they are asked for. So there pieces of 1 MB
  and more come from the system one by one and go back to it at once (`crates/ori-app/src/system/mac/large.rs`).
- The thickness of underlines is a factor on what the font says (`text.underline_thickness`), and reaches underlines and
  links only: one number for these, for the lines between panes and for drawn boxes is what people object to elsewhere. The line grows downwards and stops at the bottom of its row, so it never moves up
  into the letters. Double and curly lines keep their gap and their wave, so they stop earlier. With the built-in font at
  15 px there are 3 pixels below the letters: a single line gets 3 of them at the most, a double one stays at 1, 1 and 1.
- A pane without the focus can go towards its own ground (`panes.fade`), which is reckoned into its quads after they are
  listed, and only if it is set. It stops where the scheme's own text would have less
  than 3:1 against the scheme's ground, or less than `colors.contrast` if that is more. Only that pair is reckoned with:
  coloured text, and programs with a ground of their own, can end lower.
- A hidden pane can give back its picture (`Screen::rest`), 178 to 957 kB by size and colours; coming
  back costs one new page, 4.5 million instructions at 50 x 100 cells.
- Lines that leave the screen are packed: a byte for each ASCII character and a
  style for each run of cells that share one. 10,000 full lines of 200 columns
  take 4 MB instead of 32, and all of it goes back when it is cleared
  (`crates/ori-vt/tests/memory.rs` holds both). A line where every cell has a
  colour of its own takes a third more than unpacked.
- A tab with 10,000 lines costs about 2 MB, and closing it gives them back: 60
  opened and closed leave 2 MB. That takes fixed limits in glibc's allocator,
  whose own rise until it keeps everything.
- A tab out of sight wakes the main thread once when it has news, and then only
  for a title, a bell or the like, however much it prints.
- A laptop's second GPU is left asleep. Mesa's Vulkan drivers open every GPU to
  see whether it is theirs, and waking one took 2 to 3 seconds of the first launch.
  So with Mesa and a second GPU, OpenGL goes first, for about 37 MB more memory: 70 MB
  instead of 33 on a laptop with Intel and NVIDIA;
  everywhere else it is started only where the system's own interface fails.
  `ORI_TERM_GRAPHICS` names the one to try first, `vulkan` or `opengl`. With `software` in it, alone or after a comma,
  a driver that draws on the processor is used like any other, for trials of the GPU's way on machines without one.
