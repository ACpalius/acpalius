-- One Cloudflare API token per panel account. Each person connects their own;
-- nobody's token is lent to another account. The token itself is sealed by the
-- daemon (ChaCha20-Poly1305); `hint` is only its last four characters.
CREATE TABLE cloudflare_accounts (
    user_id     INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    token_enc   TEXT    NOT NULL,
    hint        TEXT    NOT NULL DEFAULT '',
    verified_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

-- The single server-wide token becomes the first administrator's own.
INSERT INTO cloudflare_accounts (user_id, token_enc)
SELECT (SELECT MIN(id) FROM users WHERE role = 'admin'), value
FROM settings
WHERE name = 'cloudflare_token'
  AND value <> ''
  AND (SELECT MIN(id) FROM users WHERE role = 'admin') IS NOT NULL;

DELETE FROM settings WHERE name = 'cloudflare_token';
