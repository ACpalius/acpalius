-- Extra names that lead to a site, which of `www` or the bare name is used, and
-- the "down for maintenance" switch.
ALTER TABLE sites ADD COLUMN maintenance INTEGER NOT NULL DEFAULT 0
    CHECK (maintenance IN (0, 1));
ALTER TABLE sites ADD COLUMN www_redirect TEXT NOT NULL DEFAULT ''
    CHECK (www_redirect IN ('', 'apex', 'www'));
-- One domain name per line.
ALTER TABLE sites ADD COLUMN redirect_domains TEXT NOT NULL DEFAULT '';
