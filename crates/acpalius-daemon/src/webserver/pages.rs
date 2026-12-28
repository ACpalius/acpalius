//! The pages a site answers with when it has none of its own.
//!
//! Each one is written into the vhost as a `return`, so it needs no file a
//! site could be kept from reading. nginx reads a quoted value of at most 4096
//! bytes, and takes `$` in it for a variable: the pages are small and use none.

/// Status, English title and text, Turkish title and text. Texts are HTML
/// with entities, without quotes or `$`.
type Page = (u16, &'static str, &'static str, &'static str, &'static str);

const ERRORS: [Page; 10] = [
    (
        400,
        "Bad request",
        "The server could not understand the request.",
        "Ge&ccedil;ersiz istek",
        "Sunucu iste&#287;i anlayamad&#305;.",
    ),
    (
        401,
        "Sign-in required",
        "This page needs a user name and password.",
        "Giri&#351; gerekli",
        "Bu sayfa kullan&#305;c&#305; ad&#305; ve parola istiyor.",
    ),
    (
        403,
        "Access denied",
        "You are not allowed to see this page.",
        "Eri&#351;im engellendi",
        "Bu sayfay&#305; g&ouml;rme izniniz yok.",
    ),
    (
        404,
        "Page not found",
        "There is nothing at this address.",
        "Sayfa bulunamad&#305;",
        "Bu adreste bir &#351;ey yok.",
    ),
    (
        405,
        "Method not allowed",
        "This address does not take that kind of request.",
        "Y&ouml;nteme izin yok",
        "Bu adres bu t&uuml;r bir iste&#287;i kabul etmiyor.",
    ),
    (
        429,
        "Too many requests",
        "Please wait a minute and try again.",
        "&Ccedil;ok fazla istek",
        "L&uuml;tfen bir dakika bekleyip tekrar deneyin.",
    ),
    (
        500,
        "Server error",
        "Something went wrong on the server.",
        "Sunucu hatas&#305;",
        "Sunucuda bir &#351;eyler ters gitti.",
    ),
    (
        502,
        "Bad gateway",
        "The application behind this site is not answering.",
        "Ge&ccedil;it hatas&#305;",
        "Sitenin arkas&#305;ndaki uygulama yan&#305;t vermiyor.",
    ),
    (
        504,
        "Gateway timeout",
        "The application took too long to answer.",
        "Zaman a&#351;&#305;m&#305;",
        "Uygulama zaman&#305;nda yan&#305;t vermedi.",
    ),
    (
        509,
        "Bandwidth limit exceeded",
        "This site has used up its monthly transfer.",
        "Trafik s&#305;n&#305;r&#305; a&#351;&#305;ld&#305;",
        "Bu site ayl&#305;k trafi&#287;ini doldurdu.",
    ),
];

const UNAVAILABLE: Page = (
    503,
    "Service unavailable",
    "Please try again shortly.",
    "Hizmet kullan&#305;lam&#305;yor",
    "L&uuml;tfen birazdan tekrar deneyin.",
);

const SUSPENDED_PAGE: Page = (
    503,
    "Site suspended",
    "This site is suspended. If it is yours, contact your hosting provider.",
    "Site ask&#305;da",
    "Bu site ask&#305;ya al&#305;nd&#305;. Site sizinse bar&#305;nd&#305;rma sa&#287;lay&#305;c&#305;n&#305;za ba&#351;vurun.",
);

fn lines(name: &str, (code, title, text, title_tr, text_tr): Page) -> [String; 2] {
    [
        format!("error_page {code} @acpalius_{name};"),
        format!(
            "location @acpalius_{name} {{ default_type \"text/html; charset=utf-8\"; return {code} \"<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width'><meta name=robots content=noindex><title>{code} {title}</title><style>body{{margin:0;min-height:100vh;display:grid;place-items:center;font:16px/1.6 system-ui,sans-serif;background:#f0f2f5;color:#1a2a3a;text-align:center}}main{{max-width:32rem;margin:1rem;padding:2rem;background:#fff;border-top:4px solid #c70e2d;border-radius:8px}}b{{font-size:3rem;color:#c70e2d}}h1{{font-size:1.3rem;margin:.5rem 0}}p{{margin:0 0 1rem}}</style><main><b>{code}</b><h1>{title}</h1><p>{text}</p><h1 lang=tr>{title_tr}</h1><p lang=tr>{text_tr}</p></main>\"; }}"
        ),
    ]
}

/// Appended at the end of a server block: of two `error_page` lines for one
/// status nginx takes the first, so the site's own win.
pub(super) fn error_lines() -> Vec<String> {
    ERRORS
        .iter()
        .chain([&UNAVAILABLE])
        .flat_map(|page| lines(&page.0.to_string(), *page))
        .collect()
}

/// For a suspended site; goes ahead of [`error_lines`].
pub(super) fn suspended_lines() -> [String; 2] {
    lines("suspended", SUSPENDED_PAGE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_fits_in_one_nginx_value_and_holds_no_variable() {
        for line in error_lines().into_iter().chain(suspended_lines()) {
            assert!(line.len() < 4000, "{line}");
            assert!(!line.contains('$'), "{line}");
            assert_eq!(line.matches('"').count() % 2, 0, "{line}");
        }
    }
}
