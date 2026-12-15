ALTER TABLE users ADD COLUMN max_sites INTEGER NOT NULL DEFAULT 10
    CHECK (max_sites BETWEEN 1 AND 4294967295);

UPDATE users
SET max_sites = MAX(10, (
    SELECT COUNT(*) FROM user_sites WHERE user_sites.user_id = users.id
))
WHERE role = 'site_manager';
