| `db:show:master-credentials` | No command. |# Command line: `acpalius-cli`

`acpalius-cli` is the shell tool of ACpalius. Run it **as root** on the server.
It does the same things the panel does, for scripts and for the day the panel
cannot be opened. Every command also answers `--help`.

```
acpalius-cli [--db PATH] [--socket PATH] <command>
```

Site users have no command line tool of their own: a site user can never reach
the panel or the daemon, by design. Everything a site owner does, they do in the
panel.

## Accounts

| Command | What it does |
|---|---|
| `acpalius-cli create-admin USER [--password-stdin]` | Creates a panel administrator. Asks for the password, or reads it from standard input. |
| `acpalius-cli users list` | Lists the accounts with their role and whether two-factor login is on. |
| `acpalius-cli users delete USER [--yes]` | Removes an account and its sessions. The last administrator cannot be removed. |
| `acpalius-cli reset-password USER [--password-stdin]` | Sets a new password and ends the account's sessions. |
| `acpalius-cli reset-2fa USER` | Turns the account's two-factor login off and ends its sessions. |
| `acpalius-cli setup-token` | Prints a new one-time token for the first-run page (`/setup?token=...`). Only while no account exists. |

## Sites

| Command | What it does |
|---|---|
| `acpalius-cli sites list` | Lists the sites with their user and status. |
| `acpalius-cli sites delete DOMAIN [--yes]` | Deletes a site with its files, database and Linux user. Asks first; `--yes` skips the question. |
| `acpalius-cli sites lets-encrypt DOMAIN [--no-www] [--dns] [--admin USER]` | Gets a Let's Encrypt certificate and installs it. It renews itself. By default the domain is proven with a file on port 80 and `www.DOMAIN` is included. `--dns` proves it with a TXT record in the administrator's connected Cloudflare account (needed behind Cloudflare's proxy). The administrator needs an e-mail address. |
| `acpalius-cli sites install-certificate DOMAIN --private-key FILE --certificate FILE` | Installs a certificate you already have. The certificate file may carry its chain. |
| `acpalius-cli import DOMAIN --files DIR [--sql FILE] [--php 8.3] [--memory 512]` | Makes a site from files and an SQL dump brought from another server. |

## Server

| Command | What it does |
|---|---|
| `acpalius-cli health` | Checks the daemon, `state.db`, the services and the disk. |
| `acpalius-cli doctor` | Looks for known breakages. Writes nothing. |
| `acpalius-cli repair [--auto] [--all --yes]` | Without a flag it only reports. `--auto` applies the fixes that cannot lose anything. `--all --yes` also writes every generated file again; hand edits are lost. |
| `acpalius-cli rebuild-all` | Writes every server and site file again from `state.db`. |
| `acpalius-cli update [--check] [--force] [--ref TAG]` | Brings the server to the newest version and runs the installer again. `--check` only says whether a newer version exists. `--ref v1.4.8` picks another tag or branch. |
| `acpalius-cli uninstall [--keep-data]` | Removes ACpalius. **Without `--keep-data` every site, every database, the backups stored on this server and the web server, PHP and database packages are deleted.** Asks for the server's name first. S3 and R2 backups are not touched. |
| `acpalius-cli upgrade-packages COMPONENT` | Upgrades the system packages of one component and restarts its services. Components: `php`, `openresty`, `mariadb`, `postgresql`, `redis`, `varnish`, `crowdsec`, `ftp`, `ssh`, `openssl`. |
| `acpalius-cli restart-stale` | Restarts the PHP of sites that still run a program an upgrade replaced. |
| `acpalius-cli integrity check` | Says which of the watched files that decide who has root changed. |
| `acpalius-cli integrity accept` | Takes the files as they are now as the right ones. |
| `acpalius-cli secret-key export` | Prints the key that stored secrets and backups depend on. Keep it somewhere safe, away from the server. |
| `acpalius-cli secret-key import [--replace]` | Reads a key from standard input and installs it. `--replace` swaps a different key and keeps the old one as `secret.key.old`. |

Two commands are used by the panel itself and are hidden from `--help`:
`server-import` (moving sites in from another server) and `confine` (running
backup programs so they can write only where they should).

## If you come from CloudPanel

CloudPanel's `clpctl` and `acpalius-cli` do not match one to one. This is where
each `clpctl` command went.

### Root commands

| `clpctl` | In ACpalius |
|---|---|
| `site:add:php`, `site:add:static`, `site:add:reverse-proxy` | In the panel: **Add site**. PHP, WordPress, static and reverse proxy sites exist. From files and a dump: `acpalius-cli import`. |
| `site:add:nodejs`, `site:add:python` | In the panel as a **reverse proxy** site that points at your application's port. ACpalius does not install Node.js or Python versions for you. |
| `site:delete` | `acpalius-cli sites delete DOMAIN` |
| `site:install:certificate` | `acpalius-cli sites install-certificate DOMAIN ...` |
| `lets-encrypt:install:certificate` | `acpalius-cli sites lets-encrypt DOMAIN` |
| `db:add`, `db:export`, `db:import` | In the panel: the site's **Databases** and **Backups** tabs. No command. |
| `db:show:master-credentials` | No command. ACpalius keeps no shared database login; each site has its own. |
| `user:add` | `acpalius-cli create-admin USER` for an administrator. Other roles are made in the panel. |
| `user:delete` | `acpalius-cli users delete USER` |
| `user:list` | `acpalius-cli users list` |
| `user:reset:password` | `acpalius-cli reset-password USER` |
| `user:disable:mfa` | `acpalius-cli reset-2fa USER` |
| `cloudflare:update:ips` | No command. The list of Cloudflare addresses comes with each release; update the panel to refresh it. |
| `cloudpanel:enable:basic-auth`, `cloudpanel:disable:basic-auth` | No command. Limit who can reach the panel with the firewall (**Security**). |
| `vhost-templates:list`, `vhost-templates:import`, `vhost-template:add`, `vhost-template:view`, `vhost-template:delete` | No templates. The vhost is generated for the kind of site; ready-made settings and folder rules are in the site's **Vhost** tab, and the file can still be edited by hand there. |

### Site user commands

| `clpctl` | In ACpalius |
|---|---|
| `db:export`, `db:import`, `db:show:credentials` | In the panel: the site's **Databases** tab. |
| `varnish-cache:purge` | In the panel: the site's **Cache** tab (Purge cache). |
| `system:permissions:reset` | No command. |
