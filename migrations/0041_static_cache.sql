-- Finished pages kept for days, and the paths that stay live.
ALTER TABLE sites ADD COLUMN page_cache_days INTEGER NOT NULL DEFAULT 0
    CHECK (page_cache_days BETWEEN 0 AND 365);
ALTER TABLE sites ADD COLUMN page_cache_skip TEXT NOT NULL DEFAULT '';
