-- Plain FTP accounts of a site, for programs that do not speak SFTP. Each is
-- a virtual user of the FTP server: no Linux account, no shell, shut into one
-- folder of its site. password_hash is a crypt(3) string, never the password.
CREATE TABLE site_ftp_accounts (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    site_id       INTEGER NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    name          TEXT    NOT NULL UNIQUE,
    -- Below the project folder (htdocs/<domain>); empty is the folder itself.
    folder        TEXT    NOT NULL DEFAULT '',
    password_hash TEXT    NOT NULL,
    enabled       INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at    TEXT    NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX site_ftp_accounts_site ON site_ftp_accounts (site_id);
