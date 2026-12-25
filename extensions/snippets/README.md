# Snippets

Commands that you keep, in a list. Enter asks for the blanks of one and puts it at the
prompt. It runs when you press Enter there.

    [plugins.enabled]
    snippets = ["input"]

    [input.keys]
    "ctrl+shift+i" = "snippets.open"

    [snippets.list]
    "New branch" = "git switch -c {{name}} {{from=main}}"
    "Deploy" = "make deploy ENV={{env=dev|staging|prod}}"

- `{{name}}` is a blank, `{{from=main}}` one with something in it already, and
  `{{env=dev|prod}}` one with several to choose from. You can always type something else.
- A blank that comes twice is asked for once.
- `{{.Names}}` and `{{ name }}` are left as they are, since other programs use them.

What you fill in is kept nowhere. The clipboard is neither read nor changed.

After [navi](https://github.com/denisidoro/navi) and the
[workflows of Warp](https://github.com/warpdotdev/workflows).
