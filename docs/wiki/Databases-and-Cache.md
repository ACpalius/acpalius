# Databases and cache

## Create a database
**Databases** tab → engine (MariaDB / PostgreSQL), name, user (empty = same as the name), password (empty = generated). The password is shown **once**. Every database has its own user that reaches only that database. Host: `localhost`.

Forgot it? Set a **New password** and update your application. Deleting asks for the database name.

## Database manager
Choose Adminer or phpMyAdmin under **Admin Area → Database engines**. **"Open the database manager"** on a site signs in to that database only, without a password. It runs on its own port over plain HTTP until the panel has a domain with HTTPS, and switches itself off after 30 minutes without a visit.

## Redis
**Cache** tab → "Run Redis for this site". Two private sockets, no TCP port:

| Socket | Use |
|---|---|
| `/run/acpalius-redis/<user>/redis.sock` | Cache; old entries are evicted when full |
| `/run/acpalius-sessions/<user>/redis.sock` | Sessions; nothing is evicted, saved once a minute |

No password: only the site's user can open the socket. **Flush cache** deletes every key. Point your application's session store at the second socket.

## Page cache
Finished pages are kept briefly by the web server, so the site answers much faster. Requests with a query string, visitors with session or cart cookies and admin paths are never cached. **Purge** after changing content. `X-Cache: HIT` shows it works.

## Varnish
Per site when installed; list paths never to cache, one per line.
