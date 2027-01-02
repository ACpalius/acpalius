# Server health, setup and tools

**Admin Area → Tools** (administrators). Nothing here runs by itself.

## Server health
Server information (hostname, IP address, nameservers, operating system, architecture, uptime, load, number of sites), the processor and memory and disk totals are listed on the page. **Force an IP reputation check** asks the public blocklists about the server's IPv4 address and links to each of them; nothing is asked until you press it.

Its own entry in the side menu. Processor, memory, swap and disk as they are now, uptime and hardware, graphs of processor, memory, disk I/O, network and load (15 minutes to 24 hours), the busiest sites and the state of the system services.

## Server setup
Scans the server for missing or wrong settings: two-factor login of administrators, panel domain, firewall, malware scan (including a failed last nightly scan), database manager, root sign-in, Let's Encrypt test mode, notification channel, backups and an off-server copy, HTTPS and PHP versions of the sites, disk quotas, hostname, full disk, swap, pending restart and updates.

Each item links to where it is fixed. Swap and disk quotas are turned on with one button. The score shows on the dashboard. A first-run window offers the recommended settings; **Do not show again** closes it.

## Updates
Opened from the small plug icon at the bottom of the side menu, or from Tools. Two tabs: **ACpalius** (the panel and its release notes) and **Services and packages**.

The panel, the services it uses (PHP, OpenResty, MariaDB, PostgreSQL, Redis, Varnish, CrowdSec, Pure-FTPd, OpenSSH, OpenSSL) and the operating system are checked and updated separately.

- The server looks for news once a day and notifies you; nothing is installed until you press the button.
- If a new panel release does not show yet, press the check button (the panel asks on its own every 6 hours).
- A progress bar, the stage and the live log are shown. If the new version does not start, the old one returns.
- **Release notes** shows what each version brought.
- Where automatic security updates are on, the sites' PHP repository is covered.
- Rebuilding site configuration after an update is only a note on the Events page.

## Clean up
Removes what you tick: journal entries older than 7 days, package downloads, rotated logs older than 30 days, temporary files older than 3 days, old crash reports, unfetched backup downloads. Sizes are shown first. Sites, databases, backups and the panel's data are never touched.

## Others
[Isolation](Isolation) · [Move a server](Server-Move) · [Backups](Backups-and-Scans)
