# Security

## Vulnerability reporting

Report a vulnerability through GitHub's private form below, not in a public issue. Only the maintainers of ori-term can read the report. It helps to include the version from `ori-term --version`, the operating system, and what a program must print or do.

[Private vulnerability report form](https://github.com/upstat-io/ori-term/security/advisories/new)

## Security rules

Everything a program prints is untrusted: it may be a remote host, a log file or
a file name. These rules come from the security holes other terminals had, from
xterm in 1999 to kitty, Ghostty and Warp in 2026: advisories, CVE entries and
fixes in their history, each compared with this code. A rule marked *tested* has a
test that fails if it is broken; the others bind the feature they speak of when it
is built.

| Rule | Learned from |
| --- | --- |
| Replies carry no text a program chose. *tested* | CVE-2026-54057, CVE-2024-56803 |
| Titles, paths, links and notifications lose their controls, C1 included, and have a length limit. *tested* | GHSA-3677-jx9p-6r6w, GHSA-2r63-vmw6-3m3c |
| What a sequence asks for never becomes typing, not even in an error message or through keys, macros or menus it redefines. *tested* | CVE-2003-0063, CVE-2008-2383, CVE-2020-35605, CVE-2022-45063 |
| A directory or file that output names is believed only on this machine. Windows would sign in to any other and hand over the password's hash. *tested* | CVE-2024-45301 |
| Whatever waits, is kept or is counted has a limit: strings, answers, events, links, saved colours, marks on a letter, the scrollback in bytes. *tested* | CVE-2012-2738, CVE-2021-27135, CVE-2021-28848 |
| Output cannot keep the windows from answering, however much of it comes. *tested* | mintty and Windows Terminal, which hung on titles |
| Clipboard reads need the user's consent, and the names in replies are checked. *names tested* | CVE-2026-48725 |
| A program may read only what fell on it, and only until it is done or something else comes. Links are given as links, and what is no file, folder or link is not opened. *tested* | kitty's OSC 72 |
| The names of dropped files are quoted, and one with a line break or other controls in it is written with codes, so that no part of a name runs. *tested* | wezterm#6798 |
| Pasted and dropped text loses controls, including the end-of-paste marker; carriage returns count as line breaks for the warning. *tested* | CVE-2026-26982, GHSA-4hwh-wx3w-3fqg, GHSA-v8cw-fg4j-jcc4 |
| A question shows what will really happen, controls included, and hides text typed where the program hides its input. | GHSA-mxqx-236q-wrv7, GHSA-4hwh-wx3w-3fqg |
| Nothing on the screen is looked up on the network by itself. | CVE-2015-9231 |
| Links open only for allowed schemes, passed as one argument and never through a shell. The address shown is the address opened. | CVE-2026-54699, GHSA-cw69-wm67-5pv8, GHSA-gq4q-677j-pw73 |
| No escape sequence starts a program, edits a file or changes the configuration. | CVE-2026-42851, GHSA-2c4w-h24w-q7gg |
| Paths, branch names and host names reach commands as arguments, never as shell text. | CVE-2026-48719, CVE-2026-48732 |
| File transfer needs consent each time, stays inside its directory with either kind of slash, and refuses symlinks at every step of the path. *folder and links tested* | CVE-2026-54055, CVE-2026-72903, GHSA-2cmm-wgmm-8jjr |
| Image sizes, offsets and frames use checked arithmetic, and memory has a quota per pane. The data is trusted no more than its header. A file that a program names is opened only if it is a plain one outside of the system's own places, is deleted only in a folder for temporary files with the mark in its path, and every failure is answered alike. *tested* | CVE-2026-33642, CVE-2026-33633, GHSA-mhff-mv4q-fp63, GHSA-gpqv-v5wv-3frf |
| The control API is off unless asked for. Its socket lies in a directory only its user can enter, and one that others can enter is refused by whoever listens and by whoever calls. On Windows it is a pipe that only the same person's programs can open, none of them with fewer rights than the app, and none from another machine; the name is never shared, and a caller makes sure whose program listens before it says anything. What ssh asks and the answer go the same way. A token would add nothing, since whoever can open the socket could read it. *tested* | GHSA-wpff-qjx2-fw8r, GHSA-qw6v-xf9p-8349 |
| The daemon that owns the programs listens in a directory only its user can enter, and refuses one that others can. On Linux it also asks the system whose process called, and on Windows it has such a pipe as well. What it hands over is a terminal, never a command to run by itself. *tested* | GHSA-wpff-qjx2-fw8r |
| Another machine whose shells are shown is trusted no more than what a program prints: its messages are bounded, one that sends more than it was allowed to is cut off, its words are cleaned, and no path it names is opened here. Its name reaches ssh as one argument that cannot be an option. A password goes from the window to ssh and nowhere else. *tested* | CVE-2026-48732 |
| Shell marks may describe commands but never decide what is run or trusted. | CVE-2026-54686 |
| Saved sessions, layouts and settings are data, never run as commands, and their names are no paths. | GHSA-3677-jx9p-6r6w, CVE-2026-138334 |
| Child processes inherit no file descriptors but their terminal, and files we write are private. *pictures of a window tested* | GHSA-98wc-794w-gjx3, GHSA-hfg5-8q2c-crhc |
| Zero, tiny and huge sizes are clamped where they enter. *tested for the grid* | GHSA-hp9c-qp4q-cpw3, GHSA-hcr9-7hcr-mjm8, CVE-2017-7483 |
| Updates come over an encrypted connection and are signed. Libraries and helpers are loaded from the app's own folder or the system's, never from the current one. | CVE-2026-11879, CVE-2026-25866 |
| A process of ours never has more rights than the person, and on a Mac no other program can run code in our name. | CVE-2017-5618, CVE-2025-22136, GHSA-q9fg-cpmh-c78x |
| A plugin has no files, programs or loader within reach. Typing, reading screens, the clipboard and starting programs each need a right the person gave, and only the person loads plugins. What it runs has a budget. *tested* | CVE-2026-42851, and scripts that escaped the other Lua engines we tried |
