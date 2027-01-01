-- More sign-ins for a database, next to the one in its own row, and what each
-- may do. The panel marks rows; the daemon makes the server match them.
ALTER TABLE databases ADD COLUMN read_only INTEGER NOT NULL DEFAULT 0;

CREATE TABLE database_users (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    database_id   INTEGER NOT NULL REFERENCES databases (id) ON DELETE CASCADE,
    db_user       TEXT    NOT NULL,
    password_hash TEXT    NOT NULL,
    read_only     INTEGER NOT NULL DEFAULT 0,
    deleting      INTEGER NOT NULL DEFAULT 0,
    UNIQUE (database_id, db_user)
);
