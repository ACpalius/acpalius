-- `framework` has a CHECK that only SQLite's table rebuild could widen, so the
-- templates added later are kept beside it and read in its place.
ALTER TABLE sites ADD COLUMN template TEXT NOT NULL DEFAULT '';
-- A daily malware scan asked for this one site.
ALTER TABLE sites ADD COLUMN scan_daily INTEGER NOT NULL DEFAULT 0;
