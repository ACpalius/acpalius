<div align="center">

<img src="assets/logo.png" alt="ACpalius" width="320">

# ACpalius

**An open-source, self-hosted web hosting control panel in Rust, built for security and maximum performance.**
Every site in its own sandbox. OpenResty, PHP 8.3/8.4, WordPress, Let's Encrypt, Cloudflare, databases, FTP and SFTP, managed from one small panel. No Docker, no Node.js on the server, no CDN.

[![CI](https://github.com/ACpalius/acpalius/actions/workflows/ci.yml/badge.svg)](https://github.com/ACpalius/acpalius/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-C70E2D.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/ACpalius/acpalius?color=C70E2D)](https://github.com/ACpalius/acpalius/releases)
[![Rust](https://img.shields.io/badge/rust-2024-orange.svg)](Cargo.toml)
[![Ubuntu 24.04](https://img.shields.io/badge/Ubuntu-24.04%20LTS-E95420.svg)](#install-in-one-command)

**English** · [Türkçe](README.tr.md) · [Install](#install-in-one-command) · [Forum](https://a.cpalius.com/forum) and [Docs](https://a.cpalius.com/docs/) · [Changelog](CHANGELOG.md)

</div>

---

## Install in one command

On a **blank Ubuntu 24.04** server, as root:

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash
```

When it finishes (a signed, ready-built release is downloaded; nothing is compiled on your server), the installer prints the panel address in the same SSH session:

```text
https://YOUR-SERVER-IP:8870
```

Paste it into your browser. Until the panel has a domain it uses its own certificate, so the browser warns once. The first page lets you **choose the administrator's user name and password**, and it closes for good once the account exists. The printed address carries a one-time token, so nobody else can take the page first. No tunnel, no generated password to copy. Then give the panel a domain with HTTPS (*Admin Area → Settings → Panel Access*, one button, Let's Encrypt is built in). Options and updates are below.

## Options and updates

```bash
sudo ./install-server.sh --minimal        # MariaDB and Redis only (no CrowdSec)
sudo ./install-server.sh --php 8.4        # default PHP for new sites
sudo ./install-server.sh --admin alice    # create this administrator, print a generated password
sudo ./install-server.sh --with-postgresql --with-varnish   # or add them later in the panel
sudo ./install-server.sh --help
```

With the one-liner, add them after `| sudo bash -s --`. To update, run `sudo acpalius-cli update` or use *Tools → Updates* in the panel; sites and data are kept. Before it replaces anything, the installer copies the running programs and the panel database; if the new version does not start, it puts them back by itself (see [the runbook](docs/RUNBOOK.md#an-update-went-wrong)).

If something is wrong: `acpalius-cli health`, `acpalius-cli doctor`, `acpalius-cli reset-password USER`, `acpalius-cli setup-token` (lost first-run address) and `journalctl -u acpalius-daemon -u acpalius-web -e`. The installer log is `/var/log/acpalius-install.log`. Per-site disk limits need `/home` mounted with `usrquota`.


## Screenshots

![Dashboard](docs/screenshots/dashboard.png)

| Sites | Services |
|---|---|
| ![Sites](docs/screenshots/sites.png) | ![Services](docs/screenshots/instance.png) |

![Sign in](docs/screenshots/login.png)

## Why ACpalius

Shared PHP hosting panels usually run every site in one pool, as one user, behind a large privileged web application. ACpalius is built the other way round:

- **Every site is a cage.** Its own Linux user, its own PHP-FPM service, its own systemd sandbox with cgroup v2 limits (`MemoryMax`, `CPUQuota`, `TasksMax`), `ProtectSystem=strict`, `NoNewPrivileges`, a syscall filter and a private `/tmp`. Optionally its own Redis on Unix sockets, one for the cache and a separate one for sessions. Sites cannot see each other, and cannot reach the panel.
- **The web panel has no privileges.** `acpalius-web` runs as an unprivileged user. Everything that touches the system is done by `acpalius-daemon` (root), which accepts only *typed* requests over a Unix socket, checks who is calling (`SO_PEERCRED`) and re-validates every value.
- **No shell, ever.** Sub-processes start with argument arrays. User input never reaches `sh -c`.
- **Atomic configuration.** Vhosts, PHP-FPM pools, systemd units and database configs are written to a temporary file, synced, syntax-tested (`openresty -t`, `php-fpm -t`), then renamed into place. A failed test leaves the previous version live.
- **One source of truth.** Everything lives in `/var/lib/acpalius/state.db` (SQLite, WAL). Any server file can be regenerated from it: `acpalius-cli rebuild-all`.
- **One binary, no CDN.** The interface (HTMX, Alpine, uPlot, CodeMirror, fonts) is embedded with `rust-embed`. It works offline, and nothing is loaded from a third party.
- **Small on purpose.** No mail server, no DNS server, no always-on antivirus daemon, no containers. DNS goes through the Cloudflare API, the firewall is nftables with CrowdSec. Fewer parts means less to attack and less to maintain.

## The core never dies

A server panel matters most on the day something breaks.

- **Watchdog.** Services that fall are restarted; the disk is watched and cleaned before it fills; the panel and daemon are protected from the out-of-memory killer.
- **Everything can be rebuilt.** `acpalius-cli doctor`, `repair` and `rebuild-all` write every generated file again from one database.
- **Updates that undo themselves.** Signed and checksummed releases; if the new version does not start, the previous one and its database come back.
- **Changes that cannot lock you out.** A firewall change returns by itself unless confirmed, and the administrator's own address is never banned.

## Security you do not have to configure

Passkeys, TOTP and recovery codes · Argon2id · the password again before dangerous changes · each site sandboxed by systemd with its own user · outgoing connection rules per site · watch over the files that decide who has root · backups confined with Landlock · CrowdSec and nftables · secrets encrypted at rest.

## Features

| Area | What you get |
|---|---|
| **Site dashboard** | Opening a site shows its dashboard: site details, live CPU and memory charts, this month's traffic, disk use, database sizes and shortcuts |
| **Site types** | Generic PHP, Laravel, Symfony, CPalius, WHMCS, OpenCart, **WordPress** (install card with WP-CLI: title, admin, e-mail, multisite), **static HTML** and **reverse proxy**, each with its own OpenResty template ([templates/openresty](templates/openresty/README.md), reusable for Drupal, Joomla and other CMSes). **PHP 7.0 to 8.5**: install a version from the panel, switch it on or off, or remove it (every version comes with the ionCube Loader, off until you turn it on, and a list of modules you can toggle). Per-site resource limits, suspend, resume, delete with a safe-guard on the project folder |
| **Web server** | OpenResty vhosts from compile-time templates, hardened Laravel and Symfony locations (`.env`, `.git`, `composer.*` blocked), symlink protection, HTTP Basic Auth, IP allow and deny lists, **"only Cloudflare traffic" mode**, vhost editor for admins (allow-list checked) |
| **SSL/TLS** | Let's Encrypt (HTTP-01, DNS-01, wildcard, auto-renewal), Cloudflare Origin CA, your own certificate, force HTTPS, and a **one-button certificate for the panel's own domain** |
| **Cloudflare** | Per-user API token: DNS records, encryption mode, Origin certificates. A token only ever touches the zone of the site you act on |
| **Files and access** | File manager with a code editor and context menu; **SFTP** over SSH keys only (`internal-sftp` + chroot, no passwords, no shell); **plain FTP** with Pure-FTPd, TLS required, virtual users, each limited to a folder you choose |
| **Databases** | MariaDB and PostgreSQL, database users managed by name, each with its own password and read/write or read-only access (extra users on MariaDB); **one-click sign-in to Adminer or phpMyAdmin**, no password to type; per-site Redis and Varnish |
| **Backups** | **Local**, **Amazon S3** and **Cloudflare R2**, one policy per site: daily, weekly or monthly; everything, files only or databases only; a time window so it runs when the server is quiet; the newest N kept, the oldest pruned. Take one by hand, **download** it, or **restore in one click** (a safety copy is taken first). Incremental and deduplicated (restic) |
| **Malware scan** | **Linux Malware Detect**: scan every file, only what changed in the last days, or one folder. Administrators schedule a nightly scan of all sites; site users scan their own site by hand. Report only, nothing is moved or deleted |
| **Automation** | Typed **cron jobs** as systemd timers (PHP script, Laravel `schedule:run`, Symfony console) with run-now and last exit code; read-only **log viewer** (OpenResty and PHP: tail, filter, download) |
| **Server** | Live CPU, memory, disk and process view from cgroups, service control, nftables firewall, CrowdSec bans, performance profiles, disk watchdog (85 % warning, 92 % emergency clean-up), notifications (Telegram, Discord, webhook, SMTP) |
| **Isolation and health** | Limit profiles (hosting plans) with per-account budgets; a server health page, a setup score with fixes; clean up; updates of the panel, services and operating system |
| **Server moves** | From CloudPanel, cPanel, Plesk (the last two not yet tried on real servers) or over FTP, with files, databases and a live log ([guide](docs/MIGRATE.md)) |
| **People** | Admin and Site Manager roles, **custom roles with permissions** (for example a staff role that can see every site but not change it), Argon2id passwords, optional TOTP two-factor login, API keys with IP allow-lists, audit log |
| **Interface** | Hand-written CSS, English and Turkish, **deep search** that finds any page, setting or help sentence as you type |
| **Everyday** | WordPress one-click admin sign-in with a real cron and **back up and update**, **full-page cache** with one-click purge, a static HTML cache, Redis and a per-site Memcached (on by default), **copy a site** for staging or a new domain, `www` redirect, extra domains, maintenance page, suspend and resume |
| **Billing and monitoring** | REST API with an OpenAPI description, suspend, resume, limits and **single sign-on** for billing systems, Prometheus metrics, ntfy, Telegram, Discord, webhook and SMTP alerts; sign in as a customer and one-time support links, both logged |
| **Recovery** | `acpalius-cli update` (upgrade in place), `import` (move a site from another server), `health`, `rebuild-all`, `create-admin`, `reset-2fa`; a login banner with the panel address and server facts |

## Architecture

```text
 Browser ──HTTP(S)──▶ acpalius-web  (unprivileged, Axum + HTMX UI + REST API)
                           │  typed IPC, Unix socket /run/acpalius/daemon.sock
                           ▼
                     acpalius-daemon (root)  ──▶ systemd · OpenResty · PHP-FPM · MariaDB · PostgreSQL
                           │                      Redis · Varnish · Pure-FTPd · nftables · CrowdSec
                           │                      Cloudflare API · Let's Encrypt
                           ▼
                 /var/lib/acpalius/state.db  (SQLite WAL, single source of truth)
```

Four crates: `acpalius-core` (models, validators, IPC types, SQLite layer), `acpalius-web`, `acpalius-daemon` and `acpalius-cli`.

Until you give it a domain, the panel listens on port 8870 so a new server can be signed in to at once (HTTPS with its own certificate, so the browser warns once; give it a domain soon). With a domain it moves behind OpenResty and TLS, listens on loopback only and closes port 8870. The database manager (Adminer or phpMyAdmin) is off until an administrator turns it on and switches itself off after 30 minutes without a visit. It is a separate service with no access to your sites, reached over HTTPS by signed-in administrators only. Opening a database from the panel signs in with a one-use link.

## Requirements

- Ubuntu 24.04 LTS, amd64 or arm64, **blank** (no nginx or Apache already running)
- root access, 2 GB RAM recommended, 6 GB free disk
- Internet access from the server
- If your provider has a network firewall, allow TCP 8870 (panel), 80 and 443 (sites). Optional: 8871 (database manager), 21 and 40000-40049 (FTP)

## Status

ACpalius is young. The code is covered by more than 800 automated tests, and the main flows were smoke-tested on Ubuntu 24.04. Parts that depend on third parties (Let's Encrypt, backups to S3 and R2, Linux Malware Detect, installing extra PHP versions, FTP clients, real quota-enabled disks) have seen little use on real servers. **Try it on a test server first**, and please [open an issue](https://github.com/ACpalius/acpalius/issues/new/choose) for anything that surprises you. Every release is listed in the [changelog](CHANGELOG.md).

Out of scope on purpose: Node.js and Python sites, Docker, a mail server, DNS hosting, shell access for site users.

## Documentation

- [User guide](https://github.com/ACpalius/acpalius/wiki) (also in [docs/wiki](docs/wiki)): every page and setting
- [docs/MIGRATE.md](docs/MIGRATE.md): move a site from another panel
- [docs/RUNBOOK.md](docs/RUNBOOK.md): what to do when something is wrong
- [docs/DECISIONS.md](docs/DECISIONS.md) and [docs/KNOWN_ISSUES.md](docs/KNOWN_ISSUES.md): why it is so, and what is not there
- [templates/openresty/README.md](templates/openresty/README.md): the site templates, and how to add a CMS
- [CONTRIBUTING.md](CONTRIBUTING.md): build, test and contribute
- [SECURITY.md](SECURITY.md): how to report a vulnerability
- [CHANGELOG.md](CHANGELOG.md): what changed in each release
- [Forum](https://a.cpalius.com/forum) and [Docs](https://a.cpalius.com/docs/): questions and discussion

## Contributing

Issues, ideas and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) first. If ACpalius is useful to you, a star helps other people find it.

## License

[MIT](LICENSE). All code and templates are written from scratch.
