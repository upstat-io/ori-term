# This copy

winit 0.30.13 as it was published, with one change: under X11 the app never waits for an input
method without a limit. The folders `examples` and `tests` are left out, and so are their entries
in `Cargo.toml`. Everything from the next heading on is winit's own README, and its licence is
in `LICENSE`.

libX11 opens an input method and talks to it by asking and then waiting for the answer, without
a limit. winit does that before the first window is there, and again whenever an input method
announces itself. One that ends or stands still in between, as ibus does for a moment while it
starts, stops the app for good: no window, or one that takes no keys.

What is different here, all of it in `src/platform_impl/linux/x11`:

- At the start only what is built into libX11 is opened, so the window comes and dead keys and
  the Compose key work.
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
are changed.

Given up: an input method that can only be talked to through a socket is not used, as libX11 waits
on a socket where no event can end it. ibus 1.5.35 and fcitx5 5.1.25, asked on 25 December 2026,
both offer X and nothing else (`@transport=X/`).

When winit's version changes, this change has to be made anew or has to go.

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
