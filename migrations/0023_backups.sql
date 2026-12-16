-- Backups of a site: its files and its databases, kept in a repository per
-- site and per target (a folder on this server, AWS S3 or Cloudflare R2).
-- The data is in the repositories; these tables say what is there and what
-- is to be done.

-- How often a site is backed up on its own, what goes in and how many to keep.
CREATE TABLE site_backup_policy (
    site_id           INTEGER PRIMARY KEY REFERENCES sites (id) ON DELETE CASCADE,
    enabled           INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    frequency         TEXT    NOT NULL DEFAULT 'daily' CHECK (frequency IN ('daily', 'weekly', 'monthly')),
    -- 0 is Monday, 6 is Sunday.
    weekday           INTEGER NOT NULL DEFAULT 0 CHECK (weekday BETWEEN 0 AND 6),
    scope             TEXT    NOT NULL DEFAULT 'all' CHECK (scope IN ('all', 'files', 'databases')),
    keep              INTEGER NOT NULL DEFAULT 5 CHECK (keep BETWEEN 1 AND 30),
    -- Comma separated: local, s3, r2.
    targets           TEXT    NOT NULL DEFAULT 'local',
    -- Seconds since 1970 of the last scheduled backup that was started.
    last_scheduled_at INTEGER
);

-- A backup that exists. items is a JSON list of {name, snapshot, bytes}.
CREATE TABLE backup_runs (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    site_id    INTEGER NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    target     TEXT    NOT NULL CHECK (target IN ('local', 's3', 'r2')),
    scope      TEXT    NOT NULL CHECK (scope IN ('all', 'files', 'databases')),
    origin     TEXT    NOT NULL CHECK (origin IN ('manual', 'scheduled', 'safety')),
    items      TEXT    NOT NULL,
    bytes      INTEGER NOT NULL DEFAULT 0,
    created_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX backup_runs_site ON backup_runs (site_id, target, id);

-- Work for the daemon, one at a time and apart from the other jobs: a backup
-- can take long.
CREATE TABLE backup_tasks (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    site_id     INTEGER NOT NULL REFERENCES sites (id) ON DELETE CASCADE,
    action      TEXT    NOT NULL CHECK (action IN ('backup', 'restore', 'delete', 'download')),
    target      TEXT    NOT NULL DEFAULT '',
    scope       TEXT    NOT NULL DEFAULT 'all',
    origin      TEXT    NOT NULL DEFAULT 'manual',
    run_id      INTEGER,
    item        TEXT    NOT NULL DEFAULT '',
    status      TEXT    NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'running', 'done', 'failed')),
    message     TEXT    NOT NULL DEFAULT '',
    -- A finished download: the folder under the downloads directory.
    result      TEXT    NOT NULL DEFAULT '',
    created_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    finished_at TEXT
);

CREATE INDEX backup_tasks_site ON backup_tasks (site_id, id);
