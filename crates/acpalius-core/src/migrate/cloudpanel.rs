//! Reads CloudPanel's files: the nginx vhost, the PHP-FPM pool and the
//! application's own settings. Nothing of CloudPanel's code or database is used.

use super::{SourceKind, SourceSite, is_account, is_source_database};
use crate::validation::DomainName;

/// Where the vhosts are, one `<domain>.conf` per site.
pub const VHOSTS: &str = "/etc/nginx/sites-enabled";

/// The domain a vhost file is for, or `None` for files that are not a site.
pub fn domain_of(file: &str) -> Option<DomainName> {
    DomainName::parse(file.trim().strip_suffix(".conf")?).ok()
}

/// The first value of a directive, comments left out.
fn directive<'a>(config: &'a str, name: &str) -> Option<&'a str> {
    config.lines().find_map(|line| {
        let rest = line.trim().strip_prefix(name)?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        rest.split(';').next()?.split_whitespace().next()
    })
}

/// The web root, only if it is a plain folder under an account's `htdocs`.
pub fn web_root(vhost: &str) -> Option<String> {
    let root = directive(vhost, "root")?.trim_end_matches('/');
    let mut parts = root.strip_prefix("/home/")?.split('/');
    let account = parts.next().filter(|account| is_account(account))?;
    if parts.next()? != "htdocs" {
        return None;
    }
    let rest: Vec<&str> = parts.collect();
    let plain = !rest.is_empty()
        && rest.iter().all(|part| {
            !part.is_empty()
                && *part != "."
                && *part != ".."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        });
    plain.then(|| format!("/home/{account}/htdocs/{}", rest.join("/")))
}

/// The local port PHP is asked for on, when the site has PHP.
pub fn php_port(vhost: &str) -> Option<u16> {
    let target = directive(vhost, "fastcgi_pass")?;
    target.strip_prefix("127.0.0.1:")?.parse().ok()
}

/// The PHP version of a pool file, from `/etc/php/<version>/fpm/pool.d/`.
pub fn pool_version(path: &str) -> Option<String> {
    let version = path.trim().strip_prefix("/etc/php/")?.split('/').next()?;
    let number = version.split_once('.')?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    (digits(number.0) && digits(number.1)).then(|| version.to_owned())
}

/// CloudPanel's own record of which database belongs to which site.
/// CloudPanel writes to the same file, so a locked database is waited for.
pub const DATABASES: &str = "sqlite3 -readonly -cmd '.timeout 20000' -separator ' ' \
    /home/clp/htdocs/app/data/db.sq3 'SELECT s.domain_name, d.name FROM \"database\" d \
    JOIN site s ON s.id = d.site_id ORDER BY d.id'";

/// Adds what [`DATABASES`] printed. Those the site's settings name stay first,
/// but only while the record gives them to this domain: a site's own settings
/// can name anybody's database.
pub fn add_databases(site: &mut SourceSite, listing: &str) {
    if !listing.trim().is_empty() {
        let domain = site.domain.to_string();
        site.databases.retain(|name| {
            listing.lines().any(|line| {
                line.trim()
                    .split_once(' ')
                    .is_some_and(|(owner, one)| owner == domain && one == name)
            })
        });
    }
    for line in listing.lines() {
        let Some((domain, name)) = line.trim().split_once(' ') else {
            continue;
        };
        if domain == site.domain.as_str()
            && is_source_database(name)
            && !site.databases.iter().any(|one| one == name)
        {
            site.databases.push(name.to_owned());
        }
    }
}

/// What `define( 'KEY', 'value' )` sets in `wp-config.php`.
fn wordpress_define(config: &str, key: &str) -> Option<String> {
    let line = config
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("define") && line.contains(key))?;
    let after = line.split_once(key)?.1.get(1..)?;
    let value = after.split(['\'', '"']).nth(1)?;
    // An escaped quote would cut the value short: better none than a wrong one.
    (!value.ends_with('\\')).then(|| value.to_owned())
}

/// The database name WordPress is set to.
pub fn wordpress_database(config: &str) -> Option<String> {
    wordpress_define(config, "DB_NAME").filter(|name| is_source_database(name))
}

/// The database name in a `.env` file.
pub fn env_database(env: &str) -> Option<String> {
    let value = env
        .lines()
        .find_map(|line| line.trim().strip_prefix("DB_DATABASE="))?
        .trim()
        .trim_matches(['\'', '"']);
    is_source_database(value).then(|| value.to_owned())
}

/// The value of `KEY=value` in a `.env` file.
fn env_value(env: &str, key: &str) -> Option<String> {
    let line = env
        .lines()
        .find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('='))?;
    Some(line.trim().trim_matches(['\'', '"']).to_owned())
}

/// The database user and password a site's own settings hold, for a move done
/// without root. Both are checked: they end up inside a command line.
pub fn database_login(
    wordpress_config: Option<&str>,
    env: Option<&str>,
) -> Option<(String, String)> {
    let (user, password) = match (wordpress_config, env) {
        (Some(config), _) => (
            wordpress_define(config, "DB_USER")?,
            wordpress_define(config, "DB_PASSWORD")?,
        ),
        (None, Some(env)) => (
            env_value(env, "DB_USERNAME")?,
            env_value(env, "DB_PASSWORD")?,
        ),
        (None, None) => return None,
    };
    let user_ok = (1..=64).contains(&user.len())
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    let password_ok =
        (1..=128).contains(&password.len()) && !password.chars().any(char::is_control);
    (user_ok && password_ok).then_some((user, password))
}

/// The remote command that writes one database, gzipped, to its output. As root
/// CloudPanel's own export is used; without root the site's own login is, and
/// the command reads its password from the first line of its input, so that it
/// is on no command line. `name` has passed [`is_source_database`].
pub fn dump_command(name: &str, user: Option<&str>) -> String {
    match user {
        None => format!(
            "f=$HOME/acpalius-{name}.sql.gz; umask 077; \
             clpctl db:export --databaseName={name} --file=$f >&2 && cat $f; \
             s=$?; rm -f $f; exit $s"
        ),
        Some(user) => format!(
            "IFS= read -r MYSQL_PWD; export MYSQL_PWD; f=$HOME/acpalius-{name}.sql; umask 077; \
             mysqldump -h 127.0.0.1 --single-transaction --no-tablespaces -u {} {name} > $f \
             && gzip -f $f && cat $f.gz; s=$?; rm -f $f $f.gz; exit $s",
            shell_quote(user),
        ),
    }
}

/// `text` as one word for a remote shell.
pub fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// One site, from what was read. `folder` is its web root; `php` is `None` for
/// a site without PHP.
pub fn site(
    domain: DomainName,
    mut folder: String,
    php: Option<String>,
    wordpress_config: Option<&str>,
    env: Option<&str>,
) -> SourceSite {
    // Laravel and Symfony serve `public`; the project around it is what moves.
    let framework = folder.strip_suffix("/public").and_then(|project| {
        let env = env?;
        let has = |key: &str| env.lines().any(|line| line.starts_with(key));
        let kind = if has("APP_KEY=") {
            SourceKind::Laravel
        } else if has("APP_SECRET=") {
            SourceKind::Symfony
        } else {
            return None;
        };
        Some((kind, project.to_owned()))
    });
    let database = wordpress_config
        .and_then(wordpress_database)
        .or_else(|| env.and_then(env_database));
    let kind = if let Some((kind, project)) = framework {
        folder = project;
        kind
    } else if wordpress_config.is_some() {
        SourceKind::Wordpress
    } else if php.is_some() {
        SourceKind::Php
    } else {
        SourceKind::Static
    };
    SourceSite {
        domain,
        folder,
        php,
        kind,
        databases: database.into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VHOST: &str = "server {\n  listen 443 ssl;\n  # root /etc;\n  root /home/shop/htdocs/shop.example.com;\n  location ~ \\.php$ { }\n  fastcgi_pass 127.0.0.1:16001;\n}\n";

    #[test]
    fn a_site_is_read_from_its_vhost_and_settings() {
        let domain = domain_of("shop.example.com.conf").expect("domain");
        assert_eq!(php_port(VHOST), Some(16001));
        let pool = "/etc/php/8.3/fpm/pool.d/shop.example.com.conf\n";
        assert_eq!(pool_version(pool).as_deref(), Some("8.3"));
        assert_eq!(pool_version("/etc/php/x/fpm"), None);
        let wp = "<?php\ndefine( 'DB_NAME', 'shop_db' );\n";
        let root = web_root(VHOST).expect("root");
        let found = site(domain, root, Some("8.3".into()), Some(wp), None);
        assert_eq!(found.folder, "/home/shop/htdocs/shop.example.com");
        assert_eq!(found.kind, SourceKind::Wordpress);
        assert_eq!(found.databases, ["shop_db"]);
        assert_eq!(
            env_database("DB_DATABASE=\"app\"\n").as_deref(),
            Some("app")
        );
    }

    #[test]
    fn a_sites_own_database_login_is_read_and_quoted() {
        let wp = "define( 'DB_USER', 'shop_u' );\ndefine( 'DB_PASSWORD', 'p$w d' );";
        let (user, password) = database_login(Some(wp), None).expect("login");
        assert_eq!((user.as_str(), password.as_str()), ("shop_u", "p$w d"));
        let env = "DB_USERNAME=app\nDB_PASSWORD=\"s3cret\"\n";
        assert_eq!(
            database_login(None, Some(env)),
            Some(("app".to_owned(), "s3cret".to_owned()))
        );
        assert_eq!(
            database_login(None, Some("DB_USERNAME=a;b\nDB_PASSWORD=x")),
            None
        );
        assert_eq!(database_login(None, None), None);
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn the_dump_command_names_the_database_and_cleans_up() {
        let root = dump_command("shop_db", None);
        assert!(root.contains("clpctl db:export --databaseName=shop_db"));
        assert!(root.contains("rm -f $f"));
        let site = dump_command("shop_db", Some("u"));
        assert!(site.starts_with("IFS= read -r MYSQL_PWD; export MYSQL_PWD;"));
        assert!(!site.contains("MYSQL_PWD="));
        assert!(!site.contains("clpctl"));
    }

    #[test]
    fn every_database_the_panel_records_is_found() {
        let domain = domain_of("shop.example.com.conf").expect("domain");
        let wp = "define('DB_NAME', 'shop_db');";
        let root = web_root(VHOST).expect("root");
        let mut found = site(domain, root, None, Some(wp), None);
        add_databases(
            &mut found,
            "shop.example.com extra\nshop.example.com shop_db\nother.com theirs\nshop.example.com a;b\n",
        );
        assert_eq!(found.databases, ["shop_db", "extra"]);
        // A settings file that names another site's database is not believed.
        found.databases = vec!["theirs".into()];
        add_databases(&mut found, "shop.example.com extra\nother.com theirs\n");
        assert_eq!(found.databases, ["extra"]);
    }

    #[test]
    fn a_laravel_project_moves_whole() {
        let vhost = VHOST.replace("shop.example.com;", "shop.example.com/public;");
        let domain = domain_of("shop.example.com.conf").expect("domain");
        let env = "APP_KEY=x\n";
        let root = web_root(&vhost).expect("root");
        let found = site(domain, root, Some("8.3".into()), None, Some(env));
        assert_eq!(found.kind, SourceKind::Laravel);
        assert_eq!(found.folder, "/home/shop/htdocs/shop.example.com");
    }

    #[test]
    fn a_root_outside_a_sites_own_folder_is_refused() {
        for root in [
            "/etc",
            "/home/shop/htdocs",
            "/home/shop/htdocs/../../root",
            "/home/shop/htdocs/a$(id)",
            "/home/shop/other/x",
        ] {
            assert_eq!(web_root(&format!("root {root};")), None, "{root}");
        }
        assert_eq!(domain_of("default.conf"), None);
        assert_eq!(env_database("DB_DATABASE=a;b"), None);
    }
}
