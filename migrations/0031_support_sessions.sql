-- Who is really behind a session: empty for the account itself, the
-- administrator looking through it, or "support" for a support link.
ALTER TABLE sessions ADD COLUMN actor TEXT NOT NULL DEFAULT '';

-- One-use sign-in links for somebody helping out.
CREATE TABLE support_links (
    token_hash TEXT    PRIMARY KEY,
    user_id    INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- Empty: from anywhere.
    ip         TEXT    NOT NULL,
    expires_at INTEGER NOT NULL
);
