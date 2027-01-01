-- Memory of a site's own Memcached in MB; 0 is off.
ALTER TABLE sites ADD COLUMN memcached_mb INTEGER NOT NULL DEFAULT 0
    CHECK (memcached_mb BETWEEN 0 AND 4096);
