-- Adds the 'http' task kind. SQLite cannot change a CHECK, so the table is
-- built again; ids are kept, they are part of the systemd unit names.
CREATE TABLE site_cron_jobs_new (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    site_id       INTEGER NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    kind          TEXT    NOT NULL CHECK (kind IN ('php_script', 'laravel_schedule', 'symfony_console', 'http')),
    target        TEXT    NOT NULL DEFAULT '',
    args          TEXT    NOT NULL DEFAULT '',
    schedule      TEXT    NOT NULL,
    enabled       INTEGER NOT NULL DEFAULT 1,
    run_requested INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT    NOT NULL DEFAULT (datetime('now'))
);
INSERT INTO site_cron_jobs_new SELECT * FROM site_cron_jobs;
-- Keeps a removed task's id from being handed out again.
DELETE FROM sqlite_sequence WHERE name = 'site_cron_jobs_new';
INSERT INTO sqlite_sequence (name, seq)
    SELECT 'site_cron_jobs_new', seq FROM sqlite_sequence WHERE name = 'site_cron_jobs';
DROP TABLE site_cron_jobs;
ALTER TABLE site_cron_jobs_new RENAME TO site_cron_jobs;
CREATE INDEX site_cron_jobs_site ON site_cron_jobs (site_id);
