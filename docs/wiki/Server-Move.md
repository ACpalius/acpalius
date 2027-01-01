# Moving a server

**Admin Area → Tools → Move a server.** Brings the sites of another server here with their files and databases. The old server is only read, apart from a temporary database dump that is removed once sent.

## Source panel

| Source | Sign in as | What comes over | State |
|---|---|---|---|
| CloudPanel | `root` | Sites, files, PHP version, databases | Reading side tried on CloudPanel 2.5.4 / Ubuntu 24.04 |
| cPanel | `root` | Sites, MariaDB databases, customer and FTP accounts, cron | **Not tried** on a real server |
| Plesk | `root` | Sites, MariaDB databases, customer and FTP accounts, cron | **Not tried** on a real server |
| FTP / FTPS | FTP account | Files of one site; no database | |

Details per panel: [Migration guide](https://github.com/ACpalius/acpalius/blob/main/docs/MIGRATE.md).

## Before you start

- Install the **PHP versions** the sites use (Components → Service settings). A site on a missing version is not moved.
- The old server's SSH port must be open to the new server's address. Check the provider's own firewall too (Contabo has one, for example).
- SSH must let root sign in with a password.
- Test the connection from the new server:

```bash
timeout 10 bash -c '</dev/tcp/OLD-IP/22' && echo OPEN || echo UNREACHABLE
```

## Steps

1. Enter the address, SSH port, user and password, then **Connect**.
2. Compare the server key shown with the old server's, then **It is right, list the sites**.
3. Reading runs as its own task with a progress bar, elapsed time and a live log. A failure is shown in full.
4. Tick the sites. Where no database was found you can type its name.
5. **Move the ticked sites.** A site can be skipped, a failed one retried, the move cancelled. Moved sites stay.

The password is not stored. Only the ticked sites are moved.

## History
Earlier moves are listed under the form; open an entry to read, download or delete its log.

## Databases and application settings

- Database name, user name and password **stay the same** when the names are free on this server. Otherwise new names are made and the log says so.
- New settings, when there are any, are written to the site's `tmp/new-database.txt`. WordPress, `.env` projects and Symfony's `DATABASE_URL` (`.env.local`, `.env`) are updated for you. If the log says "put the new database settings into the application", do it by hand.
- From cPanel and Plesk, redirects and closed files in `.htaccess` become [folder rules](Vhost-and-Folder-Rules); lines not understood are listed in the log. CloudPanel runs nginx, so its `.htaccess` is not read.

## After the move

1. Try every site through your own computer's `hosts` file.
2. Check the root directory (`public`) of Laravel and Symfony sites.
3. Switch DNS, then get the [certificate](SSL-DNS-and-Cloudflare).

Mail, DNS records, SSL certificates, extra PHP settings and PostgreSQL are not moved.
