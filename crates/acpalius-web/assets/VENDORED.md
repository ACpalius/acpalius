# Vendored browser libraries

All are copied unchanged from their npm release tarballs, whose `sha512`
integrity was checked against the registry. No Node.js is needed to build or run.

| File | Package | Version | SHA-256 | License |
|---|---|---|---|---|
| `htmx.min.js` | `htmx.org` (`dist/htmx.min.js`) | 2.0.11 | `d6fdc75f204e6bdefa99b69bf1e6d4ac69b8a364f77929f45c13476b4000f717` | 0BSD, see `htmx-LICENSE.txt` |
| `uPlot.iife.min.js` | `uplot` (`dist/uPlot.iife.min.js`) | 1.6.31 | `2d27e8ad3d228164525ce213f9dc716f39b4e3aee0cc773fb3491c96cf4921a2` | MIT, see `uPlot-LICENSE.txt` |
| `uPlot.min.css` | `uplot` (`dist/uPlot.min.css`) | 1.6.31 | `df630c6a8d6f8eeaff264b50f73ce5b114f646ffd9a0bb74f049b0a00135fa04` | MIT, see `uPlot-LICENSE.txt` |
| `alpine-csp.min.js` | `@alpinejs/csp` (`dist/cdn.min.js`) | 3.17.6 | `4f1fac7f289fcd8ef4d00f8d0d99a002afe0bcc98c8807bc585b0992bf7fc892` | MIT, below |

`codemirror.js` and `codemirror.css` come from `codemirror` 5.65.21 (MIT, below),
checked the same way, and are its files joined in this order, unchanged:

- `codemirror.js`: `lib/codemirror.js`; `addon/dialog/dialog.js`,
  `addon/search/searchcursor.js`, `addon/search/search.js`,
  `addon/edit/matchbrackets.js`; then `mode/*` for xml, javascript, css,
  htmlmixed, clike, php, shell, sql, yaml, nginx, markdown.
  SHA-256 `75a11632ff51b3c81621c2db5d2e52b736d4122198f2ef6d6697ac4eab71eb48`
- `codemirror.css`: `lib/codemirror.css`, `addon/dialog/dialog.css`.
  SHA-256 `b5a0949929e6dfbb39e6f2db0a910a75e25f32198fc9c150882e484c4ff4277c`

## CodeMirror license

MIT License

Copyright (C) 2017 by Marijn Haverbeke <marijn@haverbeke.berlin> and others

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.

## Alpine.js license (MIT)

Copyright © 2019-2026 Caleb Porzio and contributors

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Tabler and Tabler Icons license (MIT)

The icons in `templates/web/icons/` come from `@tabler/icons` 3.58.0 with their
`xmlns` and `class` attributes changed.

Copyright © 2018-2026 The Tabler Authors
Copyright © 2018-2026 codecalm.net Paweł Kuna

The permission notice above applies to these files too.

## Fonts (no CDN)

The panel serves its own fonts from `/assets/fonts/` (`fonts.css` holds the
`@font-face` rules; `font-display: swap`). They are the `latin` and `latin-ext`
subsets (`latin-ext` carries the Turkish letters ğ, ş, İ) as `woff2` files,
copied unchanged from the npm release tarballs of `@fontsource/roboto`,
`@fontsource/roboto-condensed` and `@fontsource/jetbrains-mono` (all 5.3.1; the
`sha512` integrity of each tarball was checked against the registry). Only the
weights the panel uses are included: Roboto 400/500/700, Roboto Condensed
400/700, JetBrains Mono 400/700. No Node.js is needed to build or run.

All three are licensed under the **SIL Open Font License 1.1**, which allows
using, embedding and redistributing them with software as long as the licence
and copyright notice travel with them. The licence texts are embedded and
served next to the fonts: `fonts/LICENSE-roboto.txt`,
`fonts/LICENSE-roboto-condensed.txt`, `fonts/LICENSE-jetbrains-mono.txt`.

| Family | Copyright |
|---|---|
| Roboto | Copyright 2011 The Roboto Project Authors (https://github.com/googlefonts/roboto-classic) |
| Roboto Condensed | Copyright 2011 Google Inc. All Rights Reserved. |
| JetBrains Mono | Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono) |

| File | Package | Version | SHA-256 |
|---|---|---|---|
| `fonts/jetbrains-mono-latin-400-normal.woff2` | `@fontsource/jetbrains-mono` | 5.3.1 | `14425ba9c695763c1547f48a206b7aa60350a33ae23de09f0407877f3fcd89eb` |
| `fonts/jetbrains-mono-latin-700-normal.woff2` | `@fontsource/jetbrains-mono` | 5.3.1 | `d0d4e818808f2a0ba39b2b09d1989366f63494e295f003c7ef436697378507e8` |
| `fonts/jetbrains-mono-latin-ext-400-normal.woff2` | `@fontsource/jetbrains-mono` | 5.3.1 | `505dfba8ecbe77e82765f36d317ed7ef4ac42719dc5f4ae68d1c483fd22d0d14` |
| `fonts/jetbrains-mono-latin-ext-700-normal.woff2` | `@fontsource/jetbrains-mono` | 5.3.1 | `45a606d88f72bc0afae4d1a6988e3dba3a5e77ee51aa3b550e37c31c728f4d2d` |
| `fonts/roboto-condensed-latin-400-normal.woff2` | `@fontsource/roboto-condensed` | 5.3.1 | `543c03fff71d1b39590af102e0852c2dbce46f4dbe4faaebafbef6edc82e78f5` |
| `fonts/roboto-condensed-latin-700-normal.woff2` | `@fontsource/roboto-condensed` | 5.3.1 | `ab74f0c2d7ec37e44e017b9586675dd00c519591207dc3bbc8e003c5628dc9b7` |
| `fonts/roboto-condensed-latin-ext-400-normal.woff2` | `@fontsource/roboto-condensed` | 5.3.1 | `ca2b9eabacfab99dade007dddad623bb6895c445529d24fd70540c3fcc84eb39` |
| `fonts/roboto-condensed-latin-ext-700-normal.woff2` | `@fontsource/roboto-condensed` | 5.3.1 | `b7afcd7367b91f6fafbd05ab4ac6195ebd95794e354c368a0dcb1abb5ffc87ed` |
| `fonts/roboto-latin-400-normal.woff2` | `@fontsource/roboto` | 5.3.1 | `425c0713a8176f92273d378599c7eac57de7fafabd4bd0ed457b70eb8f80d371` |
| `fonts/roboto-latin-500-normal.woff2` | `@fontsource/roboto` | 5.3.1 | `5bcc3aa180e7f26f643cd5b2621cd7c2de193d0661d913a94afd3d4881a7a34b` |
| `fonts/roboto-latin-700-normal.woff2` | `@fontsource/roboto` | 5.3.1 | `b9d66d1708156f765ada51939bc24ed259dafa69eb631b36e443680fe9e15879` |
| `fonts/roboto-latin-ext-400-normal.woff2` | `@fontsource/roboto` | 5.3.1 | `5725eacca97303d8bce26f76cfcaee4393295bbf93c1eb6c3e5e4f260b2da189` |
| `fonts/roboto-latin-ext-500-normal.woff2` | `@fontsource/roboto` | 5.3.1 | `1e597a6e3b163200475089698be3427ab1bb01553493d5b7d53694429948d8ec` |
| `fonts/roboto-latin-ext-700-normal.woff2` | `@fontsource/roboto` | 5.3.1 | `7673803a2d402018b1f726dded5bf2dbf2be4307039e8718f4bea654d6eca249` |

## Changed after copying

`htmx.min.js` has one change from the release: the line that reads
`window.onpopstate.bind(window)` is wrapped in `try`/`catch`. Some Firefox
extensions replace `window.onpopstate` with an object that refuses `.bind`,
which stopped the whole script with "Permission denied to access property
bind". The file's SHA-256 above is of the release; the patched file's is
`85ea0c0a58c9a8020ca0cdd8d9b6f1e9023a5c2eb95edb0bc35d46237de933a7`.
