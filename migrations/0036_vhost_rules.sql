-- Ready-made vhost settings (comma separated keys) and simple per-path rules
-- that the panel turns into vhost lines, so nobody has to edit the file.
ALTER TABLE sites ADD COLUMN vhost_options TEXT NOT NULL DEFAULT '';

CREATE TABLE site_rules (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    site_id INTEGER NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    kind    TEXT    NOT NULL CHECK (kind IN ('hide', 'deny', 'protect', 'ip_only', 'redirect')),
    path    TEXT    NOT NULL,
    value   TEXT    NOT NULL DEFAULT '',
    UNIQUE (site_id, kind, path, value)
);
