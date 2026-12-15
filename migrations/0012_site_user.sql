-- Replace the generated user_name column with an explicit site_user column.
-- New pattern: domain-derived short name, e.g. "cayci" for cayci.net.
-- The name is chosen, or derived from the domain, when the site is created.
ALTER TABLE sites ADD COLUMN site_user TEXT;

-- Back-fill existing rows with the old generated name. Their files stay under
-- /srv/sites: such a site is deleted and created again, not moved.
UPDATE sites SET site_user = 'site_' || id WHERE site_user IS NULL;

-- Make the column mandatory and unique going forward.
CREATE UNIQUE INDEX sites_site_user ON sites (site_user);
