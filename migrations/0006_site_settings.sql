-- Settings of one site beyond its cage. NULL root_dir means the framework's
-- default; NULL vhost_custom means the generated vhost.
ALTER TABLE sites ADD COLUMN root_dir TEXT;
ALTER TABLE sites ADD COLUMN php_memory_limit_mb INTEGER NOT NULL DEFAULT 256;
ALTER TABLE sites ADD COLUMN php_max_execution_time INTEGER NOT NULL DEFAULT 60;
ALTER TABLE sites ADD COLUMN php_max_input_time INTEGER NOT NULL DEFAULT 60;
ALTER TABLE sites ADD COLUMN php_max_input_vars INTEGER NOT NULL DEFAULT 1000;
ALTER TABLE sites ADD COLUMN php_post_max_size_mb INTEGER NOT NULL DEFAULT 64;
ALTER TABLE sites ADD COLUMN php_upload_max_filesize_mb INTEGER NOT NULL DEFAULT 64;
ALTER TABLE sites ADD COLUMN php_directives TEXT NOT NULL DEFAULT '';
ALTER TABLE sites ADD COLUMN vhost_custom TEXT;

-- Server-wide choices made in the Admin Area.
CREATE TABLE settings (
    name  TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
