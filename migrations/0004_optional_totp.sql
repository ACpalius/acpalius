-- Two-factor login is opt-in. An empty totp_secret means it is off;
-- totp_pending holds a secret that was shown but not yet confirmed by a code.
ALTER TABLE users ADD COLUMN totp_pending TEXT NOT NULL DEFAULT '';
