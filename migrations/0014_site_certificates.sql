-- The certificate a site is served with. The chain is public; the private key
-- is sealed by the daemon (ChaCha20-Poly1305) and only the daemon opens it.
CREATE TABLE site_certificates (
    site_id      INTEGER PRIMARY KEY REFERENCES sites (id) ON DELETE CASCADE,
    -- 'manual' for now; the automatic kinds come with their own stages.
    source       TEXT    NOT NULL,
    chain_pem    TEXT    NOT NULL,
    key_enc      TEXT    NOT NULL,
    issuer       TEXT    NOT NULL DEFAULT '',
    fingerprint  TEXT    NOT NULL,
    not_before   INTEGER NOT NULL,
    not_after    INTEGER NOT NULL,
    force_https  INTEGER NOT NULL DEFAULT 0,
    installed_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);
