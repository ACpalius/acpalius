-- What the daemon saw happen to the server: faults, repairs, health.
CREATE TABLE events (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    at       TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    severity TEXT    NOT NULL CHECK (severity IN ('info', 'warning', 'critical')),
    source   TEXT    NOT NULL,
    message  TEXT    NOT NULL
);

-- The events worth an administrator's attention; the bell counts the unread.
CREATE TABLE notifications (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id INTEGER NOT NULL REFERENCES events (id) ON DELETE CASCADE,
    read_at  TEXT
);
