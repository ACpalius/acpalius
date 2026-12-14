//! Scripts and styles compiled into the binary.

use axum::extract::Path;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "assets"]
struct Assets;

pub async fn serve(Path(file): Path<String>) -> Response {
    let kind = match file.rsplit_once('.') {
        Some((_, "js")) => "text/javascript; charset=utf-8",
        Some((_, "css")) => "text/css; charset=utf-8",
        Some((_, "png")) => "image/png",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    match Assets::get(&file) {
        Some(asset) => ([(header::CONTENT_TYPE, kind)], asset.data).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `css` writes a colour down instead of naming a token.
    fn names_a_colour(css: &str) -> bool {
        let hex = css.split('#').skip(1).any(|rest| {
            let digits = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
            let next = rest.as_bytes().get(digits);
            matches!(digits, 3 | 4 | 6 | 8)
                && !next.is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'-')
        });
        hex || css.contains("rgb(") || css.contains("rgba(")
    }

    #[test]
    fn colours_are_written_only_in_the_tokens() {
        assert!(names_a_colour("a { color: #c70e2d; }"));
        assert!(!names_a_colour("#fm-progress { color: var(--primary); }"));
        // The vendored stylesheets are left as they were released.
        let others = ["tokens.css", "tabler.min.css", "codemirror.css"];
        for name in Assets::iter() {
            if !name.ends_with(".css") || others.contains(&name.as_ref()) {
                continue;
            }
            let file = Assets::get(&name).unwrap_or_else(|| unreachable!("listed"));
            let css = String::from_utf8_lossy(&file.data).into_owned();
            assert!(!names_a_colour(&css), "{name}");
        }
    }
}
