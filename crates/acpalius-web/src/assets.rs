//! Scripts and styles compiled into the binary.

use axum::extract::Path;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "assets"]
struct Assets;

/// Fonts never change under the same name, so browsers keep them.
pub async fn font(Path(file): Path<String>) -> Response {
    let name = format!("fonts/{file}");
    let kind = match file.rsplit_once('.') {
        Some((_, "woff2")) => "font/woff2",
        Some((_, "txt")) => "text/plain; charset=utf-8",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    match Assets::get(&name) {
        Some(asset) => (
            [
                (header::CONTENT_TYPE, kind),
                (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            ],
            asset.data,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

pub async fn serve(Path(file): Path<String>) -> Response {
    let kind = match file.rsplit_once('.') {
        Some((_, "js")) => "text/javascript; charset=utf-8",
        Some((_, "css")) => "text/css; charset=utf-8",
        Some((_, "webmanifest")) => "application/manifest+json",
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
        let others = ["tokens.css", "codemirror.css", "uPlot.min.css"];
        for name in Assets::iter() {
            if !name.ends_with(".css") || others.contains(&name.as_ref()) {
                continue;
            }
            let file = Assets::get(&name).unwrap_or_else(|| unreachable!("listed"));
            let css = String::from_utf8_lossy(&file.data).into_owned();
            assert!(!names_a_colour(&css), "{name}");
        }
    }

    /// The `src` file names and `unicode-range`s of each face of `family`.
    fn faces(css: &str, family: &str) -> Vec<(String, Vec<(u32, u32)>)> {
        let mut found = Vec::new();
        for block in css.split("@font-face").skip(1) {
            if !block.contains(&format!("font-family: '{family}'")) {
                continue;
            }
            let file = block
                .split("/assets/fonts/")
                .nth(1)
                .and_then(|rest| rest.split('\'').next())
                .unwrap_or_default()
                .to_owned();
            let ranges = block
                .split("unicode-range:")
                .nth(1)
                .and_then(|rest| rest.split(';').next())
                .unwrap_or_default()
                .split(',')
                .filter_map(|part| {
                    let part = part.trim().trim_start_matches("U+");
                    let (from, to) = part.split_once('-').unwrap_or((part, part));
                    Some((
                        u32::from_str_radix(from, 16).ok()?,
                        u32::from_str_radix(to, 16).ok()?,
                    ))
                })
                .collect();
            found.push((file, ranges));
        }
        found
    }

    #[test]
    fn every_font_face_names_a_file_that_is_embedded() {
        let css = String::from_utf8_lossy(&Assets::get("fonts.css").unwrap().data).into_owned();
        let files = css.matches("/assets/fonts/").count();
        assert_eq!(files, 14, "three families, their weights, two subsets");
        for family in ["Roboto", "Roboto Condensed", "JetBrains Mono"] {
            for (file, _) in faces(&css, family) {
                let asset = Assets::get(&format!("fonts/{file}"))
                    .unwrap_or_else(|| panic!("{file} is not embedded"));
                assert_eq!(&asset.data[..4], b"wOF2", "{file} is not a woff2 file");
            }
        }
        // No other host is ever named.
        assert!(!css.contains("http://") && !css.contains("https://"));
    }

    #[test]
    fn the_turkish_letters_are_covered_by_every_family() {
        let css = String::from_utf8_lossy(&Assets::get("fonts.css").unwrap().data).into_owned();
        for family in ["Roboto", "Roboto Condensed", "JetBrains Mono"] {
            let faces = faces(&css, family);
            for letter in ['ğ', 'Ğ', 'ş', 'Ş', 'ı', 'İ', 'ç', 'ö', 'ü'] {
                let code = letter as u32;
                assert!(
                    faces
                        .iter()
                        .any(|(_, ranges)| ranges.iter().any(|(a, b)| (*a..=*b).contains(&code))),
                    "{family} lacks {letter}"
                );
            }
        }
    }

    #[test]
    fn every_font_has_its_licence_embedded() {
        for name in ["roboto", "roboto-condensed", "jetbrains-mono"] {
            let file = Assets::get(&format!("fonts/LICENSE-{name}.txt")).unwrap();
            let text = String::from_utf8_lossy(&file.data);
            assert!(text.contains("SIL OPEN FONT LICENSE"), "{name}");
        }
    }
}
