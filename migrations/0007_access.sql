-- Panel roles. Accounts made before this, and by the CLI, are administrators.
ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'admin'
    CHECK (role IN ('admin', 'site_manager'));

-- The sites a site manager may see.
CREATE TABLE user_sites (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    site_id INTEGER NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, site_id)
);

-- HTTP Basic Auth of a site. password_hash is a crypt(3) string, never the
-- password.
ALTER TABLE sites ADD COLUMN basic_auth_enabled INTEGER NOT NULL DEFAULT 0
    CHECK (basic_auth_enabled IN (0, 1));

CREATE TABLE site_auth_users (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    site_id       INTEGER NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    username      TEXT    NOT NULL,
    password_hash TEXT    NOT NULL,
    UNIQUE (site_id, username)
);

CREATE TABLE site_ip_rules (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    site_id INTEGER NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    action  TEXT    NOT NULL CHECK (action IN ('allow', 'deny')),
    network TEXT    NOT NULL,
    UNIQUE (site_id, network)
);

-- Path prefixes Varnish never caches, one per line. sites.varnish_enabled says
-- if it is used at all.
ALTER TABLE sites ADD COLUMN varnish_exclude TEXT NOT NULL DEFAULT '';
