-- A site that takes only the traffic that came through Cloudflare.
ALTER TABLE sites ADD COLUMN cloudflare_only INTEGER NOT NULL DEFAULT 0
    CHECK (cloudflare_only IN (0, 1));
