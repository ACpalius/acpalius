-- An application the panel installed on a PHP site, so that the page does not
-- offer to install another one over it.
CREATE TABLE site_apps (
    site_id      INTEGER PRIMARY KEY REFERENCES sites (id) ON DELETE CASCADE,
    app          TEXT    NOT NULL CHECK (app IN ('joomla', 'drupal', 'laravel', 'symfony')),
    installed_at TEXT    NOT NULL DEFAULT CURRENT_TIMESTAMP
);
