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

The script, in order: installs the packages (OpenResty, PHP, MariaDB, PostgreSQL, Redis, Varnish, Pure-FTPd, CrowdSec, nftables), installs Rust under `/opt`, clones and builds the source in `/opt/acpalius-src`, installs and starts the services, and runs a health check (you create the first administrator in the browser). The first build takes 5 to 15 minutes. Everything is also logged to `/var/log/acpalius-install.log`.

### What you see at the end

The installer finishes with the panel address, in the same SSH session:

```text
 Open this address in your browser:
        https://203.0.113.10:8870
```

- Paste the address into your browser. No SSH tunnel is needed. The panel uses its own certificate until it has a domain, so the browser warns once: choose to continue.
- **The first page asks you to create the administrator:** choose your own user name and password. That page closes for good once the account exists, The address the installer prints ends in a one-time token and only that address opens the page; lost it? Run `sudo acpalius-cli setup-token` and open `/setup?token=` followed by the result.
- Want a ready-made account instead? Install with `--admin NAME`: the installer then generates a password, prints it and saves it in `/root/acpalius-admin.txt` (mode `0600`, root only).
- At every root SSH login a short reminder shows the panel address.
- Two-factor login can be turned on under *Security*.
- *Admin Area → Security* also has an option to let the server's `root` login sign in to the panel. It is off by default and **not recommended**: the root password is the key to the whole server, and it would then be typed into the panel.
- **Until the panel has a domain it serves HTTPS on port 8870 with a self-signed certificate.** Give it one soon: *Admin Area → Settings → Panel Access* (Let's Encrypt is built in). The panel then moves behind HTTPS and closes port 8870. The built-in firewall keeps port 8870 open while the panel has no domain, so turning it on cannot lock you out.
- If your provider has a network firewall, allow TCP 8870 (and 80 and 443 for sites). For the optional database manager allow 8871; for FTP allow 21 and 40000-40049.

### Options

```bash
sudo ./install-server.sh --minimal              # MariaDB and Redis only (no PostgreSQL, Varnish, CrowdSec)
sudo ./install-server.sh --php 8.4              # default PHP for new sites: 8.4
sudo ./install-server.sh --admin alice          # name of the first administrator (default: admin)
sudo ./install-server.sh --without-postgresql --without-varnish
sudo ./install-server.sh --without-redis --without-mariadb
sudo ./install-server.sh --without-phpmyadmin --without-ftp --without-maldet
sudo ./install-server.sh --branch v1.2.1        # a release (a branch needs --from-source)
sudo ./install-server.sh --help
```

With the remote one-liner:

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash -s -- --minimal --admin alice
```

If a package source for an optional component is unreachable, run it again with `--minimal` (or the matching `--without-…`) and add the component later.

### Install a specific release

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash -s -- --branch v1.2.1
```

## After installation

```bash
acpalius-cli health                  # daemon, state.db integrity, services, disk
acpalius-cli doctor                  # look for known breakages, writes nothing
acpalius-cli repair --auto           # fix what is safe to fix
acpalius-cli reset-password USER     # set a new panel password
acpalius-cli rebuild-all             # regenerate every config from state.db
acpalius-cli create-admin NAME       # new administrator (asks for the password)
acpalius-cli reset-2fa USER          # turn two-factor login off for a locked-out user
systemctl status acpalius-daemon acpalius-web
journalctl -u acpalius-daemon -u acpalius-web -e
```

If you installed with `--admin`, save the password, then delete it from `/root/acpalius-admin.txt` if you like. Two-factor login is off until you turn it on in the panel under *Security*.

## Upgrade

On the server, run:

```bash
sudo acpalius-cli update
```

It remembers the options of your install, pulls the new source, rebuilds and restarts the services. Running the install command again does the same. Your data (`/var/lib/acpalius/state.db`) and sites are kept, and no second administrator is created.

## Disk quotas

Per-site disk limits need `/home` to be mounted with `usrquota`. Without it, sites are still created, limits are not enforced, and the administrator gets a one-time warning.

## Uninstall

Not recommended on a production server. To reset a test server, reinstall the operating system.

## Troubleshooting

- The installer log is `/var/log/acpalius-install.log`.
- `journalctl -u acpalius-daemon -e` and `journalctl -u acpalius-web -e` show the services' logs.
- "systemd is not running": ACpalius needs a real server or VM with systemd (not a plain container). On WSL, enable `systemd=true` in `/etc/wsl.conf`.
- Panel does not open: allow TCP 8870 in your provider's firewall; check `acpalius-cli health` and `ss -ltnp | grep 8870` on the server.
- Cannot sign in: run `acpalius-cli create-admin NAME` as root, or `acpalius-cli health` to see whether the panel runs.
- Forum and help: <https://www.cpalius.com/tr/forums/forum/acpalius>

## First steps in the panel

1. **Panel domain and HTTPS:** *Admin Area → Settings → Panel Access*. Enter a domain whose A record points at the server and press the SSL button. The panel moves behind HTTPS and port 8870 closes.
2. **Connect Cloudflare** (optional): create an API token with *Zone → Zone → Read*, *Zone → DNS → Edit*. If you restrict it by IP address, allow the server's IPv4 address.
3. **Create a site:** *Sites → Add site*, pick the type (PHP, WordPress, static, reverse proxy).
4. **Database manager** (optional): *Admin Area → Database engines*, choose Adminer or phpMyAdmin and turn it on. A site's *Databases* tab then signs you in with one click. It listens on port 8871 in plain HTTP until the panel has HTTPS.
5. **FTP** (optional): *Admin Area → Settings → FTP server*, then add accounts under a site's *SSH/FTP* tab. SFTP with SSH keys is always available.
