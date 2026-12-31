//! The extra FTP accounts of an old server, as accounts of a site here.

use crate::ftp::{FtpFolder, FtpHash};

/// Where an old account's folder lies: which of `sites` (their folders on the
/// old server), and the folder inside it. `None` when it is outside all of
/// them: an account is never given more, or less, than it had.
pub fn place(home: &str, sites: &[String]) -> Option<(usize, FtpFolder)> {
    let home = home.trim_end_matches('/');
    let (number, rest) = sites
        .iter()
        .enumerate()
        .filter_map(|(number, site)| {
            let rest = home.strip_prefix(site.as_str())?;
            (rest.is_empty() || rest.starts_with('/')).then_some((number, rest))
        })
        // The deepest site folder owns it.
        .min_by_key(|(_, rest)| rest.len())?;
    Some((number, FtpFolder::parse(rest).ok()?))
}

/// The part after the site user in the new login, from `name@domain` or
/// `name_x`. `taken` are the ones the site already has.
pub fn suffix(login: &str, taken: &[String]) -> String {
    let name = login.split('@').next().unwrap_or_default();
    let mut word: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if !word.starts_with(|c: char| c.is_ascii_lowercase()) {
        word.insert(0, 'f');
    }
    word.truncate(14);
    let mut tried = word.clone();
    let mut number = 1;
    while taken.contains(&tried) {
        number += 1;
        tried = format!("{word}{number}");
    }
    tried
}

/// One account of a cPanel `/etc/proftpd/<user>` file:
/// `login:hash:uid:gid:gecos:folder:shell`.
#[derive(Debug, Clone)]
pub struct OldFtp {
    pub login: String,
    pub folder: String,
    /// `None` for a hash the FTP server here cannot check.
    pub hash: Option<FtpHash>,
}

/// The accounts someone added: not the account itself, and not the ones cPanel
/// makes on its own.
pub fn proftpd_accounts(file: &str, account: &str) -> Vec<OldFtp> {
    file.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.trim().split(':').collect();
            let [login, hash, _, _, _, folder, ..] = fields.as_slice() else {
                return None;
            };
            let own = *login == account
                || matches!(*login, "ftp" | "anonymous")
                || login.starts_with("ftp@")
                || login.ends_with("_logs")
                || *login == format!("{account}_logs");
            (!own).then(|| OldFtp {
                login: (*login).to_owned(),
                folder: (*folder).to_owned(),
                hash: FtpHash::parse(hash).ok(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_keeps_its_reach() {
        let sites = ["/home/ann/public_html", "/home/ann/public_html/shop.com"].map(str::to_owned);
        let found = place("/home/ann/public_html/shop.com/img/", &sites).expect("inside");
        assert_eq!((found.0, found.1.as_str()), (1, "img"));
        let found = place("/home/ann/public_html", &sites).expect("root");
        assert_eq!((found.0, found.1.as_str()), (0, ""));
        for outside in ["/home/ann", "/home/ann/public_html2", "/etc"] {
            assert!(place(outside, &sites).is_none(), "{outside}");
        }
        assert!(place("/home/ann/public_html/../..", &sites).is_none());
    }

    #[test]
    fn names_fit_and_do_not_collide() {
        assert_eq!(suffix("Web.Master@shop.com", &[]), "webmaster");
        assert_eq!(suffix("1up", &[]), "f1up");
        assert_eq!(suffix("ftp", &["ftp".to_owned()]), "ftp2");
        assert!(suffix("a-very-long-login-name-indeed", &[]).len() <= 14);
    }

    #[test]
    fn only_added_accounts_are_read() {
        let file = "ann:$6$a$b:1:1:ann:/home/ann:/bin/bash\n\
                    web@shop.com:$6$s$h:1:1::/home/ann/public_html:/bin/ftpsh\n\
                    old:$1$s$h:1:1::/home/ann/old:/bin/ftpsh\n\
                    ann_logs:$6$a$b:1:1::/etc/apache2/logs:/bin/ftpsh\n";
        let found = proftpd_accounts(file, "ann");
        assert_eq!(found.len(), 2);
        assert!(found[0].hash.is_some());
        assert!(found[1].hash.is_none());
    }
}
