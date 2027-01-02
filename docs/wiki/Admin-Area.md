# Admin Area

Administrators only.

## Components
- **Overview:** system services (start, stop, restart, reload). The panel's own services can only be restarted. Graphs are on the dashboard and on **Server health**.
- **Service settings:** PHP (ready-made profiles: maximum security, balanced, maximum performance; modules; directives; install and remove versions), MariaDB, PostgreSQL, Redis, OpenResty. Every field is range-checked; raw configuration files are not edited. "Back to defaults" is there. PostgreSQL and Varnish are not part of a new installation: one button on this page installs either, and the panel restarts when it is done.
- **Restart server:** *graceful restart* (use this normally) or *hard reset* (unwritten data can be lost).

## Server health, Backups, Isolation
Each has its own menu entry: [Server health](Server-Health-and-Tools) · [Backups](Backups-and-Scans) · [Isolation](Isolation). [Updates](Server-Health-and-Tools) (the panel, the services and Ubuntu packages) open from the plug icon at the bottom of the menu. Resource plans are the profiles on the Isolation page.

Update and server-move logs are not shown when a page opens. They are listed as a history; click an entry to read it in a window, where you can download or delete it.

## Tools
[Server setup, clean up](Server-Health-and-Tools) · [Move a server](Server-Move)

## Databases
Performance profile (low memory / balanced / high traffic) and the database manager.

## Users and roles
See [Security and users](Security-and-Users).

## Events
The bell at the top opens the last 5 events; **See all** goes to the page.

Tabs on one page: system events, audit log (export as CSV), background tasks. Click a line for its details. A repeated warning is one row with a count; **Mark as solved** greys the earlier ones and a new occurrence shows as a new problem.

## Security
- **Firewall (nftables):** protection level (basic, medium, maximum, custom), ping, SYN flood protection, SSH rate limit, rules and ports.
- **CrowdSec:** its firewall bouncer drops the banned addresses. Ban duration, watched logs, detection packages, networks never banned, ban by hand / lift a ban, turn CrowdSec on and off, **search an address** (see whether it is banned, lift the ban, add it to the never-ban list). A signed-in administrator's address is not banned.
- **Root sign-in:** off, and not recommended.
- **Two-factor login** and **API keys**.

## Settings
**Server identity** (server name (hostname), which is also the panel's domain, its SSL, and the time zone), server IP addresses, FTP server, Let's Encrypt test mode, **notifications** (Telegram, Discord, webhook, SMTP, ntfy) with "Send test", **DNS servers** (Cloudflare, Google, Quad9 or your own; undone when nothing answers).

With SMTP set up, **site owners** are e-mailed about their own sites: a certificate that could not be renewed or ends within 14 days, a disk or transfer limit at 90% or reached, files the scan flags. Each warning is sent once; a site with no owner address is reported to the administrator.
