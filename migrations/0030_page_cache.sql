-- The web server keeps finished pages for ten minutes.
ALTER TABLE sites ADD COLUMN page_cache INTEGER NOT NULL DEFAULT 0 CHECK (page_cache IN (0, 1));
