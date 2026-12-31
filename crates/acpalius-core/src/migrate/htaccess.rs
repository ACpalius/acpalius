//! Turns the rules of an Apache `.htaccess` into the panel's own path rules.
//!
//! Only what has an exact counterpart is converted. Every other line is handed
//! back to be shown to the person: a guessed rule could open what the old
//! server kept shut.

use crate::vhost_rules::{NewRule, RuleKind};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Converted {
    pub rules: Vec<NewRule>,
    /// Lines that have to be looked at by hand.
    pub left: Vec<String>,
}

/// What the panel's vhost does anyway, or what has no effect outside Apache.
const IGNORED: [&str; 7] = [
    "rewriteengine",
    "rewritebase",
    "directoryindex",
    "adddefaultcharset",
    "serversignature",
    "order",
    "satisfy",
];

fn redirect(path: &str, code: &str, target: &str) -> Option<NewRule> {
    let code = match code.to_ascii_lowercase().as_str() {
        "301" | "permanent" | "r=301" => "301",
        "302" | "temp" | "r" | "r=302" => "302",
        _ => return None,
    };
    NewRule::from_parts(RuleKind::Redirect, path, &format!("{code} {target}")).ok()
}

/// `^old/page\.html$` as the plain path it names, or `None` for a real pattern.
fn literal(pattern: &str) -> Option<String> {
    let inner = pattern.strip_prefix('^')?.strip_suffix('$')?;
    let inner = inner.strip_suffix("/?").unwrap_or(inner);
    let plain = inner.replace("\\.", "\u{1}");
    let special = plain.contains(|c| "\\.*+?[](){}|^$".contains(c));
    (!special).then(|| format!("/{}", plain.replace('\u{1}', ".").trim_start_matches('/')))
}

/// A condition that only says "the request is not a file or folder".
fn missing_file_condition(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    matches!(
        words.as_slice(),
        [_, "%{REQUEST_FILENAME}", "!-f" | "!-d" | "!-l", ..]
    )
}

/// A `RewriteRule` with the conditions before it: a rule, nothing to do, or
/// `Err` when it cannot be carried.
fn rewrite(words: &[&str], conditions: &[&str]) -> Result<Option<NewRule>, ()> {
    let [_, pattern, target, rest @ ..] = words else {
        return Err(());
    };
    let flags: Vec<&str> = rest
        .first()
        .map(|flags| flags.trim_matches(['[', ']']).split(',').collect())
        .unwrap_or_default();
    // The login header is passed to PHP here without being asked.
    if *target == "-" && flags.iter().any(|f| f.starts_with("E=HTTP_AUTHORIZATION")) {
        return Ok(None);
    }
    // The front controller of WordPress, Laravel and the like: the vhost
    // already sends what is not a file to index.php.
    let front = *pattern == "^index\\.php$" && *target == "-"
        || matches!(*target, "index.php" | "/index.php" | "index.php?$1")
            && !conditions.is_empty()
            && conditions.iter().all(|line| missing_file_condition(line));
    if front {
        return Ok(None);
    }
    if !conditions.is_empty() {
        return Err(());
    }
    let code = flags
        .iter()
        .find(|f| **f == "R" || f.starts_with("R="))
        .ok_or(())?;
    redirect(&literal(pattern).ok_or(())?, code, target)
        .map(Some)
        .ok_or(())
}

/// A line as it may be shown: these set values, which can be passwords.
fn shown(line: &str) -> String {
    let words: Vec<&str> = line.split_whitespace().collect();
    let keep = match words.first().map(|w| w.to_ascii_lowercase()).as_deref() {
        Some("setenv") => 2,
        Some("requestheader" | "header") => 3,
        _ => return line.to_owned(),
    };
    if words.len() <= keep {
        return line.to_owned();
    }
    format!("{} ...", words[..keep].join(" "))
}

pub fn convert(text: &str) -> Converted {
    let mut out = Converted::default();
    let mut conditions: Vec<&str> = Vec::new();
    // The file a `<Files>` block is about, or a block that is skipped whole.
    let mut file: Option<String> = None;
    let mut skipping = 0u32;
    let mut wordpress = false;
    for line in text.lines().map(str::trim) {
        if line == "# BEGIN WordPress" || line == "# END WordPress" {
            wordpress = line == "# BEGIN WordPress";
            continue;
        }
        if wordpress || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let name = words[0].to_ascii_lowercase();
        if skipping > 0 {
            if name.starts_with("</") {
                skipping -= 1;
            } else if name.starts_with('<') {
                skipping += 1;
            }
            out.left.push(shown(line));
            continue;
        }
        // Its contents are read as if the module were there.
        if name == "<ifmodule" || name == "</ifmodule>" {
            continue;
        }
        if name == "<files" {
            file = words
                .get(1)
                .map(|f| f.trim_end_matches('>').trim_matches('"').to_owned());
            continue;
        }
        if name == "</files>" {
            file = None;
            continue;
        }
        if name.starts_with('<') {
            skipping = u32::from(!name.starts_with("</"));
            out.left.push(line.to_owned());
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let denies = lower == "deny from all" || lower == "require all denied";
        if let Some(file) = &file {
            match NewRule::from_parts(RuleKind::Deny, file, "") {
                Ok(rule) if denies => {
                    out.left.push(format!(
                        "<Files {file}>: only /{file} is closed, not files of that name in subfolders"
                    ));
                    out.rules.push(rule);
                }
                _ if IGNORED.contains(&name.as_str()) => {}
                _ => out.left.push(format!("<Files {file}> {}", shown(line))),
            }
            continue;
        }
        if IGNORED.contains(&name.as_str()) || lower == "options -indexes" {
            continue;
        }
        if name == "rewritecond" {
            conditions.push(line);
            continue;
        }
        let rule = match (name.as_str(), words.as_slice()) {
            ("rewriterule", _) => rewrite(&words, &conditions),
            ("redirect", [_, path, target]) if path.starts_with('/') => {
                redirect(path, "302", target).map(Some).ok_or(())
            }
            ("redirect", [_, code, path, target]) => {
                redirect(path, code, target).map(Some).ok_or(())
            }
            ("redirectpermanent", [_, path, target]) => {
                redirect(path, "301", target).map(Some).ok_or(())
            }
            _ => Err(()),
        };
        match rule {
            Ok(rule) => {
                // Apache's `Redirect` takes everything below the path along.
                if let ("redirect" | "redirectpermanent", Some(rule)) = (name.as_str(), &rule) {
                    let path = rule.path.as_str();
                    if !path
                        .rsplit('/')
                        .next()
                        .is_some_and(|last| last.contains('.'))
                    {
                        out.left.push(format!(
                            "{line}: only {path} itself is redirected, not what is below"
                        ));
                    }
                }
                out.rules.extend(rule);
            }
            Err(()) => {
                out.left.extend(conditions.iter().map(|&c| c.to_owned()));
                out.left.push(shown(line));
            }
        }
        conditions.clear();
    }
    out.left.extend(conditions.iter().map(|&c| c.to_owned()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(converted: &Converted) -> Vec<(RuleKind, &str, &str)> {
        converted
            .rules
            .iter()
            .map(|r| (r.kind, r.path.as_str(), r.value.as_str()))
            .collect()
    }

    #[test]
    fn redirects_and_closed_files_become_rules() {
        let found = convert(
            "Redirect 301 /old.html /new\nRewriteRule ^a\\.php$ /b [R=301,L]\n\
             <Files \"secret.txt\">\n  Order allow,deny\n  Deny from all\n</Files>\n",
        );
        assert_eq!(
            kinds(&found),
            [
                (RuleKind::Redirect, "/old.html", "301 /new"),
                (RuleKind::Redirect, "/a.php", "301 /b"),
                (RuleKind::Deny, "/secret.txt", ""),
            ]
        );
        assert_eq!(found.left.len(), 1, "{:?}", found.left);
        assert!(found.left[0].contains("subfolders"));
        assert_eq!(convert("Redirect 301 /blog /news").left.len(), 1);
        assert_eq!(
            convert("SetEnv DB_PASS hunter2").left,
            ["SetEnv DB_PASS ..."]
        );
    }

    #[test]
    fn front_controllers_need_nothing() {
        let found = convert(
            "# BEGIN WordPress\nRewriteRule . /index.php [L]\n# END WordPress\n\
             <IfModule mod_rewrite.c>\nRewriteEngine On\n\
             RewriteCond %{HTTP:Authorization} .\n\
             RewriteRule .* - [E=HTTP_AUTHORIZATION:%{HTTP:Authorization}]\n\
             RewriteCond %{REQUEST_FILENAME} !-d\nRewriteCond %{REQUEST_FILENAME} !-f\n\
             RewriteRule ^ index.php [L]\n</IfModule>\n",
        );
        assert_eq!(found, Converted::default());
    }

    #[test]
    fn what_is_not_understood_is_never_guessed() {
        let text = "RewriteCond %{HTTPS} off\nRewriteRule ^old$ /new [R=301]\n\
                    RewriteRule ^p/([0-9]+)$ /x?id=$1 [L]\nRedirect 410 /gone\n\
                    <FilesMatch \"x\">\nRequire all denied\n</FilesMatch>\nphp_value x 1";
        let found = convert(text);
        assert_eq!(found.rules, []);
        assert_eq!(found.left.len(), 8, "{:?}", found.left);
    }
}
