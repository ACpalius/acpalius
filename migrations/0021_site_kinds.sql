-- What a site is. `framework` stays for PHP sites; a static site and a reverse
-- proxy run no PHP at all. A column of its own, because SQLite cannot widen
-- the CHECK of `framework` without rebuilding `sites`, which every other
-- table points to.
ALTER TABLE sites ADD COLUMN kind TEXT NOT NULL DEFAULT 'php'
    CHECK (kind IN ('php', 'wordpress', 'static', 'proxy'));
-- Where a reverse proxy sends requests: `http(s)://host[:port]`.
ALTER TABLE sites ADD COLUMN proxy_upstream TEXT;

-- A WordPress that the panel installed. The daemon writes it when WP-CLI is
-- done, so the page knows not to offer the installation again.
CREATE TABLE site_wordpress (
    site_id      INTEGER PRIMARY KEY REFERENCES sites (id) ON DELETE CASCADE,
    installed_at TEXT    NOT NULL DEFAULT CURRENT_TIMESTAMP
);
