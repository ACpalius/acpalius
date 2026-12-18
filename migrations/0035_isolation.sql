-- Isolation: what every site may take from the server, in named sets
-- ("profiles"), and what every account may hand out.

CREATE TABLE isolation_profiles (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    name                TEXT    NOT NULL COLLATE NOCASE UNIQUE CHECK (length(name) BETWEEN 1 AND 40),
    memory_limit_mb     INTEGER NOT NULL CHECK (memory_limit_mb BETWEEN 64 AND 65536),
    cpu_quota_pct       INTEGER NOT NULL CHECK (cpu_quota_pct BETWEEN 5 AND 6400),
    disk_limit_gb       INTEGER NOT NULL CHECK (disk_limit_gb BETWEEN 1 AND 1048576),
    monthly_transfer_gb INTEGER NOT NULL CHECK (monthly_transfer_gb BETWEEN 1 AND 1048576),
    tasks_max           INTEGER NOT NULL CHECK (tasks_max BETWEEN 16 AND 4096),
    io_weight           INTEGER NOT NULL CHECK (io_weight BETWEEN 1 AND 10000),
    io_read_mbps        INTEGER NOT NULL CHECK (io_read_mbps BETWEEN 0 AND 100000),
    io_write_mbps       INTEGER NOT NULL CHECK (io_write_mbps BETWEEN 0 AND 100000),
    inodes              INTEGER NOT NULL CHECK (inodes = 0 OR inodes BETWEEN 1000 AND 1000000000),
    php_workers         INTEGER NOT NULL CHECK (php_workers BETWEEN 0 AND 512),
    db_connections      INTEGER NOT NULL CHECK (db_connections BETWEEN 0 AND 10000),
    db_queries_per_hour INTEGER NOT NULL CHECK (db_queries_per_hour = 0 OR db_queries_per_hour BETWEEN 100 AND 100000000),
    created_at          TEXT    NOT NULL DEFAULT CURRENT_TIMESTAMP
);

INSERT INTO isolation_profiles
    (name, memory_limit_mb, cpu_quota_pct, disk_limit_gb, monthly_transfer_gb, tasks_max,
     io_weight, io_read_mbps, io_write_mbps, inodes, php_workers, db_connections, db_queries_per_hour)
VALUES
    ('Starter',     256,   50,  5,    50,  48,  50, 0, 0,   200000, 0, 15, 0),
    ('Standard',    512,  100, 10,   100,  64, 100, 0, 0,   500000, 0, 30, 0),
    ('Business',   1024,  200, 25,   300, 128, 200, 0, 0,  1000000, 0, 60, 0),
    ('Performance', 2048, 400, 50,  1000, 256, 400, 0, 0,        0, 0,  0, 0);

-- The limits a profile does not already have a column for. The defaults are
-- what every site has had so far, so a site changes only when somebody says so.
ALTER TABLE sites ADD COLUMN tasks_max           INTEGER NOT NULL DEFAULT 64    CHECK (tasks_max BETWEEN 16 AND 4096);
ALTER TABLE sites ADD COLUMN io_weight           INTEGER NOT NULL DEFAULT 100   CHECK (io_weight BETWEEN 1 AND 10000);
ALTER TABLE sites ADD COLUMN io_read_mbps        INTEGER NOT NULL DEFAULT 0     CHECK (io_read_mbps BETWEEN 0 AND 100000);
ALTER TABLE sites ADD COLUMN io_write_mbps       INTEGER NOT NULL DEFAULT 0     CHECK (io_write_mbps BETWEEN 0 AND 100000);
ALTER TABLE sites ADD COLUMN inodes              INTEGER NOT NULL DEFAULT 0     CHECK (inodes = 0 OR inodes BETWEEN 1000 AND 1000000000);
ALTER TABLE sites ADD COLUMN php_workers         INTEGER NOT NULL DEFAULT 0     CHECK (php_workers BETWEEN 0 AND 512);
ALTER TABLE sites ADD COLUMN db_connections      INTEGER NOT NULL DEFAULT 0     CHECK (db_connections BETWEEN 0 AND 10000);
ALTER TABLE sites ADD COLUMN db_queries_per_hour INTEGER NOT NULL DEFAULT 0     CHECK (db_queries_per_hour = 0 OR db_queries_per_hour BETWEEN 100 AND 100000000);
-- The profile the site's limits were copied from; NULL once they are its own.
ALTER TABLE sites ADD COLUMN profile_id INTEGER REFERENCES isolation_profiles (id) ON DELETE SET NULL;

-- The profile new sites of an account start with, and what the account's sites
-- may add up to (0: no ceiling).
ALTER TABLE users ADD COLUMN profile_id        INTEGER REFERENCES isolation_profiles (id) ON DELETE SET NULL;
ALTER TABLE users ADD COLUMN budget_memory_mb  INTEGER NOT NULL DEFAULT 0 CHECK (budget_memory_mb BETWEEN 0 AND 4194304);
ALTER TABLE users ADD COLUMN budget_disk_gb    INTEGER NOT NULL DEFAULT 0 CHECK (budget_disk_gb BETWEEN 0 AND 1073741824);
