-- Where a person can be reached, and the account Let's Encrypt knows them by.
ALTER TABLE users ADD COLUMN email TEXT NOT NULL DEFAULT '';

-- One ACME account per panel account and per directory (staging keys are
-- not valid in production). The key is sealed by the daemon.
CREATE TABLE acme_accounts (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    server  TEXT    NOT NULL,
    email   TEXT    NOT NULL,
    key_enc TEXT    NOT NULL,
    kid     TEXT    NOT NULL,
    PRIMARY KEY (user_id, server)
);

-- How a site's Let's Encrypt certificate was asked for, so it can be renewed
-- the same way, by the same person's account.
CREATE TABLE site_acme (
    site_id      INTEGER PRIMARY KEY REFERENCES sites (id) ON DELETE CASCADE,
    user_id      INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    method       TEXT    NOT NULL,
    include_www  INTEGER NOT NULL DEFAULT 0,
    wildcard     INTEGER NOT NULL DEFAULT 0,
    last_attempt INTEGER NOT NULL DEFAULT 0,
    last_error   TEXT    NOT NULL DEFAULT ''
);
