-- Hardening a site can switch off when it gets in the way. HSTS is off until
-- asked for: browsers remember it and refuse plain HTTP for a year.
ALTER TABLE sites ADD COLUMN security_headers INTEGER NOT NULL DEFAULT 1
    CHECK (security_headers IN (0, 1));
ALTER TABLE sites ADD COLUMN hsts INTEGER NOT NULL DEFAULT 0 CHECK (hsts IN (0, 1));
ALTER TABLE sites ADD COLUMN block_xmlrpc INTEGER NOT NULL DEFAULT 1
    CHECK (block_xmlrpc IN (0, 1));
