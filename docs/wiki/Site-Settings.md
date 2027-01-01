# Site settings

The **Settings** tab of a site.

## Domain settings
**Root directory**: the folder the web server serves (usually `public` for Laravel and Symfony).

## Addresses and maintenance
- **www**: leave it, send `www` to the bare domain, or the bare domain to `www`.
- **Extra domains**: one per line; visitors are sent on to this site. Another site's name is refused.
- **Maintenance**: visitors get a maintenance page (503).

## Copy this site (admin)
Enter a new domain. A new site with the same settings is created and the **files and databases are copied**. Use it for staging or to change a domain.

- WordPress gets its new database settings and address by itself.
- For other applications set a new password under Databases and put it in your configuration.
- To change a domain: copy, try it, switch DNS, delete the old site.

## Outgoing connections (admin)

| Choice | Behaviour |
|---|---|
| Allow all | Default |
| Allow all, log unusual ports | Blocks nothing; writes to the system log (`journalctl -k | grep acp-egress`) |
| Web and mail only | Everything but 53, 80, 443, 465, 587 is refused |

Watch with "log" for a while before blocking.

## PHP settings
Version, memory, execution time, upload size, input variables and additional directives from an allow-list. `php.ini` is not edited by hand.

## Resource limits
Limits are set on the [Isolation](Isolation) page; the card here shows them and links there. The disk limit needs `/home` mounted with quotas.

## Reset file permissions
Puts folders and files back to safe permissions.

## Suspend and delete
**Suspend site** keeps the files and takes the site offline. **Delete site** asks you to type the domain; it cannot be undone, so back up first.
