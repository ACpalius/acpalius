-- Any PHP branch from 7.0 to 8.5 can be installed by the administrator, so
-- `sites.php_version` may no longer be limited to three values. SQLite cannot
-- drop that CHECK without rebuilding `sites`, which every other table points
-- to (and dropping it would cascade); a column swap keeps every row.
ALTER TABLE sites ADD COLUMN php_ver TEXT NOT NULL DEFAULT '8.3';
UPDATE sites SET php_ver = php_version;
ALTER TABLE sites DROP COLUMN php_version;
ALTER TABLE sites RENAME COLUMN php_ver TO php_version;

-- Installing or removing a PHP branch takes minutes. The web process queues
-- the work; the daemon does it, one at a time, and writes how it went.
CREATE TABLE php_tasks (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    version     TEXT NOT NULL,
    action      TEXT NOT NULL CHECK (action IN ('install', 'remove')),
    status      TEXT NOT NULL DEFAULT 'pending'
                CHECK (status IN ('pending', 'running', 'done', 'failed')),
    message     TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    finished_at TEXT
);
CREATE INDEX php_tasks_status_id ON php_tasks (status, id);
