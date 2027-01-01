# Known issues

What has been seen or not yet tried, so nobody is surprised.

## Not yet used against the real service

- Backups to Amazon S3 and Cloudflare R2
- Let's Encrypt for sites and for the panel on a public domain
- Linux Malware Detect on a server with real sites
- Installing extra PHP versions and the ionCube Loader
- FTP with desktop clients
- arm64 servers
- The automatic PHP security updates
- A certificate for a site behind Cloudflare's proxy
- Reading CloudPanel's database users and password hashes during a server move
- Extra database users on MariaDB
- Moving from cPanel or Plesk
- The CPalius, WHMCS and OpenCart web server rules with the real applications on OpenResty
- The application store (Joomla, Drupal, Laravel, Symfony)
- The panel's own HTTPS before it has a domain, and "Get certificate" for its name
- The sandboxed malware scan: Linux Malware Detect may need to write somewhere the sandbox does not allow

Please try these on a test server first and [report](https://github.com/ACpalius/acpalius/issues/new/choose) what you see.

## Not built

- An importer for DirectAdmin. The cPanel and Plesk ones are not yet tried on a real server. See [MIGRATE.md](MIGRATE.md).
- A hosted demo. `cargo build --features demo` gives a read-only panel to host.

## Limits

- The application store has no SMF, MyBB or ProcessWire: they only offer a web
  wizard. Drupal, Laravel and Symfony come from Packagist, held to one major
  version but not to an exact one.
- On PHP sites the web server does not run PHP from `images/` and
  `sites/*/files/`. Other upload folders of an application are not covered.
- Prebuilt releases are signed from 1.4.1 on. An installer older than that, and
  `--from-source`, still build from source over HTTPS.
- The ionCube Loader is downloaded from ionCube over HTTPS without a checksum of
  its own. It stays off until an administrator turns it on.
- The ACME code depends on a version of `crypto-bigint` with a published timing
  advisory (RUSTSEC-2026-0387); the fix needs a newer `p256`.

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
- PHP sites also run their own Memcached (64 MB at most) by default. On a small
  server with many sites, turn it off where it is not used.
