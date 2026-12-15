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
