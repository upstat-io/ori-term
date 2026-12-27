# This copy

winit 0.30.13 as it was published, with four changes: under X11 the app never waits for an input
method without a limit, what composes characters is not read before the window is there, under X11 a
new window gets the keyboard if the person asked for it, and X11 works without libxkbcommon-x11. The
folders `examples` and `tests` are left out, and so are their entries in `Cargo.toml`. Everything
from the next heading on is winit's own README, and its licence is in `LICENSE`.

libX11 opens an input method and talks to it by asking and then waiting for the answer, without
a limit. winit does that before the first window is there, and again whenever an input method
announces itself. One that ends or stands still in between, as ibus does for a moment while it
starts, stops the app for good: no window, or one that takes no keys.

What is different here, all of it in `src/platform_impl/linux/x11`:

- First only what is built into libX11 is opened, for dead keys and the Compose key. As it reads a
  whole Compose file too, that waits until the first picture is there and nothing else is to be
  done, or until the first key, which it then composes. Where another program has answered by then,
  it is not opened at all. What a window asks of the input method before is kept for it.
- `ime/watch.rs` has a thread with an X connection of its own, on which nothing of Xlib is used.
  It asks an input method whether it answers, and only one that does is opened, once a window has
  the keyboard.
- A call to an open input method has a limit of a second. When that is over, the thread sends
  libX11 the event it waits for, with nothing in it, which it takes as a refusal. The app then
  goes back to what is built in and asks anew. It opens one three times at the most, the first
  included. The tries come back when an input method is announced, or if one had worked for a minute.
- An error from an input method that has just left does not end the app. The X server tells of it at
  any time later, when some other call would be taken to have failed, so `x_error_callback` in
  `src/platform_impl/linux/mod.rs` leaves out what is about another program's window. Before another
  input method is opened, the app waits until the X server has told of all errors so far. If that
  one can't be opened either, keys come without it.
- No function that libX11 calls panics, as that could not unwind and would end the app at once.

The limit is for waiting only. libX11 hands keys to an open input method without waiting for them, so
while that stands still they lie with it and come once it goes on. If it ends instead, those on
their way go with it.

Without `XMODIFIERS`, or with `@im=none` or `@im=local` in it, there is no such thread and no
second connection. Outside that folder only the function named above and two features of `rustix`
are changed for this.

Given up: an input method that can only be talked to through a socket is not used, as libX11 waits
on a socket where no event can end it. ibus 1.5.35 and fcitx5 5.1.25, asked on 25 December 2026,
both offer X and nothing else (`@transport=X/`).

The second change is in `src/platform_impl/linux/common/xkb`, for X11 and Wayland. winit has
libxkbcommon read the Compose file of the locale at the start, some thousand lines for keys that
most people never press. Here the first key that may begin a sequence has it read, and is composed
with it. Letters, digits, and keys without a character begin none in the files that systems bring
along, so they don't. Who has a Compose file of their own has it read with the first key of any
kind, as a sequence there may begin with every key.

The third change is in `window.rs`, `event_processor.rs`, `xdisplay.rs` and `atoms.rs` of
`src/platform_impl/linux/x11`. winit asks for a window to be raised right after it is mapped, and
Muffin, the window manager of Cinnamon, then leaves the keyboard with the window before; tried with
Cinnamon 6.6 on 26 December 2026. Here:

- That wish is made only where no window manager says that it hands out the keyboard
  (`_NET_ACTIVE_WINDOW` in `_NET_SUPPORTED`). Others put a new window in front by themselves.
- A new window without a level of its own does not ask to be taken from those that stay on top.
  Muffin answers that by raising the window, with the same effect.
- A window carries `_NET_WM_USER_TIME` before it is mapped: when a key or button was last pressed in
  a window of the app, or when the start was asked for, if its startup id says that. So one that a
  script opens while the person types elsewhere does not take the keyboard from there. Where no
  such time is known the property is left out: 0 would mean that the window never wants it. winit's
  own timestamp is not used, as it also moves with Shift in other programs.
- The startup id is set before the window is mapped too, and not only after.

The fourth change is in `src/platform_impl/linux/common/xkb`, mostly in `names.rs`, and in
`event_processor.rs` under `src/platform_impl/linux/x11`. winit ends at the start without
libxkbcommon-x11, which copies the keymap that the X server has, and Fedora's MATE and Xfce come
without it. Here libxkbcommon then makes the map from the names that the X server and setxkbmap leave
on the root window: rules, model, layouts, variants and options. The root window tells when they
change, as setxkbmap writes them only after the event of the new map. If no map can be made of
them, the one before stays. What has no name does not count then: keys changed by xmodmap, and a
map that xkbcomp loaded from a file. One line on standard error says so. Where the library is there,
all is as winit has it.

When winit's version changes, these changes have to be made anew or have to go.

# winit - Cross-platform window creation and management in Rust

[![Crates.io](https://img.shields.io/crates/v/winit.svg)](https://crates.io/crates/winit)
[![Docs.rs](https://docs.rs/winit/badge.svg)](https://docs.rs/winit)
[![Master Docs](https://img.shields.io/github/actions/workflow/status/rust-windowing/winit/docs.yml?branch=master&label=master%20docs
)](https://rust-windowing.github.io/winit/winit/index.html)
[![CI Status](https://github.com/rust-windowing/winit/workflows/CI/badge.svg)](https://github.com/rust-windowing/winit/actions)

```toml
[dependencies]
winit = "0.30.13"
```

## [Documentation](https://docs.rs/winit)

For features _within_ the scope of winit, see [FEATURES.md](FEATURES.md).

For features _outside_ the scope of winit, see [Are we GUI Yet?](https://areweguiyet.com/) and [Are we game yet?](https://arewegameyet.rs/), depending on what kind of project you're looking to do.

## Contact Us

Join us in our [![Matrix](https://img.shields.io/badge/Matrix-%23rust--windowing%3Amatrix.org-blueviolet.svg)](https://matrix.to/#/#rust-windowing:matrix.org) room.

The maintainers have a meeting every friday at UTC 15. The meeting notes can be found [here](https://hackmd.io/@winit-meetings).

## Usage

Winit is a window creation and management library. It can create windows and lets you handle
events (for example: the window being resized, a key being pressed, a mouse movement, etc.)
produced by the window.

Winit is designed to be a low-level brick in a hierarchy of libraries. Consequently, in order to
show something on the window you need to use the platform-specific getters provided by winit, or
another library.

## CONTRIBUTING

For contributing guidelines see [CONTRIBUTING.md](./CONTRIBUTING.md).

## MSRV Policy

This crate's Minimum Supported Rust Version (MSRV) is **1.70**. Changes to
the MSRV will be accompanied by a minor version bump.

As a **tentative** policy, the upper bound of the MSRV is given by the following
formula:

```
min(sid, stable - 3)
```

Where `sid` is the current version of `rustc` provided by [Debian Sid], and
`stable` is the latest stable version of Rust. This bound may be broken in case of a major ecosystem shift or a security vulnerability.

[Debian Sid]: https://packages.debian.org/sid/rustc

The exception is for the Android platform, where a higher Rust version
must be used for certain Android features. In this case, the MSRV will be
capped at the latest stable version of Rust minus three. This inconsistency is
not reflected in Cargo metadata, as it is not powerful enough to expose this
restriction.

All crates in the [`rust-windowing`] organizations have the
same MSRV policy.

[`rust-windowing`]: https://github.com/rust-windowing

### Platform-specific usage

Check out the [`winit::platform`](https://rust-windowing.github.io/winit/winit/platform/index.html) module for platform-specific usage.
