//! Optional community corpus scan (never downloads or commits community scripts).
//! Set `MQL_CORPUS_DIR` to a folder of `.mq5` files; every file is parsed, checked and lowered
//! with the small limits so panics and runaway diagnostics fail the suite.

use std::fs;
use std::path::Path;

use degenview_mql::{Limits, ParseOptions, lower, parse};

fn scan(dir: &Path, count: &mut usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            scan(&path, count);
        } else if path.extension().is_some_and(|extension| extension == "mq5") {
            *count += 1;
            let Ok(source) = fs::read_to_string(&path) else {
                continue;
            };
            let options = ParseOptions {
                limits: Limits::SMALL,
                ..ParseOptions::default()
            };
            let parsed = parse(&source, &options);
            assert!(parsed.diagnostics.len() < 2_000, "{path:?}");
            let checked = parsed.check();
            assert!(checked.diagnostics.len() < 2_000, "{path:?}");
            let lowered = lower(checked.program);
            let _ = lowered.call_targets.len();
        }
    }
}

#[test]
fn community_corpus_env_scans_without_panics() {
    let Ok(root) = std::env::var("MQL_CORPUS_DIR") else {
        return;
    };
    let path = Path::new(&root);
    assert!(path.is_dir(), "MQL_CORPUS_DIR is not a directory: {root}");
    let mut count = 0usize;
    scan(path, &mut count);
    assert!(count > 0, "no .mq5 files found under {root}");
}
