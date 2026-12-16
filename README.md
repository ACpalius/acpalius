<div align="center">

<img src="assets/logo.png" alt="ACpalius" width="320">

# ACpalius

**An open-source, self-hosted web hosting control panel written in Rust.**
Isolated PHP sites, OpenResty, Let's Encrypt, Cloudflare, SFTP, databases and Redis, managed from one small binary panel. No Docker, no Node.js on the server.

[![CI](https://github.com/ACpalius/acpalius/actions/workflows/ci.yml/badge.svg)](https://github.com/ACpalius/acpalius/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-C70E2D.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/ACpalius/acpalius?color=C70E2D)](https://github.com/ACpalius/acpalius/releases)
[![Rust](https://img.shields.io/badge/rust-2024-orange.svg)](Cargo.toml)
[![Ubuntu 24.04](https://img.shields.io/badge/Ubuntu-24.04%20LTS-E95420.svg)](INSTALL.md)

**English** · [Türkçe](README.tr.md) · [Install](INSTALL.md) · [Forum](https://www.cpalius.com/tr/forums/forum/acpalius) · [Changelog](CHANGELOG.md)

</div>

---

## Install in one command

On a **blank Ubuntu 24.04** server, as root:

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash
```

When it finishes, the installer prints the panel address (`http://YOUR-SERVER-IP:8870`) in the same SSH session. Open it in your browser: the first page lets you choose the administrator's user name and password (it closes once the account exists). Give the panel a domain with HTTPS soon (*Admin Area → Settings → Panel Access*, Let's Encrypt is built in). More in [INSTALL.md](INSTALL.md).

## Why ACpalius

Shared PHP hosting panels usually run everything in one pool, as one user, behind a large privileged web application. ACpalius is built the other way round:

- **Every site is a cage.** Its own Linux user, its own PHP-FPM service, its own systemd sandbox with cgroup v2 limits (`MemoryMax`, `CPUQuota`, `TasksMax`), `ProtectSystem=strict`, `NoNewPrivileges`, a syscall filter and a private `/tmp`. Optionally its own Redis on a Unix socket.
- **The web panel has no privileges.** `acpalius-web` runs as an unprivileged user. Everything that touches the system is done by `acpalius-daemon` (root), which only accepts *typed* requests over a Unix socket and re-validates them.
- **No shell, ever.** Sub-processes are started with argument arrays. User input never reaches `sh -c`.
- **Atomic configuration.** Vhosts, PHP-FPM pools, systemd units and database configs are written to a temporary file, synced, syntax-tested (`openresty -t`, `php-fpm -t`), then renamed into place. A failed test leaves the previous version live.
- **One source of truth.** Everything lives in `/var/lib/acpalius/state.db` (SQLite, WAL). Any server file can be regenerated from it: `acpalius-cli rebuild-all`.
- **One binary, no CDN.** The interface (HTMX, uPlot, CodeMirror, fonts) is embedded with `rust-embed`. It works offline, and nothing is loaded from a third party.

## Features

| Area | What you get |
|---|---|
| **Sites** | Generic PHP, Laravel, Symfony, **WordPress** (one-card install with WP-CLI), **static HTML** and **reverse proxy** sites, each with its own OpenResty template; PHP 8.3 and 8.4; per-site resource limits; suspend and resume; one-click create and delete |
| **Web server** | OpenResty vhosts generated from templates, hardened Laravel and Symfony locations (`.env`, `.git`, `composer.*` blocked), symlink protection, hand-editing of vhosts for admins (allow-list checked) |
| **SSL/TLS** | Let's Encrypt (HTTP-01, DNS-01, wildcard, auto-renewal), Cloudflare Origin CA, your own certificate, force HTTPS, and a Let's Encrypt certificate for the panel's own domain |
| **Cloudflare** | Per-user API token: DNS records, encryption mode, Origin certificates, **Email Routing** (rules, catch-all, destination addresses). A token only ever touches the zone of the site you act on |
| **Files and access** | File manager with a code editor, SFTP over SSH keys only (`internal-sftp` + chroot, no passwords, no shell) |
| **Databases** | MariaDB and PostgreSQL, one isolated user and database per grant; per-site Redis; optional Varnish |
| **Deploy and automation** | Typed **cron jobs** as systemd timers (PHP script, Laravel `schedule:run`, Symfony console), run-now, last exit code; read-only **log viewer** (OpenResty and PHP, tail, filter, download) |
| **Server** | Live CPU, memory, disk and process view from cgroups, service control, nftables firewall, CrowdSec ban management, performance profiles, disk watchdog (85 % warning, 92 % emergency clean-up), notifications (Telegram, Discord, webhook, SMTP) |
| **People** | Roles (Admin, Site Manager), Argon2id passwords, optional TOTP two-factor login, API keys with IP allow-lists, audit log, English and Turkish interface |
| **Recovery** | `acpalius-cli health`, `rebuild-all`, `create-admin`, `reset-2fa` |

## Architecture

```text
 Browser ──HTTP──▶ acpalius-web  (unprivileged, Axum + HTMX UI + REST API)
                        │  typed IPC, Unix socket /run/acpalius/daemon.sock
                        ▼
                  acpalius-daemon (root)  ──▶ systemd · OpenResty · PHP-FPM · MariaDB · PostgreSQL
                        │                      Redis · Varnish · nftables · CrowdSec · Cloudflare API
                        ▼
              /var/lib/acpalius/state.db  (SQLite WAL, single source of truth)
```

Until you give it a domain, the panel listens on port 8870 so that a new server can be signed in to at once (plain HTTP: set a domain and HTTPS under *Admin Area → Settings → Panel Access* soon). With a domain it moves behind OpenResty and TLS, listens on loopback only and closes port 8870. Sites hosted on the server can never reach it. The daemon asks the kernel who is on the socket (`SO_PEERCRED`): the web process can never ask for a full rebuild.

## Requirements

- Ubuntu 24.04 LTS, amd64 or arm64, **blank** (no nginx or Apache already running)
- root access, 2 GB RAM recommended (a temporary swap file is made for smaller servers), 6 GB free disk for the first build
- Internet access from the server

## Status

Version 1.0.0 is the first release. The code is covered by hundreds of automated tests, and the main flows were smoke-tested on Ubuntu 24.04. Parts that depend on third parties (Let's Encrypt, Cloudflare Email Routing, real quota-enabled disks) have not yet seen wide use on real servers. **Try it on a test server first**, and please [open an issue](https://github.com/ACpalius/acpalius/issues/new/choose) for anything that surprises you. Known gaps are listed in [`bilgiler.md`](bilgiler.md) (Turkish developer notes).

## Documentation

- [INSTALL.md](INSTALL.md) / [KURULUM.md](KURULUM.md): install, options, upgrade, troubleshooting
- [CONTRIBUTING.md](CONTRIBUTING.md): build, test and contribute
- [SECURITY.md](SECURITY.md): how to report a vulnerability
- [bilgiler.md](bilgiler.md): architecture, rules and decisions (Turkish)
- [Forum](https://www.cpalius.com/tr/forums/forum/acpalius): questions and discussion

## Contributing

Issues, ideas and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) first. If ACpalius is useful to you, a star helps other people find it.

## License

[MIT](LICENSE). All code and templates are written from scratch.
