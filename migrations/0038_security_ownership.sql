-- Who added a credential, so it can go when that account loses the site.
-- NULL: an administrator, the API or the command line, or older than this.
ALTER TABLE ssh_keys ADD COLUMN added_by INTEGER;
ALTER TABLE site_ftp_accounts ADD COLUMN added_by INTEGER;
ALTER TABLE api_keys ADD COLUMN added_by INTEGER;

-- The API key a sign-in link and its session came from.
ALTER TABLE support_links ADD COLUMN api_key_id INTEGER;
ALTER TABLE sessions ADD COLUMN api_key_id INTEGER;

-- The session a look through another account was opened from: logging out
-- goes back only while that one still stands.
ALTER TABLE sessions ADD COLUMN origin_token TEXT NOT NULL DEFAULT '';
