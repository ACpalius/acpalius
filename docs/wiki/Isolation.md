# Isolation and resource limits

**Admin Area → Isolation** (administrators). Decides the most each site may take from the server.

## Profiles
A profile is a named set of limits, like a hosting plan. **Starter, Standard, Business and Performance** come with the panel; **Add profile** makes your own. A site follows a profile or has **limits of its own**. When changing a profile you can **Apply to the sites that follow it now**; otherwise they show as "behind its profile".

| Limit | Meaning |
|---|---|
| Memory, Processor | For everything the site runs together: PHP and scheduled tasks (processor 100 is one core) |
| Processes, PHP workers | How many may run at once |
| Disk, Files | Space and number of files (inodes) |
| Disk share, read/write | Disk speed; the share matters when sites compete |
| Transfer | Monthly traffic |
| Database connections, queries an hour | For the site's database users |

## Sites
Each site shows how close it is to its memory and process limits, and how often the kernel stopped it at a ceiling, killed a process for memory or held back its processor. Give a site that often hits a limit a bigger profile.

## Accounts
Each account has a **default profile** for new sites and a **budget** (total memory and disk). A site manager cannot pick a bigger profile than the one given. Administrators have no budget.

## When disk limits are not enforced
A warning appears when the disk of the sites is mounted without quotas. Use **Turn on disk quotas** on [Server health](Server-Health-and-Tools).
