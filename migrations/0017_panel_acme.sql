-- The panel's own Let's Encrypt certificate: how it was asked for (so it can be
-- renewed the same way, by the same administrator's account) and the
-- certificate itself, so the panel's files can be written again from here.
-- There is at most one row; the key is sealed by the daemon.
CREATE TABLE panel_acme (
    id           INTEGER PRIMARY KEY CHECK (id = 1),
    user_id      INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    method       TEXT    NOT NULL CHECK (method IN ('http', 'dns')),
    domain       TEXT    NOT NULL,
    chain_pem    TEXT    NOT NULL,
    key_enc      TEXT    NOT NULL,
    not_after    INTEGER NOT NULL,
    last_attempt INTEGER NOT NULL DEFAULT 0,
    last_error   TEXT    NOT NULL DEFAULT ''
);
