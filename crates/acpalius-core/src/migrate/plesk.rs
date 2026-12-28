//! Reads a Plesk server: its own database, asked through `plesk db` as root.
//! The tables are those of Plesk's published `psadb` schema.
//!
//! Passwords are carried as the old server keeps them: crypt and database
//! hashes are taken over unchanged, and the ones Plesk encrypts are opened
//! with its key, on this server.

use aes::cipher::block_padding::NoPadding;
use aes::cipher::{BlockDecryptMut, KeyIvInit};
use data_encoding::BASE64;

use super::is_source_database;
use crate::auth::is_crypt_hash;
use crate::validation::DomainName;

const VHOSTS: &str = "/var/www/vhosts/";

/// A query for the old server. It goes inside double quotes, so it holds no
/// `$`, backtick or double quote; every value put into one passed a validator.
fn query(sql: &str) -> String {
    format!("plesk db -N -B -r -e \"{sql}\"")
}

/// One line per site with web hosting.
pub fn sites_command() -> String {
    query(
        "SELECT d.name, s.login, h.www_root, IFNULL(h.php_handler_id,''), h.php \
         FROM domains d JOIN hosting h ON h.dom_id=d.id \
         JOIN sys_users s ON s.id=h.sys_user_id WHERE d.htype='vrt_hst' ORDER BY d.name",
    )
}

/// `domain database` lines, as [`super::cloudpanel::add_databases`] reads them.
pub fn databases_command() -> String {
    query(
        "SELECT CONCAT(d.name,' ',b.name) FROM data_bases b \
         JOIN domains d ON d.id=b.dom_id WHERE b.type='mysql' ORDER BY b.id",
    )
}

/// The login and stored password of the customer or reseller who owns a site.
/// The server's administrator is not moved.
pub fn client_command(domain: &DomainName) -> String {
    query(&format!(
        "SELECT c.login, a.password FROM domains d JOIN clients c ON c.id=d.cl_id \
         JOIN accounts a ON a.id=c.account_id WHERE d.name='{domain}' AND c.type!='admin'"
    ))
}

/// The database users of one database of a site.
pub fn database_users_command(domain: &DomainName, database: &str) -> Option<String> {
    is_source_database(database).then(|| {
        query(&format!(
            "SELECT u.login FROM db_users u JOIN domains d ON d.id=u.dom_id \
             JOIN data_bases b ON b.dom_id=d.id AND (u.db_id=b.id OR u.db_id=0) \
             WHERE d.name='{domain}' AND b.name='{database}'"
        ))
    })
}

/// The hash MariaDB keeps for one of its users.
pub fn database_hash_command(user: &str) -> Option<String> {
    let safe = (1..=64).contains(&user.len())
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    safe.then(|| {
        query(&format!(
            "SELECT DISTINCT Password FROM mysql.user WHERE User='{user}' AND Password!=''"
        ))
    })
}

/// A site's additional FTP accounts: login and folder.
pub fn ftp_users_command(domain: &DomainName) -> String {
    query(&format!(
        "SELECT s.login, s.home FROM ftp_users f JOIN sys_users s ON s.id=f.sys_user_id \
         JOIN domains d ON d.id=f.dom_id WHERE d.name='{domain}'"
    ))
}

/// The stored password of an account on the old server, when its name is one
/// that can go into a command.
pub fn shadow_command(user: &str) -> Option<String> {
    is_system_user(user).then(|| format!("getent shadow {user} | cut -d: -f2"))
}

pub fn dump_command(database: &str) -> String {
    format!("bash -o pipefail -c 'plesk db dump {database} | gzip -c'")
}

/// A Linux account as Plesk names one, safe in a command.
fn is_system_user(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.starts_with(['-', '.'])
        && name != "root"
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn is_web_root(path: &str) -> bool {
    path.strip_prefix(VHOSTS).is_some_and(|rest| {
        rest.split('/').count() >= 2
            && rest.split('/').all(|part| {
                !matches!(part, "" | "." | "..")
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            })
    })
}

/// `8.3` from a handler such as `plesk-php83-fpm`.
fn php_version(handler: &str) -> Option<String> {
    let digits = handler.split("php").nth(1)?.split('-').next()?;
    let (major, minor) = digits.split_at_checked(1)?;
    let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    (number(major) && number(minor)).then(|| format!("{major}.{minor}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PleskSite {
    pub domain: DomainName,
    pub user: String,
    pub root: String,
    /// `None` for a site without PHP.
    pub php: Option<String>,
}

/// The lines of [`sites_command`] that name a site in a form that can be moved.
/// `default_php` is taken when the handler does not name a version.
pub fn parse_sites(listing: &str, default_php: &str) -> Vec<PleskSite> {
    listing
        .lines()
        .filter_map(|line| {
            let mut fields = line.trim_end_matches('\r').split('\t');
            let domain = DomainName::parse(fields.next()?).ok()?;
            let user = fields.next().filter(|user| is_system_user(user))?;
            let root = fields.next()?.trim_end_matches('/');
            let handler = fields.next()?;
            let enabled = fields.next()? == "true";
            is_web_root(root).then(|| PleskSite {
                domain,
                user: user.to_owned(),
                root: root.to_owned(),
                php: enabled
                    .then(|| php_version(handler).unwrap_or_else(|| default_php.to_owned())),
            })
        })
        .collect()
}

/// What Plesk has in `accounts.password`.
#[derive(Clone, PartialEq, Eq)]
pub enum Stored {
    /// Taken over as it is.
    Hash(String),
    /// `$AES-128-CBC$<iv>$<data>`, opened with `/etc/psa/private/secret_key`.
    Sealed(String),
    Plain(String),
    /// A hash of a kind that cannot be checked here.
    Unknown,
}

pub fn stored_password(value: &str) -> Stored {
    if is_crypt_hash(value) {
        Stored::Hash(value.to_owned())
    } else if value.starts_with("$AES-128-CBC$") {
        Stored::Sealed(value.to_owned())
    } else if value.is_empty() || value.starts_with('$') {
        // Never take a hash for the password itself.
        Stored::Unknown
    } else {
        Stored::Plain(value.to_owned())
    }
}

/// Opens a [`Stored::Sealed`] value with Plesk's key, given in base64. `None`
/// when what comes out is not text: the key or the format is not the expected.
pub fn open_sealed(value: &str, key_base64: &str) -> Option<String> {
    let (iv, data) = value.strip_prefix("$AES-128-CBC$")?.split_once('$')?;
    let decode = |text: &str| BASE64.decode(text.trim().as_bytes()).ok();
    let key = decode(key_base64)?;
    let iv = decode(iv)?;
    let mut data = decode(data)?;
    let plain = cbc::Decryptor::<aes::Aes128>::new_from_slices(&key, &iv)
        .ok()?
        .decrypt_padded_mut::<NoPadding>(&mut data)
        .ok()?;
    // Zero padding, or PKCS#7.
    let last = usize::from(*plain.last()?);
    let pkcs = (1..=16).contains(&last)
        && plain
            .get(plain.len().checked_sub(last)?..)?
            .iter()
            .all(|&b| usize::from(b) == last);
    let end = if pkcs {
        plain.len() - last
    } else {
        plain.iter().rposition(|&b| b != 0)? + 1
    };
    let text = std::str::from_utf8(&plain[..end]).ok()?;
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockEncryptMut;

    #[test]
    fn a_site_line_is_read_only_when_it_is_safe() {
        let good = "shop.example.com\tshop_u\t/var/www/vhosts/shop.example.com/httpdocs\tplesk-php83-fpm\ttrue";
        let found = parse_sites(good, "8.3");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].php.as_deref(), Some("8.3"));
        for bad in [
            good.replace("shop_u", "a;id"),
            good.replace("shop_u", "root"),
            good.replace("/var/www/vhosts/shop.example.com/httpdocs", "/etc"),
            good.replace("httpdocs", ".."),
            good.replace("shop.example.com\t", "x' OR '1\t"),
        ] {
            assert!(parse_sites(&bad, "8.3").is_empty(), "{bad}");
        }
        assert_eq!(php_version("plesk-php74-fastcgi").as_deref(), Some("7.4"));
        assert_eq!(php_version("module"), None);
    }

    #[test]
    fn queries_hold_nothing_a_shell_would_read() {
        let domain = DomainName::parse("a.example.com").expect("domain");
        for command in [
            sites_command(),
            databases_command(),
            client_command(&domain),
            ftp_users_command(&domain),
            database_users_command(&domain, "db_1").expect("command"),
            database_hash_command("u.1").expect("command"),
        ] {
            assert_eq!(command.matches('"').count(), 2, "{command}");
            assert!(!command.contains(['$', '`', '\\']), "{command}");
        }
        assert_eq!(database_users_command(&domain, "a'b"), None);
        assert_eq!(database_hash_command("a'b"), None);
    }

    #[test]
    fn stored_passwords_are_told_apart() {
        assert!(matches!(stored_password("$5$salt$abc"), Stored::Hash(_)));
        assert!(matches!(stored_password("$1$salt$abc"), Stored::Unknown));
        assert!(matches!(stored_password("secret"), Stored::Plain(_)));
        assert!(matches!(
            stored_password("$6$rounds=999999999$s$x"),
            Stored::Unknown
        ));
    }

    #[test]
    fn an_encrypted_password_opens_only_with_its_key() {
        let (key, iv) = ([7u8; 16], [9u8; 16]);
        let mut block = *b"Old-Secret-1\0\0\0\0";
        cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into())
            .encrypt_padded_mut::<NoPadding>(&mut block, 16)
            .expect("encrypt");
        let sealed = format!(
            "$AES-128-CBC${}${}",
            BASE64.encode(&iv),
            BASE64.encode(&block)
        );
        assert_eq!(
            open_sealed(&sealed, &BASE64.encode(&key)).as_deref(),
            Some("Old-Secret-1")
        );
        assert_eq!(open_sealed(&sealed, &BASE64.encode(&[8u8; 16])), None);
    }
}
