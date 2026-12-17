# Admin Area

Administrators only.

## Instance
- **Overview:** system services (start, stop, restart, reload). The panel's own services can only be restarted. Live graphs and processes are on the dashboard.
- **Service settings:** PHP (ready-made profiles: maximum security, balanced, maximum performance; modules; directives; install and remove versions), MariaDB, PostgreSQL, Redis, OpenResty. Every field is range-checked; raw configuration files are not edited. "Back to defaults" is there.
- **Update:** installed version, check, **Update now**, log of the last update. If the new version does not start, the old one returns.

## Database engines
Performance profile (low memory / balanced / high traffic) and the database manager.

## Users and roles
See [Security and users](Security-and-Users).

## Events
Audit log (export as CSV), background tasks, system events.

## Backups
See [Backups](Backups-and-Scans).

## Security
- **Firewall (nftables):** protection level (basic, medium, maximum, custom), ping, SYN flood protection, SSH rate limit, rules and ports.
- **CrowdSec:** ban duration, watched logs, detection packages, networks never banned, ban by hand / lift a ban. A signed-in administrator's address is not banned.
- **Root sign-in:** off, and not recommended.
- **Two-factor login** and **API keys**.

## Settings
Hostname and time zone, server IP addresses, panel domain and SSL, FTP server, Let's Encrypt test mode, **notifications** (Telegram, Discord, webhook, SMTP, ntfy) with "Send test".

## Move a server
Enter an old CloudPanel server's address, SSH port, user and password, confirm its key, list the sites and move the ticked ones with their files and databases. The password is not stored. A progress bar follows each step; a site can be skipped or retried, and the move cancelled. Not yet tried against a real CloudPanel: check the sites before changing DNS.
