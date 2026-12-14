-- AUTOINCREMENT: site ids are never reused, so a new site can never inherit
-- the Linux user, directory or socket of a deleted one.
CREATE TABLE sites (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    domain          TEXT    NOT NULL UNIQUE,
    user_name       TEXT    NOT NULL GENERATED ALWAYS AS ('site_' || id) VIRTUAL,
    framework       TEXT    NOT NULL CHECK (framework IN ('generic', 'laravel', 'symfony')),
    php_version     TEXT    NOT NULL CHECK (php_version IN ('8.3', '8.4', '8.5')),
    runtime_mode    TEXT    NOT NULL DEFAULT 'fpm' CHECK (runtime_mode IN ('fpm', 'frankenphp')),
    memory_limit_mb INTEGER NOT NULL CHECK (memory_limit_mb BETWEEN 64 AND 65536),
    cpu_quota_pct   INTEGER NOT NULL CHECK (cpu_quota_pct BETWEEN 5 AND 6400),
    redis_enabled   INTEGER NOT NULL DEFAULT 0 CHECK (redis_enabled IN (0, 1)),
    varnish_enabled INTEGER NOT NULL DEFAULT 0 CHECK (varnish_enabled IN (0, 1)),
    cf_zone_id      TEXT,
    status          TEXT    NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending', 'active', 'suspended', 'failed'))
);
