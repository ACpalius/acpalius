//! What a site's vhost may contain when an administrator edits it.
//!
//! The file is read by the OpenResty master, which runs as root, from inside
//! its `http` block, and the text comes from the unprivileged panel. A syntax
//! test is not a safety check: Lua, `include`, `proxy_pass` or a log path
//! would hand the panel root. So only listed directives are accepted, with the
//! arguments that could reach outside the site fixed to the site's own.

use crate::validation::{DomainName, SiteId};

/// Largest vhost accepted.
pub const MAX_VHOST_BYTES: usize = 32 * 1024;
const MAX_DEPTH: usize = 6;

/// The site a vhost belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VhostRules {
    pub domain: String,
    pub site_dir: String,
    pub log_dir: String,
    pub fpm_socket: String,
}

impl VhostRules {
    /// The paths of an installed server, for the panel's early answer. The
    /// daemon builds its own from its layout and has the last word.
    pub fn standard(site: SiteId, domain: &DomainName) -> Self {
        let user = site.user_name();
        Self {
            domain: domain.as_str().to_owned(),
            site_dir: format!("/srv/sites/{user}"),
            log_dir: format!("/var/log/acpalius/{user}"),
            fpm_socket: format!("/run/acpalius/{user}/fpm.sock"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {reason}")]
pub struct VhostError {
    pub line: usize,
    pub reason: String,
}

fn fail<T>(line: usize, reason: impl Into<String>) -> Result<T, VhostError> {
    Err(VhostError {
        line,
        reason: reason.into(),
    })
}

#[derive(Debug)]
enum Token {
    Word(String),
    Open,
    Close,
    End,
}

/// Splits the text the way `ngx_conf_read_token` does. Where a reading could
/// differ from nginx's, the text is refused instead.
fn tokenize(text: &str) -> Result<Vec<(usize, Token)>, VhostError> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    let mut line = 1;
    let separates = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n' | ';' | '{');
    while let Some(c) = chars.next() {
        match c {
            '\n' => line += 1,
            ' ' | '\t' | '\r' => {}
            ';' => tokens.push((line, Token::End)),
            '{' => tokens.push((line, Token::Open)),
            '}' => tokens.push((line, Token::Close)),
            '#' => while chars.next_if(|next| *next != '\n').is_some() {},
            '"' | '\'' => {
                let start = line;
                let mut word = String::new();
                loop {
                    let Some(next) = chars.next() else {
                        return fail(start, "a quoted text is not closed");
                    };
                    if next == c {
                        break;
                    }
                    word.push(next);
                    if next == '\\'
                        && let Some(escaped) = chars.next()
                    {
                        word.push(escaped);
                    }
                }
                line += word.matches('\n').count();
                if chars
                    .peek()
                    .is_some_and(|next| !separates(*next) && *next != ')')
                {
                    return fail(line, "a space is needed after a quoted text");
                }
                tokens.push((start, Token::Word(word)));
            }
            c => {
                let mut word = String::new();
                let mut current = Some(c);
                while let Some(c) = current {
                    word.push(c);
                    if c == '\\' {
                        match chars.next() {
                            Some('\n') | None => return fail(line, "a stray backslash"),
                            Some(escaped) => word.push(escaped),
                        }
                    } else if c == '$' && chars.peek() == Some(&'{') {
                        return fail(line, "write ${name} inside quotes");
                    }
                    current = chars.next_if(|next| !separates(*next));
                }
                tokens.push((line, Token::Word(word)));
            }
        }
    }
    Ok(tokens)
}

struct Directive {
    line: usize,
    name: String,
    args: Vec<String>,
    block: Option<Vec<Directive>>,
}

fn parse(
    tokens: &mut impl Iterator<Item = (usize, Token)>,
    depth: usize,
) -> Result<Vec<Directive>, VhostError> {
    let mut directives = Vec::new();
    let mut words: Vec<(usize, String)> = Vec::new();
    let mut last_line = 1;
    loop {
        let Some((line, token)) = tokens.next() else {
            if depth > 0 || !words.is_empty() {
                return fail(last_line, "the text ends inside a directive or block");
            }
            return Ok(directives);
        };
        last_line = line;
        let block = match token {
            Token::Word(word) => {
                words.push((line, word));
                continue;
            }
            Token::Close => {
                if depth == 0 || !words.is_empty() {
                    return fail(line, "unexpected '}'");
                }
                return Ok(directives);
            }
            Token::End => None,
            Token::Open => {
                if depth >= MAX_DEPTH {
                    return fail(line, "blocks are nested too deeply");
                }
                Some(parse(tokens, depth + 1)?)
            }
        };
        let mut words = std::mem::take(&mut words).into_iter();
        let Some((line, name)) = words.next() else {
            return fail(line, "a directive name is missing");
        };
        directives.push(Directive {
            line,
            name,
            args: words.map(|(_, word)| word).collect(),
            block,
        });
    }
}

/// Directives whose arguments cannot reach outside the request being served.
const PLAIN: &[&str] = &[
    "add_header",
    "allow",
    "autoindex",
    "break",
    "charset",
    "client_body_timeout",
    "client_max_body_size",
    "default_type",
    "deny",
    "error_page",
    "etag",
    "expires",
    "fastcgi_buffer_size",
    "fastcgi_buffers",
    "fastcgi_busy_buffers_size",
    "fastcgi_connect_timeout",
    "fastcgi_hide_header",
    "fastcgi_index",
    "fastcgi_intercept_errors",
    "fastcgi_param",
    "fastcgi_read_timeout",
    "fastcgi_send_timeout",
    "fastcgi_split_path_info",
    "gzip",
    "gzip_comp_level",
    "gzip_min_length",
    "gzip_static",
    "gzip_types",
    "gzip_vary",
    "if_modified_since",
    "index",
    "internal",
    "keepalive_timeout",
    "log_not_found",
    "return",
    "rewrite",
    "sendfile",
    "server_tokens",
    "set",
    "tcp_nopush",
    "try_files",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    Server,
    Location,
    If,
    LimitExcept,
}

fn under_current(path: &str, rules: &VhostRules) -> bool {
    let current = format!("{}/current", rules.site_dir);
    let plain = path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'));
    let inside = path == current || path.starts_with(&format!("{current}/"));
    plain && inside && !path.split('/').any(|part| part == "..")
}

fn check(directive: &Directive, context: Context, rules: &VhostRules) -> Result<(), VhostError> {
    let Directive {
        line,
        name,
        args,
        block,
    } = directive;
    let line = *line;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let name = name.as_str();
    if let Some(children) = block {
        let inner = match (name, context) {
            ("location", Context::Server | Context::Location) => Context::Location,
            ("if", Context::Server | Context::Location) => Context::If,
            ("limit_except", Context::Location) => Context::LimitExcept,
            _ => return fail(line, format!("the block '{name}' is not allowed here")),
        };
        return children
            .iter()
            .try_for_each(|child| check(child, inner, rules));
    }
    let permitted = match context {
        Context::If => matches!(name, "return" | "rewrite" | "set" | "break"),
        Context::LimitExcept => matches!(name, "allow" | "deny"),
        Context::Server | Context::Location => true,
    };
    if !permitted {
        return fail(line, format!("'{name}' is not allowed in this block"));
    }
    let ok = match name {
        "listen" => context == Context::Server && matches!(args[..], ["80"] | ["[::]:80"]),
        "server_name" => context == Context::Server && args == [rules.domain.as_str()],
        "root" => matches!(args[..], [path] if under_current(path, rules)),
        "disable_symlinks" => args == ["if_not_owner", &format!("from={}", rules.site_dir)],
        "access_log" => {
            let own = format!("{}/access.log", rules.log_dir);
            match args[..] {
                ["off"] => true,
                [path] | [path, "combined"] => path == own,
                _ => false,
            }
        }
        "error_log" => {
            let own = format!("{}/error.log", rules.log_dir);
            match args[..] {
                [path] => path == own,
                [path, level] => {
                    path == own && matches!(level, "info" | "notice" | "warn" | "error" | "crit")
                }
                _ => false,
            }
        }
        "include" => args == ["fastcgi_params"],
        "fastcgi_pass" => args == [format!("unix:{}", rules.fpm_socket).as_str()],
        name if PLAIN.contains(&name) => true,
        _ => return fail(line, format!("'{name}' is not allowed")),
    };
    if ok {
        Ok(())
    } else {
        fail(line, format!("this value of '{name}' is not allowed"))
    }
}

/// Accepts `server` blocks for this site's domain and nothing else.
pub fn validate(text: &str, rules: &VhostRules) -> Result<(), VhostError> {
    if text.len() > MAX_VHOST_BYTES {
        return fail(1, "the configuration is too long");
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return fail(1, "control characters are not allowed");
    }
    let servers = parse(&mut tokenize(text)?.into_iter(), 0)?;
    if servers.is_empty() {
        return fail(1, "a server block is needed");
    }
    for server in &servers {
        let Some(children) = server
            .block
            .as_ref()
            .filter(|_| server.name == "server" && server.args.is_empty())
        else {
            return fail(server.line, "only server blocks may be at the top");
        };
        for child in children {
            check(child, Context::Server, rules)?;
        }
        for required in ["listen", "server_name", "root", "disable_symlinks"] {
            if !children.iter().any(|child| child.name == required) {
                return fail(server.line, format!("'{required}' is missing"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
