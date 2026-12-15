#![allow(clippy::unwrap_used)]

use super::*;

fn request(lines: Option<u16>, filter: Option<&str>) -> LogRequest {
    LogRequest {
        source: LogSource::OpenrestyAccess,
        lines: lines.map(|count| LogLines::new(count).unwrap()),
        filter: filter.map(|text| SearchQuery::parse(text).unwrap()),
    }
}

fn numbered(count: usize) -> String {
    (1..=count).map(|n| format!("line {n}\n")).collect()
}

#[test]
fn the_four_sources_have_fixed_names() {
    let names: Vec<_> = LogSource::ALL.iter().map(|s| s.file_name()).collect();
    assert_eq!(
        names,
        ["access.log", "error.log", "php-fpm.log", "php-error.log"]
    );
    for source in LogSource::ALL {
        assert_eq!(LogSource::from_key(source.key()), Some(source));
        assert!(!source.file_name().contains('/'));
    }
    assert!(LogSource::OpenrestyError.is_web_server() && !LogSource::PhpError.is_web_server());
    assert_eq!(LogSource::from_key("../etc/passwd"), None);
}

#[test]
fn only_the_offered_line_counts_are_accepted() {
    for count in LogLines::CHOICES {
        assert_eq!(LogLines::new(count).unwrap().get(), count);
    }
    for count in [0, 1, 99, 101, 501, 1000, u16::MAX] {
        assert!(LogLines::new(count).is_err(), "{count}");
    }
    assert!(serde_json::from_str::<LogLines>("7").is_err());
    assert_eq!(serde_json::from_str::<LogLines>("250").unwrap().get(), 250);
}

#[test]
fn the_last_lines_come_back_in_order() {
    let out = select(numbered(300).as_bytes(), true, &request(Some(100), None));
    let lines: Vec<_> = out.lines().collect();
    assert_eq!(lines.len(), 100);
    assert_eq!(lines[0], "line 201");
    assert_eq!(lines[99], "line 300");
    assert!(out.ends_with('\n'));
}

#[test]
fn a_cut_first_line_is_dropped_unless_the_file_starts_there() {
    let bytes = b"tial line\nline 2\nline 3\n";
    assert_eq!(
        select(bytes, false, &request(Some(100), None)),
        "line 2\nline 3\n"
    );
    assert_eq!(
        select(bytes, true, &request(Some(100), None)),
        "tial line\nline 2\nline 3\n"
    );
}

#[test]
fn a_filter_is_plain_text_and_ignores_case() {
    let text = "GET /a 200\nPOST /b 500\nget /c 404\nGET /d.* 200\n";
    let out = select(text.as_bytes(), true, &request(Some(100), Some("get")));
    assert_eq!(out, "GET /a 200\nget /c 404\nGET /d.* 200\n");
    // Not a pattern.
    let out = select(text.as_bytes(), true, &request(Some(100), Some(".*")));
    assert_eq!(out, "GET /d.* 200\n");
    let out = select(text.as_bytes(), true, &request(Some(100), Some("nothing")));
    assert_eq!(out, "");
}

#[test]
fn the_filter_takes_the_newest_matches() {
    let text: String = (1..=300).map(|n| format!("hit {n}\nmiss\n")).collect();
    let out = select(text.as_bytes(), true, &request(Some(100), Some("hit")));
    assert_eq!(out.lines().count(), 100);
    assert!(out.starts_with("hit 201\n") && out.ends_with("hit 300\n"));
}

#[test]
fn an_answer_never_exceeds_the_byte_limit() {
    let line = format!("{}\n", "x".repeat(1000));
    let text = line.repeat(2000);
    let out = select(text.as_bytes(), true, &request(None, None));
    assert!(out.len() <= MAX_LOG_BYTES);
    assert!(out.len() > MAX_LOG_BYTES - 2000);

    let long = format!("{}\n", "y".repeat(100_000));
    let out = select(long.as_bytes(), true, &request(Some(100), None));
    assert!(out.len() <= MAX_LINE_BYTES + 8);
    assert!(out.trim_end().ends_with('…'));
}

#[test]
fn control_characters_cannot_reach_the_reader() {
    let out = select(
        b"ok\x1b[31mred\x07\r\nnext\tcol\n",
        true,
        &request(Some(100), None),
    );
    assert_eq!(out, "ok\u{fffd}[31mred\u{fffd}\nnext\tcol\n");
    let out = select(&[b'a', 0xff, 0xfe, b'\n'], true, &request(Some(100), None));
    assert_eq!(out, "a\u{fffd}\u{fffd}\n");
}

#[test]
fn an_empty_file_gives_nothing() {
    assert_eq!(select(b"", true, &request(Some(100), None)), "");
    assert_eq!(select(b"\n", true, &request(Some(100), None)), "\n");
}
