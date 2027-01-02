# Sites

## The list
On **Sites** you can search by domain or site user and filter by status, application and assigned user. Statuses: **Setting up, Running, Suspended, Failed**.

## New site
**Sites → New site**

| Field | Meaning |
|---|---|
| Domain | `example.com` |
| Site type | PHP, WordPress, static HTML, reverse proxy |
| Application | Web server rules for an application you upload yourself: Pure PHP, Laravel, Symfony, CPalius, WHMCS, OpenCart |
| Upstream address | Reverse proxy only; administrators only |
| Site user | Filled in from the domain (`google.com` → `google`); you can change it |
| Assigned user | The site manager who looks after it (optional) |
| PHP version | From the installed and enabled versions |
| Follows | Resource limits come from an [isolation profile](Isolation); a site manager's sites take the account's profile |
| Back up automatically every day | Ticked by default: daily backup, last five, on this server |
| Scan this site every day | Off by default: daily [malware scan](Backups-and-Scans) of this site |

**Application** does not install anything (installers are listed under Site type and on the [Applications](#applications) section):

| Choice | What the rules do |
|---|---|
| CPalius | Serves `public`, and serves the CMS page cache without running PHP |
| WHMCS | Closes `vendor`, `crons`, `attachments`, `downloads`, `templates_c` and `configuration.php`; friendly URLs. WHMCS also needs the ionCube Loader, which the panel does not install |
| OpenCart | Closes `system/storage` and template files; SEO URLs |

CPalius, WHMCS and OpenCart have **not yet been tried with the real applications**.

Each site gets its own Linux user, PHP-FPM service, systemd sandbox and web server configuration. Files live in `/home/<user>/htdocs/<domain>/`. A failed setup shows a **"Try setup again"** button.

## Site tabs

| Tab | Purpose |
|---|---|
| Dashboard | Live CPU and memory, this month's traffic, disk, database sizes |
| [Settings](Site-Settings) | Addresses, PHP, limits, copy, suspend, delete |
| [Vhost](Vhost-and-Folder-Rules) | (admin) Ready-made settings, folder rules, editing by hand |
| [Databases](Databases-and-Cache) | MariaDB / PostgreSQL |
| [Cache](Databases-and-Cache) | Redis, page cache, Varnish |
| [SSL/TLS](SSL-DNS-and-Cloudflare) | Certificates |
| [DNS](SSL-DNS-and-Cloudflare) | Cloudflare records |
| [Security](Security-and-Users) | Password protection, IP rules, hardening |
| [SSH/FTP](Files-SFTP-FTP) | Keys and FTP accounts |
| [File Manager](Files-SFTP-FTP) | Files in the browser |
| Cron Jobs | Below |
| [Backups](Backups-and-Scans) | Back up and restore |
| Logs | OpenResty access/error, PHP-FPM, PHP errors |

## WordPress
A WordPress site shows an **Install WordPress** card: title, admin name, password (generated and shown **once** if empty), e-mail, optional multisite. Afterwards **"Sign in to WordPress"** opens the admin without a password. A real scheduled task replaces WP-Cron.

**Back up and update** exports the database to `tmp/wp-before-update.sql`, then updates the core, plugins and themes. If something breaks, restore from that file or from a [backup](Backups-and-Scans).

## Applications
Joomla, Drupal, Laravel or Symfony are put on an empty PHP 8.3+ site with no setup wizard left open. **Not yet tried on a real server.**

## Cron jobs
**Simple** (the default): pick how often, paste the command. One command per line, up to 20; a crontab line keeps its own schedule. These are understood: `php script.php …` (also `artisan` and `bin/console`, with full paths inside the site), `curl` or `wget` calling an `http`/`https` address with its headers and form data, or the address alone. Redirections such as `>/dev/null 2>&1` are dropped, pipes and `$variables` are refused. The site's own PHP version is used, whatever version the line names. Headers and keys are kept out of unit files, the log and the page.

**Detailed**: task type, schedule and arguments one by one. **Run now**, **Pause**, last exit code and **Last output**.

## Logs
Newest lines last. Choose the number of lines, a plain-text filter, auto refresh and **Download .log**. **Clear** empties the chosen log and deletes its older rotated copies (needs the right to change the site).
