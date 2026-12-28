# Adding a source panel to the server move

The server move (*Admin Area → Move a server*) reads sites from another server and
moves them in. Only the reading is specific to a panel. Everything after it (making
the site, unpacking the files as the site's user, loading the databases, progress,
skip, retry, cancel) is shared and does not change.

## The seam

A panel is one module in `crates/acpalius-core/src/migrate/<panel>.rs` plus one arm
in two `match` statements in `crates/acpalius-cli/src/server_import.rs`.

| Piece | Where | Pure? |
|---|---|---|
| Parsers: turn text from the old server into a `SourceSite` (domain, folder, PHP version, kind, database names) | `migrate/<panel>.rs` | yes, unit tested |
| `dump_command(name, login)`: the remote command that writes one database, gzipped, to its output | `migrate/<panel>.rs` | yes, unit tested |
| The commands that fetch that text (`ls`, `cat`, `plesk db ...`) | `Remote::<panel>()` in `server_import.rs` | no, needs SSH |
| `SourcePanel` variant, label, `as_str` | `migrate.rs` | yes |

What a reader must produce, per site:

```rust
SourceSite { domain, folder, php: Option<String>, kind, databases: Vec<String> }
```

`folder` is the project folder on the old server. It is packed with
`tar -C <folder> -cf - .` and unpacked into the new site. Laravel and Symfony
projects move whole, not just `public`.

## Rules every reader keeps

- What the old server says is input. Every domain, account, folder and database name
  passes a validator (`DomainName`, `is_account`, `is_source_database`, the plain-path
  check in `web_root`) before it goes into a command or a path.
- The old server is only read. The one exception is a dump file under `$HOME`, which
  `dump_command` removes before it exits.
- Passwords never reach a command line or a log: the SSH password goes through
  `SSHPASS`, a database password through `MYSQL_PWD` for one command.
- A site that cannot be read cleanly is left out of the list, not guessed.

## Steps for a new panel

1. Stand up the panel in a VM (WSL Ubuntu with systemd works for most) and make a
   WordPress site, a Laravel site, a static site and two databases on one site.
2. Write the parsers against files copied from that VM. Put the copies in the test
   as string constants.
3. Add the `SourcePanel` variant (`ALL`, `as_str`, `label`). The page and the daemon
   pick it up from `ALL`.
4. Add `Remote::<panel>()` and the two `match` arms (`sites`, and `dump_command` in
   `bring`).
5. Run `acpalius-cli server-import scan` against the VM, then run the fetch commands
   by hand and check the dump holds the data.
6. Only then list the panel in `MIGRATE.md` as working.

## Panels

| Panel | Status | What is known to read (from vendor documentation, not tried) |
|---|---|---|
| CloudPanel 2.5.4 | Done, tried as root on Ubuntu 24.04 | `/etc/nginx/sites-enabled/<domain>.conf` (`root`, `fastcgi_pass`), `/etc/php/*/fpm/pool.d/*.conf`, SQLite `/home/clp/htdocs/app/data/db.sq3`, `clpctl db:export` |
| cPanel | Written, **not tried on a server** | `/etc/userdatadomains`, `uapi` (`Mysql list_databases`, `LangPHP php_get_vhost_versions`), `/etc/proftpd/<user>`, `crontab -l`, `/etc/shadow`, `mysql.user`, `mysqldump`. To confirm: the `/etc/proftpd` line format |
| Plesk | Written, **not tried on a server** | `plesk db` (published `psadb` schema), `/etc/shadow`, `mysql.user`, `/etc/psa/private/secret_key`, `crontab -l`, `plesk db dump`. To confirm: `sys_users.home` of FTP accounts, `accounts.password` formats, `php_handler_id` names |
| DirectAdmin | To do | `/usr/local/directadmin/data/users/<user>/domains.list`, `/home/<user>/domains/<domain>/public_html`, databases by the `<user>_` prefix, `/usr/local/directadmin/conf/mysql.conf` |
| ISPConfig | To do | Its own database `dbispconfig`: `web_domain` (document root, PHP) and `web_database` |
| FTP / FTPS | Done, files only | no list; the person names the folder |

Not every panel allows a clean read as a site user. CloudPanel does not (its site
list is readable by root only), and the FTP move covers that case for files.
