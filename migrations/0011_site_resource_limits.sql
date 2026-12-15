ALTER TABLE sites ADD COLUMN disk_limit_gb INTEGER NOT NULL DEFAULT 10
    CHECK (disk_limit_gb BETWEEN 1 AND 1048576);
ALTER TABLE sites ADD COLUMN monthly_transfer_gb INTEGER NOT NULL DEFAULT 100
    CHECK (monthly_transfer_gb BETWEEN 1 AND 1048576);

CREATE TABLE site_traffic_usage (
    site_id      INTEGER PRIMARY KEY REFERENCES sites(id) ON DELETE CASCADE,
    month        TEXT    NOT NULL,
    bytes_used   INTEGER NOT NULL DEFAULT 0 CHECK (bytes_used >= 0),
    log_offset   INTEGER NOT NULL DEFAULT 0 CHECK (log_offset >= 0),
    log_identity TEXT    NOT NULL DEFAULT ''
);
