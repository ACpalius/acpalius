-- Outgoing connections of a site: '' (open), 'watch' or 'block'.
ALTER TABLE sites ADD COLUMN egress TEXT NOT NULL DEFAULT '';
