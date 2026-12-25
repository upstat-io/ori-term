# Test fonts

These fonts are used by tests only and are not part of the program.

## emoji.ttf

Fifteen characters of Noto Color Emoji and the sequences they form.

- Origin: `Noto-COLRv1.ttf`, version 2.057, from
  <https://github.com/googlefonts/noto-emoji>
- Licence: SIL Open Font License 1.1, whose text is in `assets/fonts/OFL.txt`.
  Copyright 2022 Google Inc. No font name is reserved.
- Changed: cut down with fontTools:

      pyftsubset Noto-COLRv1.ttf --output-file=emoji.ttf \
        --unicodes=1F600,1F1E9,1F1EA,1F469,200D,1F4BB,31,20E3,FE0F,FE0E,1F44D,1F3FD,2764,1F525,261D \
        --layout-features='*' --name-IDs='*' --notdef-outline

## paints.ttf

One glyph for each kind of paint, extend mode, transform and composite mode,
with variation axes that move them.

- Origin: `fonts/test_glyphs-glyf_colr_1_variable.ttf`, unchanged, from
  <https://github.com/googlefonts/color-fonts> at commit
  e830e042b0e93fd5b0197a7fe9f0398f6d87f467
- Licence: Apache License 2.0, the licence of that repository, whose text is in
  `LICENSE-APACHE.txt`. The font itself names no licence.

## optical.ttf

Four letters that are boxes as wide as their room, which goes by the axes `opsz` and `wght`.
So the edge of what is drawn tells which size the font was asked for.

- Origin: made here, by `python3 optical.py optical.ttf`
- Licence: that of this repository
