//! What a site's vhost may contain when an administrator edits it.
//!
//! The file is read by the OpenResty master, which runs as root, from inside
//! its `http` block, and the text comes from the unprivileged panel. A syntax
//! test is not a safety check: Lua, `include`, `proxy_pass` or a log path
//! would hand the panel root. So only listed directives are accepted, with the
//! arguments that could reach outside the site fixed to the site's own.

use crate::validation::{DomainName, SiteId, SiteUser};

/// Largest vhost accepted.
pub const MAX_VHOST_BYTES: usize = 32 * 1024;
const MAX_DEPTH: usize = 6;

/// The site a vhost belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VhostRules {
    pub domain: String,
    /// The project folder: the web root stays in it.
    pub site_dir: String,
    /// The root-owned home above it, where the symlink check starts. Every
    /// folder below is the site user's to replace.
    pub home_dir: String,
    pub log_dir: String,
    pub fpm_socket: String,
}

impl VhostRules {
    /// The paths of an installed server, for the panel's early answer. The
    /// daemon builds its own from its layout and has the last word.
    pub fn standard(site_id: SiteId, site_user: &SiteUser, domain: &DomainName) -> Self {
        let user = site_user.as_str();
        Self {
            domain: domain.as_str().to_owned(),
            site_dir: format!("/home/{user}/htdocs/{}", domain.as_str()),
            home_dir: format!("/home/{user}"),
            log_dir: format!("/var/log/acpalius/{}", site_id.file_stem()),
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
enum Kind {
    Word(String),
    Open,
    Close,
    End,
}

/// A token and the bytes of the text it was read from.
struct Token {
    line: usize,
    start: usize,
    end: usize,
    kind: Kind,
}

/// Splits the text the way `ngx_conf_read_token` does. Where a reading could
/// differ from nginx's, the text is refused instead.
fn tokenize(text: &str) -> Result<Vec<Token>, VhostError> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut line = 1;
    let separates = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n' | ';' | '{');
    while let Some((start, c)) = chars.next() {
        let mut single = |kind| {
            tokens.push(Token {
                line,
                start,
                end: start + 1,
                kind,
            });
        };
        match c {
            '\n' => line += 1,
            ' ' | '\t' | '\r' => {}
            ';' => single(Kind::End),
            '{' => single(Kind::Open),
            '}' => single(Kind::Close),
            '#' => while chars.next_if(|(_, next)| *next != '\n').is_some() {},
            '"' | '\'' => {
                let first_line = line;
                let mut word = String::new();
                let end = loop {
                    let Some((at, next)) = chars.next() else {
                        return fail(first_line, "a quoted text is not closed");
                    };
                    if next == c {
                        break at + 1;
                    }
                    word.push(next);
                    if next == '\\'
                        && let Some((_, escaped)) = chars.next()
                    {
                        word.push(escaped);
                    }
                };
                line += word.matches('\n').count();
                if chars
                    .peek()
                    .is_some_and(|(_, next)| !separates(*next) && *next != ')')
                {
                    return fail(line, "a space is needed after a quoted text");
                }
                tokens.push(Token {
                    line: first_line,
                    start,
                    end,
                    kind: Kind::Word(word),
                });
            }
            c => {
                let mut word = String::new();
                let mut current = Some(c);
                while let Some(c) = current {
                    word.push(c);
                    if c == '\\' {
                        match chars.next() {
                            Some((_, '\n')) | None => return fail(line, "a stray backslash"),
                            Some((_, escaped)) => word.push(escaped),
                        }
                    } else if c == '$' && chars.peek().is_some_and(|(_, next)| *next == '{') {
                        return fail(line, "write ${name} inside quotes");
                    }
                    current = chars
                        .next_if(|(_, next)| !separates(*next))
                        .map(|(_, next)| next);
                }
                tokens.push(Token {
                    line,
                    start,
                    end: start + word.len(),
                    kind: Kind::Word(word),
                });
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
    /// First byte of the name.
    start: usize,
    /// Past the closing `;`, or the opening `{` of a block.
    end: usize,
}

fn parse(
    tokens: &mut impl Iterator<Item = Token>,
    depth: usize,
) -> Result<Vec<Directive>, VhostError> {
    let mut directives = Vec::new();
    let mut words: Vec<(usize, usize, String)> = Vec::new();
    let mut last_line = 1;
    loop {
        let Some(token) = tokens.next() else {
            if depth > 0 || !words.is_empty() {
                return fail(last_line, "the text ends inside a directive or block");
            }
            return Ok(directives);
        };
        let Token {
            line,
            start,
            end,
            kind,
        } = token;
        last_line = line;
        let block = match kind {
            Kind::Word(word) => {
                words.push((line, start, word));
                continue;
            }
            Kind::Close => {
                if depth == 0 || !words.is_empty() {
                    return fail(line, "unexpected '}'");
                }
                return Ok(directives);
            }
            Kind::End => None,
            Kind::Open => {
                if depth >= MAX_DEPTH {
                    return fail(line, "blocks are nested too deeply");
                }
                Some(parse(tokens, depth + 1)?)
            }
        };
        let mut words = std::mem::take(&mut words).into_iter();
        let Some((line, start, name)) = words.next() else {
            return fail(line, "a directive name is missing");
        };
        directives.push(Directive {
            line,
            name,
            args: words.map(|(_, _, word)| word).collect(),
            block,
            start,
            end,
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

fn under_project_root(path: &str, rules: &VhostRules) -> bool {
    // The web root must stay at the project root or below it.
    let plain = path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'));
    let inside = path == rules.site_dir || path.starts_with(&format!("{}/", rules.site_dir));
    plain && inside && !path.split('/').any(|part| part == "..")
}

fn check(directive: &Directive, context: Context, rules: &VhostRules) -> Result<(), VhostError> {
    let Directive {
        line,
        name,
        args,
        block,
        ..
    } = directive;
    let line = *line;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let name = name.as_str();
    // No directive needs it, and in a path it walks out of the site.
    if args.iter().any(|arg| arg.contains("..")) {
        return fail(line, format!("'..' is not allowed in '{name}'"));
    }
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
        "root" => matches!(args[..], [path] if under_project_root(path, rules)),
        "disable_symlinks" => args == ["if_not_owner", &format!("from={}", rules.home_dir)],
        "access_log" => {
            let own = format!("{}/access.log", rules.log_dir);
            context == Context::Server
                && match args[..] {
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
        "try_files" | "index" => args.iter().all(|path| fixed_path(path, false)),
        "error_page" => args.last().is_some_and(|path| fixed_path(path, false)),
        "rewrite" => match args[..] {
            [pattern, path, ..] => fixed_path(path, captures_whole_segments(pattern)),
            _ => false,
        },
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

/// Whether the path part of an argument cannot be made to hold `..` by what
/// its variables stand for. `$uri` is already normalised; a capture only when
/// `captures` says it holds whole path segments.
fn fixed_path(arg: &str, captures: bool) -> bool {
    let path = arg.split('?').next().unwrap_or(arg);
    // `$is_args$args` starts the query without a written `?`.
    let path = path.split("$is_args").next().unwrap_or(path);
    path.match_indices('$').all(|(at, _)| {
        let rest = &path[at + 1..];
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        match name.as_str() {
            "uri" | "document_uri" => true,
            capture if captures && capture.len() == 1 && capture != "0" => {
                let before = &path[..at];
                let after = &rest[1..];
                capture.bytes().all(|b| b.is_ascii_digit())
                    && (before.is_empty() || before.ends_with('/'))
                    && (after.is_empty() || after.starts_with('/'))
            }
            _ => false,
        }
    })
}

/// One group, running from a `/` to the end of the URI, takes whole segments.
fn captures_whole_segments(pattern: &str) -> bool {
    // A language prefix: two lower-case letters cannot spell `..`.
    if pattern == "^/([a-z][a-z])(/|$)" {
        return true;
    }
    pattern.matches('(').count() == 1
        && ["/(.*)$", "/(.*)", "(/.*)$", "(/.*)"]
            .iter()
            .any(|end| pattern.ends_with(end))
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

/// Adds what the panel manages to every `server` block: `lines` right after its
/// `{`, and with `listen`, that address instead of the block's own.
pub fn compose(text: &str, lines: &[String], listen: Option<&str>) -> Result<String, VhostError> {
    let mut result = text.to_owned();

    let servers = parse(&mut tokenize(text)?.into_iter(), 0)?;
    for server in servers
        .iter()
        .rev()
        .filter(|server| server.name == "server")
    {
        for child in server.block.iter().flatten().rev() {
            if (child.name == "access_log" && child.args == ["off"])
                || (listen.is_some() && child.name == "listen")
            {
                result.replace_range(child.start..child.end, "");
            }
        }
    }

    let servers = parse(&mut tokenize(&result)?.into_iter(), 0)?;
    // Last block first, so earlier byte positions stay true.
    for server in servers
        .iter()
        .rev()
        .filter(|server| server.name == "server")
    {
        let mut added: String = lines.iter().map(|line| format!("\n    {line}")).collect();
        if let Some(address) = listen {
            added = format!("\n    listen {address};{added}");
        }
        result.insert_str(server.end, &added);
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
