# SSH hosts

One list of the hosts in your ssh configuration. Enter connects in a new tab, Ctrl+S in a
split.

    [plugins.enabled]
    hosts = ["files", "processes"]

    [input.keys]
    "ctrl+shift+h" = "hosts.open"

- `hosts.files`: the configurations to read, at first `~/.ssh/config`. What they include is
  read too.
- `hosts.command`: what connects, at first `ssh`. The name of the host comes after it.
- `hosts.hidden`: hosts to leave out, such as `github.com` or `*-old`.

Every name after `Host` is listed. Those with `*` or `?` are rules for others and are not.
ssh gets only the name, so everything else in your configuration holds.

The files are read each time the list opens and never in between.

After [sshs](https://github.com/quantumsheep/sshs).
