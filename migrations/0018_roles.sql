-- Roles an administrator makes, each a name and what it allows beyond a site
-- manager's own sites. A user can hold several; what they allow is added up.
-- The built-in administrator role stays on users.role and is never in here.
CREATE TABLE roles (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    -- Read every site, change nothing.
    sites_view INTEGER NOT NULL DEFAULT 0 CHECK (sites_view IN (0, 1)),
    -- Change every site, as if assigned to it.
    sites_edit INTEGER NOT NULL DEFAULT 0 CHECK (sites_edit IN (0, 1))
);

CREATE TABLE user_roles (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role_id INTEGER NOT NULL REFERENCES roles (id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, role_id)
);
