# Runbook

When something is wrong, on the server, as root.

## First look

```bash
sudo acpalius-cli doctor    # looks for known breakages, writes nothing
sudo acpalius-cli repair    # says what it would fix
sudo acpalius-cli repair --auto
```

`repair --all --yes` writes every generated file again; hand edits are lost.

## The panel does not open

```bash
systemctl status acpalius-web acpalius-daemon openresty
journalctl -u acpalius-web -u acpalius-daemon -n 100 --no-pager
```

With a panel domain the panel listens on loopback only. If DNS or the certificate
broke, reach it through an SSH tunnel: `ssh -L 8870:127.0.0.1:8870 root@server`,
then open `http://127.0.0.1:8870`.

## Locked out of an account

```bash
sudo acpalius-cli reset-password NAME
sudo acpalius-cli reset-2fa NAME
sudo acpalius-cli setup-token     # only while no account exists
```

## Locked out by the firewall

A change that is not confirmed is taken back after a minute. From the provider's
console: `sudo nft flush ruleset`, then turn the firewall on again in the panel.

## An update went wrong

The installer puts the previous programs and database back by itself when the new
version does not start. The log of a panel-started update:

```bash
journalctl -u acpalius-update -n 200 --no-pager
```

Every run of the installer, `acpalius-cli update` and `acpalius-cli update --force`
included, first copies the running programs, the two service files and
`state.db` (with its side files) to `/var/lib/acpalius-previous`. If the new
version does not start, it puts them back and starts the old one, because an
older program cannot open a newer database. That copy is only the last one: it
is replaced by the next update, and it does not cover site files or site
databases. Take a backup from *Admin Area → Backups* before a big update.

To go back by hand after a successful update that you regret, stop the services,
copy the files from `/var/lib/acpalius-previous` back (programs to
`/usr/local/sbin` and `/usr/local/bin`, `db/state.db*` to `/var/lib/acpalius`),
and start `acpalius-daemon` and `acpalius-web` again. Do it soon: sites and
settings changed after the update are not in that database.

## "System files changed"

`acpalius-cli integrity check` names them. If the change was yours (a package
update, a new SSH setting), run `acpalius-cli integrity accept`. If it was not,
treat the server as broken into: take it offline and restore from a backup onto
a new one.

## A site cannot reach a service

With outgoing connections set to *Web and mail only*, other ports are refused.
`journalctl -k | grep acp-egress` shows which. Switch the site to *log unusual
ports* under *Settings*, or `nft delete table inet acpalius_egress` in an
emergency (it returns with the next change to a limited site).

## Keep a copy of

`/etc/acpalius/secret.key` and `/var/lib/acpalius/state.db`. Without the key,
stored secrets and encrypted backups cannot be opened.

Keep a copy of the key away from the server, once, right after installing:

```bash
sudo acpalius-cli secret-key export
```

On a rebuilt server put it back before restoring anything (it reads the key
from standard input):

```bash
sudo acpalius-cli secret-key import --replace
```
