//! The panel's Content-Security-Policy refuses a `style=""` written into a
//! page, so the browser drops it silently: a bar drawn with one stays empty.
//! A page says how full a bar is in `data-pct` and `ui.js` sets the width.

// clippy.toml only exempts `#[test]` bodies, not the helpers around them.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

fn html_files(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            html_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "html") {
            found.push(path);
        }
    }
}

#[test]
fn no_template_writes_a_style_attribute() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/web");
    let mut files = Vec::new();
    html_files(&root, &mut files);
    assert!(!files.is_empty());
    let offenders: Vec<String> = files
        .iter()
        .filter(|path| fs::read_to_string(path).unwrap().contains(" style=\""))
        .map(|path| path.display().to_string())
        .collect();
    assert!(offenders.is_empty(), "inline style in: {offenders:?}");
}
