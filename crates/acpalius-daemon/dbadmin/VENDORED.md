# Vendored: Adminer

| File | Version | SHA-256 | License |
|---|---|---|---|
| `adminer.php` | Adminer 6.3.2, English build | `818b2f21c0a7b230e6cf30899a941ad858d2d0209d186350247197f4c0929f28` | Apache-2.0 or GPL-2 (the user's choice), https://www.adminer.org |

`adminer.php` is the unchanged single-file release. The daemon embeds it with
`include_str!`, a test pins its hash, and `.gitattributes` marks it `-text` so
line endings never change the bytes.

`public/index.php` is ACpalius's own front page. It is the only file the web
server of the manager serves; it allows only the local MariaDB socket and the
local PostgreSQL address, then loads `adminer.php` from outside the web root.
