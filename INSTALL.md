# ACpalius installation guide

**English** · [Türkçe](KURULUM.md)

ACpalius installs with one command. You do not have to prepare anything by hand.

## Requirements

| | |
|---|---|
| Operating system | A **blank** Ubuntu 24.04 LTS server (amd64 or arm64). nginx and Apache must not be running. |
| Access | `root` (or `sudo`) over SSH |
| Disk | At least 6 GB free (the first build needs room) |
| Memory | 2 GB recommended. With less, the installer makes a temporary 3 GB swap file and removes it afterwards. |
| Network | Internet access from the server (apt, GitHub, crates.io) |

## Install

Connect to the server with SSH and run:

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash
```

The script, in order: installs the packages (OpenResty, PHP, MariaDB, PostgreSQL, Redis, Varnish, CrowdSec, nftables), installs Rust under `/opt`, clones and builds the source in `/opt/acpalius-src`, installs and starts the services, creates the first administrator, and runs a health check. The first build takes 5 to 15 minutes. Everything is also logged to `/var/log/acpalius-install.log`.

### What you see at the end

The installer finishes with the details you need, in the same SSH session:

```text
 1. On YOUR computer, open an SSH tunnel to this server:
        ssh -L 8870:127.0.0.1:8870 root@203.0.113.10
 2. Then open this address in your browser:
        http://127.0.0.1:8870
 3. Sign in:
        user:      admin
        password:  (a random 20 character password)
```

- The same details are saved in `/root/acpalius-admin.txt` (mode `0600`, root only).
- At every root SSH login a short reminder shows the panel address, the tunnel command and where the sign-in details are (never the password).
- If your SSH port is not 22, the tunnel command already contains `-p <port>`.
- The panel listens on `127.0.0.1:8870` only, so nothing is exposed until you choose. To give it a domain with HTTPS: *Admin Area → Settings → Panel Access* (Let's Encrypt is built in).

### Options

```bash
sudo ./install-server.sh --minimal              # MariaDB and Redis only (no PostgreSQL, Varnish, CrowdSec)
sudo ./install-server.sh --php 8.4              # default PHP for new sites: 8.4
sudo ./install-server.sh --admin alice          # name of the first administrator (default: admin)
sudo ./install-server.sh --without-postgresql --without-varnish
sudo ./install-server.sh --without-redis --without-mariadb
sudo ./install-server.sh --branch main          # another branch or tag
sudo ./install-server.sh --help
```

With the remote one-liner:

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash -s -- --minimal --admin alice
```

If a package source for an optional component is unreachable, run it again with `--minimal` (or the matching `--without-…`) and add the component later.

### Install a specific release

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/v1.0.0/install-server.sh | sudo bash -s -- --branch v1.0.0
```

## After installation

```bash
acpalius-cli health                  # daemon, state.db integrity, services, disk
acpalius-cli rebuild-all             # regenerate every config from state.db
acpalius-cli create-admin NAME       # new administrator (asks for the password)
acpalius-cli reset-2fa USER          # turn two-factor login off for a locked-out user
systemctl status acpalius-daemon acpalius-web
journalctl -u acpalius-daemon -u acpalius-web -e
```

Save the password, then delete it from `/root/acpalius-admin.txt` if you like. Two-factor login is off until you turn it on in the panel under *Security*.

## Upgrade

Run the same install command again. It pulls the new source, rebuilds and restarts the services. Your data (`/var/lib/acpalius/state.db`) and sites are kept, and no second administrator is created.

## Disk quotas

Per-site disk limits need `/home` to be mounted with `usrquota`. Without it, sites are still created, limits are not enforced, and the administrator gets a one-time warning.

## Uninstall

Not recommended on a production server. To reset a test server, reinstall the operating system.

## Troubleshooting

- The installer log is `/var/log/acpalius-install.log`.
- `journalctl -u acpalius-daemon -e` and `journalctl -u acpalius-web -e` show the services' logs.
- "systemd is not running": ACpalius needs a real server or VM with systemd (not a plain container). On WSL, enable `systemd=true` in `/etc/wsl.conf`.
- Cannot sign in: run `acpalius-cli create-admin NAME` as root, or `acpalius-cli health` to see whether the panel runs.
- Forum and help: <https://www.cpalius.com/tr/forums/forum/acpalius>
