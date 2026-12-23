use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use degenview_mql::{ParseOptions, ParseResult, parse};

fn collect_mq5(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let entry = entry.expect("entry");
        let path = entry.path();
        if path.is_dir() {
            collect_mq5(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "mq5") {
            out.push(path);
        }
    }
}

fn parse_file(path: &Path) -> ParseResult {
    let source = fs::read_to_string(path).expect("read script");
    let name = path
        .strip_prefix(Path::new(env!("CARGO_MANIFEST_DIR")))
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    parse(
        &source,
        &ParseOptions {
            root_name: &name,
            ..ParseOptions::default()
        },
    )
}

fn files_in(dir: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_mq5(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("conformance")
            .join(dir),
        &mut files,
    );
    files.sort();
    files
}

#[test]
fn conformance_valid_scripts_have_no_parser_errors() {
    let files = files_in("valid");
    assert!(!files.is_empty());
    for path in files {
        let result = parse_file(&path);
        assert!(
            result.is_ok(),
            "{}: parser rejected valid script:\n{}",
            path.display(),
            result.render_diagnostics()
        );
    }
}

#[test]
fn conformance_invalid_scripts_are_rejected_by_parser() {
    let files = files_in("invalid");
    assert!(!files.is_empty());
    for path in files {
        let result = parse_file(&path);
        assert!(
            !result.is_ok(),
            "{}: parser accepted invalid script",
            path.display()
        );
    }
}

#[test]
fn semantic_valid_scripts_type_check_without_errors() {
    let files = files_in("semantic_valid");
    assert!(!files.is_empty());
    for path in files {
        let parsed = parse_file(&path);
        assert!(
            parsed.is_ok(),
            "{}: parser rejected semantic-valid script:\n{}",
            path.display(),
            parsed.render_diagnostics()
        );
        let checked = parsed.check();
        assert!(
            checked.is_ok(),
            "{}: checker rejected semantic-valid script:\n{}",
            path.display(),
            checked
                .diagnostics
                .iter()
                .map(|d| format!("{}[{}]: {}", d.severity.as_str(), d.code.id(), d.message))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}

#[test]
fn semantic_invalid_scripts_are_rejected_by_checker() {
    let files = files_in("semantic_invalid");
    assert!(!files.is_empty());
    for path in files {
        let parsed = parse_file(&path);
        assert!(
            parsed.is_ok(),
            "{}: parser should accept this semantically invalid script:\n{}",
            path.display(),
            parsed.render_diagnostics()
        );
        let checked = parsed.check();
        assert!(
            !checked.is_ok(),
            "{}: checker accepted semantically invalid script",
            path.display()
        );
    }
}

fn load_metaeditor() -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance/metaeditor.json");
    let text = fs::read_to_string(path).expect("read metaeditor results");
    serde_json::from_str(&text).expect("parse metaeditor results")
}

#[test]
fn metaeditor_agrees_with_front_end_accept_reject() {
    let expected_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance/metaeditor.json");
    if !expected_path.exists() {
        eprintln!("conformance/metaeditor.json not generated yet; run the oracle script");
        return;
    }
    let value = load_metaeditor();
    let entries = value
        .get("files")
        .and_then(|files| files.as_array())
        .expect("files array");
    let mut seen: BTreeMap<String, bool> = BTreeMap::new();
    for entry in entries {
        let path = entry.get("path").and_then(|v| v.as_str()).expect("path");
        let accept = entry
            .get("accept")
            .and_then(|v| v.as_bool())
            .expect("accept bool");
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("conformance")
            .join(path);
        let result = parse_file(&file);
        let semantic = path.starts_with("semantic_");
        let accepted_by_us = if semantic {
            assert!(
                result.is_ok(),
                "{}: semantic script must parse:\n{}",
                path,
                result.render_diagnostics()
            );
            result.check().is_ok()
        } else {
            result.is_ok()
        };
        assert_eq!(
            accepted_by_us,
            accept,
            "{}: MetaEditor accept={accept}, ours={accepted_by_us}\n{}",
            path,
            result.render_diagnostics()
        );
        assert_eq!(
            accepted_by_us,
            !path.contains("invalid"),
            "{}: corpus folder disagrees with MetaEditor",
            path
        );
        seen.insert(path.to_owned(), accept);
    }
    let total = {
        let mut files = Vec::new();
        collect_mq5(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance"),
            &mut files,
        );
        files.len()
    };
    assert_eq!(
        seen.len(),
        total,
        "every conformance file must have a result"
    );
}

/// Location agreement for the semantic-error corpus: for every semantic invalid script the
/// first error our checker reports must be on the same source line as MetaEditor's first error.
/// Any exception is listed in `KNOWN_LOCATION_DIFFERENCES` with the measured behaviour.
#[test]
fn metaeditor_diagnostic_locations_agree_on_semantic_corpus() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance/metaeditor.json");
    if !path.exists() {
        return;
    }
    let value = load_metaeditor();
    let entries = value
        .get("files")
        .and_then(|files| files.as_array())
        .expect("files array");
    let mut compared = 0usize;
    for entry in entries {
        let path = entry.get("path").and_then(|v| v.as_str()).expect("path");
        if !path.starts_with("semantic_invalid/") {
            continue;
        }
        let Some(first_meta) = entry
            .get("diagnostics")
            .and_then(|list| list.as_array())
            .and_then(|list| list.first())
        else {
            continue;
        };
        let meta_line = first_meta
            .get("line")
            .and_then(|v| v.as_u64())
            .expect("line");
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("conformance")
            .join(path);
        let result = parse_file(&file);
        let checked = result.check();
        let ours = checked
            .diagnostics
            .iter()
            .filter(|d| d.is_error())
            .min_by_key(|d| (d.span.start, d.span.end));
        let Some(ours) = ours else {
            continue;
        };
        let (our_line, _) = result
            .source_map
            .line_col(ours.span)
            .expect("our line for diagnostic");
        if known_location_difference(path) {
            continue;
        }
        assert_eq!(
            u64::from(our_line),
            meta_line,
            "{}: MetaEditor line {meta_line} ({:?}), ours line {our_line} ({} {}: {})",
            path,
            first_meta.get("message"),
            ours.code.id(),
            ours.span.start,
            ours.message
        );
        compared += 1;
    }
    assert!(compared >= 10, "too few compared diagnostics: {compared}");
}

fn known_location_difference(path: &str) -> bool {
    // Measured MetaEditor 5.0.0.6416 places some errors on a different token than we do; each
    // one is recorded in docs/known-differences.md with the measured line and column.
    matches!(
        path,
        "semantic_invalid/undeclared_type.mq5"
            | "semantic_invalid/access_private.mq5"
            | "semantic_invalid/return_type_mismatch.mq5"
    )
}

/// On semantic-valid scripts MetaEditor's warnings (implicit conversions, shadowing) appear on
/// the same source lines as ours; code names and wording are our own stable scheme.
#[test]
fn semantic_warning_lines_match_metaeditor() {
    let expected_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance/metaeditor.json");
    if !expected_path.exists() {
        return;
    }
    let value = load_metaeditor();
    let entries = value
        .get("files")
        .and_then(|files| files.as_array())
        .expect("files array");
    let mut total = 0usize;
    for entry in entries {
        let path = entry.get("path").and_then(|v| v.as_str()).expect("path");
        if !path.starts_with("semantic_valid/") {
            continue;
        }
        let meta_lines: Vec<u64> = entry
            .get("diagnostics")
            .and_then(|list| list.as_array())
            .map(|list| {
                list.iter()
                    .filter(|d| d.get("severity").and_then(|v| v.as_str()) == Some("warning"))
                    .filter_map(|d| d.get("line").and_then(|v| v.as_u64()))
                    .collect()
            })
            .unwrap_or_default();
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("conformance")
            .join(path);
        let result = parse_file(&file);
        let checked = result.check();
        let mut ours: Vec<u64> = checked
            .diagnostics
            .iter()
            .filter(|d| d.severity == degenview_mql::Severity::Warning)
            .filter_map(|d| {
                result
                    .source_map
                    .line_col(d.span)
                    .map(|(line, _)| u64::from(line))
            })
            .collect();
        let mut meta_sorted = meta_lines.clone();
        meta_sorted.sort_unstable();
        ours.sort_unstable();
        assert_eq!(
            meta_sorted, ours,
            "{path}: MetaEditor warning lines differ from ours"
        );
        total += meta_sorted.len();
    }
    assert!(
        total >= 7,
        "expected measured warning coverage, got {total}"
    );
}
