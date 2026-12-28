//! Reads a cPanel server as root: the domain list cPanel keeps in
//! `/etc/userdatadomains`, and its `uapi` command for what belongs to an
//! account. Passwords are the system and MariaDB hashes, taken over unchanged.

use serde_json::Value;

use super::{SourceSite, is_account, is_source_database};
use crate::validation::DomainName;

pub const DOMAINS: &str = "cat /etc/userdatadomains";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpanelSite {
    pub domain: DomainName,
    pub user: String,
    pub root: String,
    /// The account's own domain, which databases no site names go with.
    pub main: bool,
}

/// `/home/<user>/...`, also on `/home2` and the like.
fn is_web_root(path: &str, user: &str) -> bool {
    let mut parts = path.split('/').skip(1);
    let home = parts.next().and_then(|first| first.strip_prefix("home"));
    home.is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        && parts.next() == Some(user)
        && path.split('/').skip(1).all(|part| {
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
}

/// Lines such as
/// `shop.com: user==root==addon==main.com==/home/user/public_html/shop.com==...`.
/// Parked names have no site of their own, and the subdomain cPanel makes for
/// an add-on domain is the same site as the add-on.
pub fn parse_sites(listing: &str) -> Vec<CpanelSite> {
    let read: Vec<(CpanelSite, &str)> = listing
        .lines()
        .filter_map(|line| {
            let (domain, rest) = line.split_once(": ")?;
            let fields: Vec<&str> = rest.trim().split("==").collect();
            let [user, _, kind, _, root, ..] = fields.as_slice() else {
                return None;
            };
            let domain = DomainName::parse(domain).ok()?;
            let root = root.trim_end_matches('/');
            (is_account(user) && *user != "root" && is_web_root(root, user)).then(|| {
                let site = CpanelSite {
                    domain,
                    user: (*user).to_owned(),
                    root: root.to_owned(),
                    main: *kind == "main",
                };
                (site, *kind)
            })
        })
        .collect();
    let addons: Vec<(&str, &str)> = read
        .iter()
        .filter(|(_, kind)| *kind == "addon")
        .map(|(site, _)| (site.user.as_str(), site.root.as_str()))
        .collect();
    read.iter()
        .filter(|(site, kind)| {
            *kind != "parked"
                && !(*kind == "sub" && addons.contains(&(site.user.as_str(), site.root.as_str())))
        })
        .map(|(site, _)| site.clone())
        .collect()
}

/// A `uapi` call for one account. `user` has passed [`is_account`].
pub fn uapi(user: &str, call: &str) -> String {
    format!("uapi --output=json --user={user} {call}")
}

/// `result.data` of a `uapi` answer, or `None` when the call did not succeed.
fn data(answer: &str) -> Option<Vec<Value>> {
    let answer: Value = serde_json::from_str(answer).ok()?;
    let result = answer.get("result")?;
    (result.get("status")?.as_i64()? == 1).then(|| result.get("data")?.as_array().cloned())?
}

/// From `Mysql list_databases`: each database with its users.
pub fn databases(answer: &str) -> Option<Vec<(String, Vec<String>)>> {
    Some(
        data(answer)?
            .iter()
            .filter_map(|one| {
                let name = one.get("database")?.as_str()?;
                let users = one.get("users")?.as_array()?;
                let users = users
                    .iter()
                    .filter_map(|user| user.as_str().map(str::to_owned));
                is_source_database(name).then(|| (name.to_owned(), users.collect()))
            })
            .collect(),
    )
}

/// From `LangPHP php_get_vhost_versions`: `8.1` for `ea-php81`.
pub fn php_version(answer: &str, domain: &DomainName) -> Option<String> {
    let found = data(answer)?
        .into_iter()
        .find(|one| one.get("vhost").and_then(Value::as_str) == Some(domain.as_str()))?;
    let digits = found.get("version")?.as_str()?.split("php").nth(1)?;
    let (major, minor) = digits.split_at_checked(1)?;
    let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    (number(major) && number(minor)).then(|| format!("{major}.{minor}"))
}

/// Databases belong to an account here, not to a site. A site gets the one its
/// settings name, if the account owns it; the main domain gets those no site
/// named. `sites` are one account's, with the database their settings name.
pub fn assign_databases(sites: &mut [(bool, SourceSite)], owned: &[(String, Vec<String>)]) {
    for (_, site) in sites.iter_mut() {
        site.databases
            .retain(|name| owned.iter().any(|(one, _)| one == name));
    }
    let named: Vec<String> = sites
        .iter()
        .flat_map(|(_, site)| site.databases.clone())
        .collect();
    if let Some((_, main)) = sites.iter_mut().find(|(main, _)| *main) {
        let rest = owned.iter().map(|(name, _)| name);
        main.databases
            .extend(rest.filter(|name| !named.contains(name)).cloned());
    }
}

/// The hash MariaDB or MySQL keeps for one of its users, asked as root.
pub fn database_hash_command(user: &str) -> Option<String> {
    super::plesk::database_hash_command(user)
        .map(|command| command.replacen("plesk db", "mysql", 1))
}

pub fn dump_command(database: &str) -> String {
    format!(
        "bash -o pipefail -c 'mysqldump --single-transaction --no-tablespaces {database} | gzip -c'"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrate::SourceKind;

    #[test]
    fn domains_are_read_without_their_shadows() {
        let listing = "\
main.com: ann==root==main==main.com==/home/ann/public_html==1.2.3.4:80
shop.com: ann==root==addon==main.com==/home/ann/public_html/shop.com==1.2.3.4:80
shop.main.com: ann==root==sub==main.com==/home/ann/public_html/shop.com==1.2.3.4:80
blog.main.com: ann==root==sub==main.com==/home2/ann/blog==1.2.3.4:80
alias.com: ann==root==parked==main.com==/home/ann/public_html==1.2.3.4:80
bad.com: ann==root==main==bad.com==/home/bob/public_html==1.2.3.4:80
evil.com: a;id==root==main==evil.com==/home/a;id/public_html==1.2.3.4:80";
        let found: Vec<String> = parse_sites(listing)
            .iter()
            .map(|site| site.domain.to_string())
            .collect();
        assert_eq!(found, ["main.com", "shop.com", "blog.main.com"]);
    }

    #[test]
    fn answers_of_uapi_are_read_only_when_it_succeeded() {
        let answer = r#"{"result":{"status":1,"data":[{"database":"ann_wp","users":["ann_u"]}]}}"#;
        assert_eq!(
            databases(answer),
            Some(vec![("ann_wp".to_owned(), vec!["ann_u".to_owned()])])
        );
        assert_eq!(databases(r#"{"result":{"status":0,"data":null}}"#), None);
        let domain = DomainName::parse("main.com").expect("domain");
        let php = r#"{"result":{"status":1,"data":[{"vhost":"main.com","version":"ea-php81"}]}}"#;
        assert_eq!(php_version(php, &domain).as_deref(), Some("8.1"));
    }

    #[test]
    fn a_hash_is_asked_of_the_database_itself() {
        let command = database_hash_command("ann_u").expect("command");
        assert!(command.starts_with("mysql -N -B -r -e "), "{command}");
        assert_eq!(database_hash_command("a'b"), None);
    }

    #[test]
    fn a_site_never_gets_another_accounts_database() {
        let site = |domain: &str, database: &str| SourceSite {
            domain: DomainName::parse(domain).expect("domain"),
            folder: "/home/ann/public_html".into(),
            php: None,
            kind: SourceKind::Php,
            databases: vec![database.to_owned()],
        };
        let mut sites = vec![
            (true, site("main.com", "bob_wp")),
            (false, site("shop.com", "ann_shop")),
        ];
        let owned = ["ann_shop", "ann_old"].map(|name| (name.to_owned(), Vec::new()));
        assign_databases(&mut sites, &owned);
        assert_eq!(sites[0].1.databases, ["ann_old"]);
        assert_eq!(sites[1].1.databases, ["ann_shop"]);
    }
}
