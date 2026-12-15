-- Scheduled tasks of a site. Each row becomes a systemd timer and a oneshot
-- service inside the site's cage; no row holds a command line, only a typed
-- task (see acpalius-core's `cron` module).
CREATE TABLE site_cron_jobs (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    site_id       INTEGER NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    kind          TEXT    NOT NULL CHECK (kind IN ('php_script', 'laravel_schedule', 'symfony_console')),
    target        TEXT    NOT NULL DEFAULT '',
    args          TEXT    NOT NULL DEFAULT '',
    schedule      TEXT    NOT NULL,
    enabled       INTEGER NOT NULL DEFAULT 1,
    -- "Run now" waits here until the daemon has started the service.
    run_requested INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT    NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX site_cron_jobs_site ON site_cron_jobs (site_id);
