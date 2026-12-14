-- One row per database of a site. The panel marks rows; the daemon makes the
-- server match them. password_hash is the engine's own verifier, never the
-- password: a MariaDB hash or a PostgreSQL SCRAM-SHA-256 string.
CREATE TABLE databases (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    site_id       INTEGER NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    engine        TEXT    NOT NULL CHECK (engine IN ('mariadb', 'postgresql')),
    db_name       TEXT    NOT NULL,
    db_user       TEXT    NOT NULL,
    password_hash TEXT    NOT NULL,
    status        TEXT    NOT NULL DEFAULT 'pending'
                  CHECK (status IN ('pending', 'active', 'failed', 'deleting')),
    created_at    TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    UNIQUE (engine, db_name)
);

-- maxmemory of the site's own Redis; sites.redis_enabled says if it runs.
ALTER TABLE sites ADD COLUMN redis_memory_mb INTEGER NOT NULL DEFAULT 64
    CHECK (redis_memory_mb BETWEEN 16 AND 4096);
