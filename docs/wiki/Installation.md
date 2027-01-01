# Installation

## Requirements

- A **blank** Ubuntu 24.04 LTS server (amd64 or arm64). nginx and Apache must not be running.
- root access over SSH.
- 6 GB free disk at least; 2 GB memory recommended (with less, a temporary swap file is made).

## One command

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash
```

The first install takes 5 to 15 minutes and is logged to `/var/log/acpalius-install.log`. At the end it prints:

```text
https://SERVER-IP:8870/setup?token=...
```

The panel uses its own certificate, so the browser warns once.

## The administrator

Open that address and choose your own user name and a password of 12 to 256 characters. The page closes for good once the account exists, and the link stops working after one hour. Lost the address?

```bash
sudo acpalius-cli setup-token      # append the result to /setup?token=
```

## Options

| Option | Meaning |
|---|---|
| `--public-ip A.B.C.D` | Sets the public address by hand on a server behind NAT |
| `--minimal` | MariaDB and Redis only |
| `--php 8.4` | Default PHP for new sites |
| `--admin NAME` | Ready-made administrator; password saved in `/root/acpalius-admin.txt` |
| `--without-postgresql`, `--without-varnish`, `--without-redis`, `--without-mariadb` | Skip that component |
| `--without-phpmyadmin`, `--without-ftp`, `--without-maldet` | Skip that tool |
| `--branch v1.4.20` | A specific release |

With the remote command: `... | sudo bash -s -- --minimal`

## Ports

| Port | Use |
|---|---|
| 8870 | Panel (until it has a domain) |
| 80, 443 | Sites |
| 8871 | Database manager (optional) |
| 21, 40000–40049 | FTP (optional) |

## Removing

```bash
sudo acpalius-cli uninstall              # panel, every site and database, installed packages
sudo acpalius-cli uninstall --keep-data  # the panel only
```

Deleted sites cannot be brought back; back up first.
