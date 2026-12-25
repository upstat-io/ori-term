# Tab names

A tab is called after its project and the program that runs there, such as `shop: vim`. The
project is the top folder of the git repository, or else the folder. A name you gave stays.
Empty it, and the tab is named again at once.

    [plugins.enabled]
    names = ["processes"]

- `names.show`: `project` and `program`, in the order you want.
- `names.between`: what stands between them, at first `: `.
- `names.own`: programs that name their tab themselves, at first `ssh`, `mosh-client`, `tmux`
  and `zellij`.

git is asked when a shell goes to another folder, and not while nothing happens. After you
turn it off, tabs that are open keep the names they have.

After [tmux-window-name](https://github.com/ofirgall/tmux-window-name).
