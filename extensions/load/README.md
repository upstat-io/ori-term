# Load

How busy the processor is, how full the memory and the battery, in the status bar.

    [plugins.enabled]
    load = ["files"]

- `load.show` says which of `processor`, `memory` and `battery`, from left to right.
- `load.seconds` is how often the first two are looked at, 10 at first. The battery is looked
  at once a minute. Nothing is looked at while no window can be seen.

The processor counts from one look to the next, over all cores. A battery that loads has a `+`.
What is nearly used up is shown in red. Batteries of mice and headphones do not count.

It works on Linux only, where the system has these numbers in files. No program is started.
With a look every 2 seconds the whole app took 2 ms of processor time a second, measured on a
busy workstation. Every 10 seconds should take about a fifth of that.

After [tmux-cpu](https://github.com/tmux-plugins/tmux-cpu) and
[tmux-battery](https://github.com/tmux-plugins/tmux-battery).
