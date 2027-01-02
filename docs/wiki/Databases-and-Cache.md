# Databases and cache

## Create a database
**Databases** tab → engine (MariaDB / PostgreSQL), name, user (empty = same as the name), password (empty = generated). The password is shown **once**. A database user reaches only its own database. Host: `localhost`.

Deleting asks for the database name.

## Database users
The tab is managed by user. **Add database user** gives a database another user (MariaDB only), each with its own password and **read and write** or **read only** access. **Click a user name** to change them (an empty password stays as it is). After changing a password, update your application.

Copying a site does not copy the extra users.

## Database manager
Choose Adminer or phpMyAdmin under **Admin Area → Databases**. **"Open the database manager"** on a site signs in to that database only, without a password or a further question. It is reached over HTTPS only (8871), by signed-in administrators; without a panel domain it uses the panel's own certificate. It switches itself off after 30 minutes without a visit; the button on a site starts it again with the same tool. If it was closed by hand, an administrator’s click on that button turns it back on.

## Redis
**Cache** tab → "Run Redis for this site". Two private sockets, no TCP port:

| Socket | Use |
|---|---|
| `/run/acpalius-redis/<user>/redis.sock` | Cache; old entries are evicted when full |
| `/run/acpalius-sessions/<user>/redis.sock` | Sessions; nothing is evicted, saved once a minute |

No password: only the site's user can open the socket. **Flush cache** deletes every key. Point your application's session store at the second socket.

## Memcached
On by default for PHP sites, with 64 MB. One private socket, `/run/acpalius-memcached/<user>/memcached.sock`, no TCP port, no password. Change the memory or turn it off on the **Cache** tab.

A site whose account has a memory ceiling is not switched on by itself, so the ceiling is never used up unasked. A server set up with `--without-redis` has no Memcached.

Your application does not use it until you give it the socket path.

## CPalius CMF
| Setting | Value |
|---|---|
| Redis host | `/run/acpalius-redis/<user>/redis.sock`, port `6379` (ignored for a socket) |
| Memcached host | `/run/acpalius-memcached/<user>/memcached.sock` |
| Varnish address | `http://127.0.0.1:6081/` (answers status checks only) |

PageSpeed (`ngx_pagespeed`) is not available; leave that option off.

## Page cache
Finished pages are kept briefly by the web server, so the site answers much faster. Requests with a query string, visitors with session or cart cookies and admin paths are never cached. **Purge** after changing content. `X-Cache: HIT` shows it works.

## Static HTML cache
For sites whose visitors do not sign in (company and brochure sites). PHP sites only; plain static files are already served from disk. **Cache** tab → **Static HTML**.

- A page is built once and then served without running PHP, for the number of days you set (up to 365).
- Put paths that must stay live (contact form, search) in **excluded paths**, one per line.
- Visitors with a session, sign-in or cart cookie, POST requests, admin paths and query strings are not cached. Tracking parameters (`utm_*`, `fbclid`, `gclid`) are ignored.
- The application's own `Cache-Control` is ignored and `Set-Cookie` is removed from cached pages.
- **Purge** after changing content, then **Warm the cache**: the server reads `sitemap.xml` and visits up to 2000 pages so the first visitor gets a ready page. Warming does not work on a site that accepts Cloudflare addresses only.

## Varnish
Per site when installed; Varnish runs only while at least one site uses it; list paths never to cache, one per line.
