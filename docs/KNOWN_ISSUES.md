# Known issues

What has been seen or not yet tried, so nobody is surprised.

## Not yet used against the real service

- Backups to Amazon S3 and Cloudflare R2
- Let's Encrypt for sites and for the panel on a public domain
- Linux Malware Detect on a server with real sites
- Installing extra PHP versions and the ionCube Loader
- FTP with desktop clients
- arm64 servers

Please try these on a test server first and [report](https://github.com/ACpalius/acpalius/issues/new/choose) what you see.

## Not built

- Importers for cPanel, Plesk and DirectAdmin. Only CloudPanel has one, and it
  has not been tried against a real CloudPanel yet. See [MIGRATE.md](MIGRATE.md).
- A hosted demo. `cargo build --features demo` gives a read-only panel to host.

## Limits

- Disk limits of sites are enforced only when `/home` is mounted with quotas
  (`usrquota` on ext4, `uquota` on XFS).
- The firewall's one-minute confirmation covers turning it on and changing its
  rules as a whole, not opening or closing a single port.
- A vhost edited by hand stays as written; per-site hardening is still added to it.
- A copied site gets new database passwords. WordPress is rewired by itself;
  other applications need the password set and put into their settings.
- Outgoing connection rules filter by port, not by destination.
- Redis-enabled sites run two small Redis servers, one for the cache and one for
  sessions.
