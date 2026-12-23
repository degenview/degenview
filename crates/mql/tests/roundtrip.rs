use std::fs;
use std::path::{Path, PathBuf};

use degenview_mql::{ParseOptions, parse, pretty_print};

fn collect_mq5(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).expect("read corpus dir");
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

#[test]
fn corpus_valid_parses_and_round_trips() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus/valid");
    let mut files = Vec::new();
    collect_mq5(&root, &mut files);
    files.sort();
    assert!(!files.is_empty(), "no corpus files found");
    for path in files {
        let source = fs::read_to_string(&path).expect("read corpus script");
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("script.mq5");
        let options = ParseOptions {
            root_name: name,
            ..ParseOptions::default()
        };
        let first = parse(&source, &options);
        assert!(
            first.diagnostics.is_empty(),
            "{} diagnostics:\n{}",
            path.display(),
            first.render_diagnostics()
        );
        let printed = pretty_print(&first.tree, &first.interner);
        let second = parse(&printed, &ParseOptions::default());
        assert!(
            second.diagnostics.is_empty(),
            "{} reparse failed:\n{}\n--- printed ---\n{}",
            path.display(),
            second.render_diagnostics(),
            printed
        );
        let printed_again = pretty_print(&second.tree, &second.interner);
        assert_eq!(
            printed,
            printed_again,
            "round trip differs for {}",
            path.display()
        );
    }
}

#[test]
fn pretty_printer_preserves_precedence_and_direction() {
    let source = r#"
void F()
{
    int a = 1 + 2 * 3;
    int b = (1 + 2) * 3;
    int c = 1 - (2 - 3);
    int d = 1 - 2 - 3;
    int e = a < b == c > d ? 1 : 2;
    int f = 1 << 2 + 3;
    int g = (1 << 2) + 3;
    int h = ~1 & 2 | 3 ^ 4;
    int i = (int)1.5 + (int)2.5;
    double j = -(double)(a + b);
    int k = a++ + ++b;
    int l = a-- - --b;
    int m = a = b = c;
    bool n = !(a == 0) && (b != 0 || c == 0);
    int arr[4] = {1, 2, 3, 4};
    int x = arr[0] + arr[1];
    int y = Test(a, b, c + 1);
    string s = "one" "two";
    int z = sizeof(int) + sizeof(a);
}
"#;
    let first = parse(source, &ParseOptions::default());
    assert!(
        first.diagnostics.is_empty(),
        "{}",
        first.render_diagnostics()
    );
    let printed = pretty_print(&first.tree, &first.interner);
    let second = parse(&printed, &ParseOptions::default());
    assert!(
        second.diagnostics.is_empty(),
        "{}\n---\n{}",
        second.render_diagnostics(),
        printed
    );
    let printed_again = pretty_print(&second.tree, &second.interner);
    assert_eq!(printed, printed_again);
    // Parentheses that change the meaning are preserved.
    assert!(printed.contains("(1 + 2) * 3"), "{printed}");
    assert!(printed.contains("1 - (2 - 3)"), "{printed}");
    assert!(printed.contains("a = b = c"), "{printed}");
}

#[test]
fn invalid_corpus_reports_errors_and_keeps_partial_tree() {
    let source = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus/invalid/syntax_errors.mq5"),
    )
    .expect("read invalid corpus");
    let result = parse(&source, &ParseOptions::default());
    assert!(
        result.errors().count() >= 3,
        "{}",
        result.render_diagnostics()
    );
    // Both good functions survive in the partial tree.
    let printed = pretty_print(&result.tree, &result.interner);
    assert!(printed.contains("int Good()"), "{printed}");
    assert!(printed.contains("int AlsoGood()"), "{printed}");
}
