use degenview_mql::{
    Code, Diagnostic, FileResolver, Limits, ParseOptions, ParseResult, PreprocessOptions,
    SourceMap, parse, preprocess, pretty_print,
};

fn parse_with(source: &str, files: &dyn FileResolver, debug: bool) -> ParseResult {
    let options = ParseOptions {
        files,
        debug,
        build: 6416,
        date: "2026.12.23",
        datetime: "2026.12.23 12:00:00",
        root_name: "main.mq5",
        limits: Limits::DEFAULT,
    };
    parse(source, &options)
}

fn ok(source: &str) -> ParseResult {
    let files = |_path: &str, _from: &str| None;
    let result = parse_with(source, &files, false);
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics:\n{}",
        result.render_diagnostics()
    );
    result
}

fn codes(source: &str) -> Vec<Code> {
    let files = |_path: &str, _from: &str| None;
    let result = parse_with(source, &files, false);
    result.diagnostics.iter().map(|d| d.code).collect()
}

#[test]
fn object_and_function_macros_expand() {
    let result = ok(r#"
#define PI 3.14159
#define SQUARE(x) ((x) * (x))
#define ADD(a, b) ((a) + (b))
#define NEST(x) SQUARE(x)
void F()
{
    double a = PI;
    double b = SQUARE(2 + 1);
    double c = ADD(a, b);
    double d = NEST(3);
}
"#);
    let printed = pretty_print(&result.tree, &result.interner);
    assert!(!printed.contains("SQUARE"), "{printed}");
    assert!(!printed.contains("PI"), "{printed}");
    assert!(printed.contains("3.14159"), "{printed}");
}

#[test]
fn macro_arguments_nest_and_split_at_top_level_commas() {
    let result = ok(r#"
#define PAIR(a, b) (a + b)
void F()
{
    int x = PAIR(f(1, 2), 3);
    int y = PAIR(1, 2);
}
"#);
    let printed = pretty_print(&result.tree, &result.interner);
    assert!(printed.contains("f(1, 2) + 3"), "{printed}");
}

#[test]
fn macro_token_paste_and_undef_and_redefinition() {
    let result = ok(r#"
#define JOIN(a, b) a##b
#define X 1
#undef X
#define X 2
#undef X
#define X 3
void F()
{
    int JOIN(var, 1) = X;
}
"#);
    let printed = pretty_print(&result.tree, &result.interner);
    assert!(printed.contains("var1"), "{printed}");
    assert!(printed.contains("= 3"), "{printed}");
}

#[test]
fn macro_line_continuation() {
    let result =
        ok("#define SUM(a, b) \\\n    ((a) + \\\n     (b))\nvoid F() { int x = SUM(1, 2); }\n");
    let printed = pretty_print(&result.tree, &result.interner);
    assert!(printed.contains("1 + 2"), "{printed}");
}

#[test]
fn macro_self_reference_terminates() {
    let result = ok("int a = 1;\n#define a a + 1\nvoid F() { int b = a; }\n");
    let printed = pretty_print(&result.tree, &result.interner);
    assert!(printed.contains("b = a + 1"), "{printed}");
}

#[test]
fn macro_argument_and_definition_errors_are_reported() {
    assert!(codes("#define F(a, b) a + b\nint x = F(1);\n").contains(&Code::MacroArguments));
    assert!(codes("#define F(a) a\nint x = F(1, 2);\n").contains(&Code::MacroArguments));
    assert!(codes("#define 123 x\n").contains(&Code::MacroDefinition));
    assert!(codes("#define F(a, b, c, d, e, f, g, h, i) a\n").contains(&Code::MacroDefinition));
    assert!(codes("#define F(a, a) a\n").contains(&Code::MacroDefinition));
    assert!(codes("#define A(x) x\nint a = A(1;\n").contains(&Code::MacroArguments));
    assert!(codes("#define A 1\n#define B ##\nint x = B;\n").contains(&Code::TokenPaste));
    assert!(codes("#define __MQL5__ 2\n").contains(&Code::PredefinedMacro));
    assert!(codes("#undef __MQL5__\n").contains(&Code::PredefinedMacro));
}

#[test]
fn macro_redefinition_warns() {
    let files = |_path: &str, _from: &str| None;
    let result = parse_with("#define A 1\n#define A 2\nint x = A;\n", &files, false);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == Code::MacroRedefined
                && d.severity == degenview_mql::Severity::Warning)
    );
    assert!(!result.diagnostics.iter().any(Diagnostic::is_error));
}

#[test]
fn conditional_compilation_branches() {
    let result = ok(r#"
#define ENABLE 1
#ifdef ENABLE
int chosen = 1;
#else
int chosen = 2;
#endif
#ifndef MISSING
int other = 3;
#endif
#ifdef MISSING
int never = 7;
#else
int else_taken = 8;
#endif
void F()
{
    int x = chosen + other + else_taken;
}
"#);
    let printed = pretty_print(&result.tree, &result.interner);
    assert!(printed.contains("chosen = 1"), "{printed}");
    assert!(printed.contains("other = 3"), "{printed}");
    assert!(printed.contains("else_taken = 8"), "{printed}");
    assert!(!printed.contains("never"), "{printed}");
}

#[test]
fn nested_conditionals_in_inactive_branches() {
    let result = ok(r#"
#ifdef NOT_DEFINED
  #ifdef ALSO_MISSING
    int inner = 1;
  #else
    int inner = 2;
  #endif
  #ifndef WHATEVER
    int other = 1;
  #endif
#endif
int live = 1;
"#);
    let printed = pretty_print(&result.tree, &result.interner);
    assert!(!printed.contains("inner"), "{printed}");
    assert!(printed.contains("live = 1"), "{printed}");
}

/// Measured on MetaEditor 5.0.0.6416 (2026-12-23): `#if` is not an MQL5 directive; MetaEditor
/// answers error 109 "invalid preprocessor command". It is refused here too.
#[test]
fn if_directives_are_refused_like_metaeditor() {
    let found = codes("#define X 1\n#if defined(X)\nint a = 1;\n#else\nint a = 2;\n#endif\n");
    assert!(found.contains(&Code::UnknownDirective), "{found:?}");
    let found = codes("#if 1\nint a = 1;\n#endif\n");
    assert!(found.contains(&Code::UnknownDirective), "{found:?}");
    let found = codes("#elif 1\nint b = 2;\n");
    assert!(found.contains(&Code::UnknownDirective), "{found:?}");
}

#[test]
fn debug_and_release_macros_follow_options() {
    let files = |_path: &str, _from: &str| None;
    let source = "#ifdef _DEBUG\nint debug_only = 1;\n#endif\n#ifdef _RELEASE\nint release_only = 1;\n#endif\n";
    let debug = parse_with(source, &files, true);
    let debug_text = pretty_print(&debug.tree, &debug.interner);
    assert!(debug_text.contains("debug_only"), "{debug_text}");
    assert!(!debug_text.contains("release_only"), "{debug_text}");
    let release = parse_with(source, &files, false);
    let release_text = pretty_print(&release.tree, &release.interner);
    assert!(release_text.contains("release_only"), "{release_text}");
    assert!(!release_text.contains("debug_only"), "{release_text}");
}

#[test]
fn predefined_macros_expand_in_normal_code() {
    let result = ok(r#"
void F()
{
    string file = __FILE__;
    int line = __LINE__;
    string date = __DATE__;
    int build = __MQLBUILD__;
}
"#);
    let printed = pretty_print(&result.tree, &result.interner);
    assert!(printed.contains("main.mq5"), "{printed}");
    assert!(printed.contains("6416"), "{printed}");
    assert!(printed.contains("2026.12.23"), "{printed}");
}

#[test]
fn include_resolves_virtual_files_and_keeps_source_map() {
    let files = |path: &str, from: &str| match (path, from) {
        ("lib.mqh", "main.mq5") => {
            Some("#define LIB_VALUE 42\nint Helper() { return LIB_VALUE; }\n".to_owned())
        }
        ("nested.mqh", "lib.mqh") => Some("int Nested = 7;\n".to_owned()),
        _ => None,
    };
    let source = "#include \"lib.mqh\"\nint Main() { return Helper() + Nested; }\n";
    let result = parse_with(source, &files, false);
    assert!(
        result.diagnostics.is_empty(),
        "{}",
        result.render_diagnostics()
    );
    assert!(result.source_map.len() >= 2);
    let printed = pretty_print(&result.tree, &result.interner);
    assert!(
        printed.contains("LIB_VALUE") || printed.contains("42"),
        "{printed}"
    );
}

#[test]
fn include_error_spans_point_into_included_file() {
    let files = |path: &str, _from: &str| match path {
        "broken.mqh" => Some("int good = 1;\nint bad = ;\n".to_owned()),
        _ => None,
    };
    let result = parse_with("#include \"broken.mqh\"\n", &files, false);
    let error = result
        .diagnostics
        .iter()
        .find(|d| d.is_error())
        .expect("error in include");
    let (line, _col) = result.source_map.line_col(error.span).expect("line");
    assert_eq!(line, 2);
    let name = result.source_map.name(error.span.file);
    assert_eq!(name, "broken.mqh");
}

#[test]
fn include_missing_cycle_depth_and_limits() {
    assert!(codes("#include \"missing.mqh\"\n").contains(&Code::IncludeNotFound));
    assert!(codes("#include lib.mqh\n").contains(&Code::MalformedInclude));
    assert!(codes("#include <missing.mqh\n").contains(&Code::MalformedInclude));

    let files = |path: &str, _from: &str| match path {
        "a.mqh" => Some("#include \"a.mqh\"\n".to_owned()),
        "loop1.mqh" => Some("#include \"loop2.mqh\"\n".to_owned()),
        "loop2.mqh" => Some("#include \"loop1.mqh\"\n".to_owned()),
        _ => None,
    };
    let result = parse_with("#include \"a.mqh\"\n", &files, false);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == Code::IncludeCycle),
        "{}",
        result.render_diagnostics()
    );
    let result = parse_with("#include \"loop1.mqh\"\n", &files, false);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == Code::IncludeCycle),
        "{}",
        result.render_diagnostics()
    );

    // Depth limit: chain of includes.
    let deep = |path: &str, _from: &str| {
        let number: u32 = path.strip_prefix("f")?.strip_suffix(".mqh")?.parse().ok()?;
        if number < 100 {
            Some(format!("#include \"f{}.mqh\"\n", number + 1))
        } else {
            Some("int bottom = 1;\n".to_owned())
        }
    };
    let options = ParseOptions {
        files: &deep,
        limits: Limits {
            max_include_depth: 4,
            ..Limits::default()
        },
        ..ParseOptions::default()
    };
    let result = parse("#include \"f0.mqh\"\n", &options);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == Code::IncludeDepthExceeded),
        "{}",
        result.render_diagnostics()
    );

    let options = ParseOptions {
        files: &deep,
        limits: Limits {
            max_includes: 2,
            ..Limits::default()
        },
        ..ParseOptions::default()
    };
    let result = parse("#include \"f0.mqh\"\n", &options);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == Code::IncludeLimitExceeded),
        "{}",
        result.render_diagnostics()
    );
}

#[test]
fn include_guard_works() {
    let files = |path: &str, _from: &str| match path {
        "guard.mqh" => {
            Some("#ifndef GUARD_MQH\n#define GUARD_MQH\nint Guarded = 1;\n#endif\n".to_owned())
        }
        _ => None,
    };
    let result = parse_with(
        "#include \"guard.mqh\"\n#include \"guard.mqh\"\nint x = Guarded;\n",
        &files,
        false,
    );
    assert!(
        result.diagnostics.is_empty(),
        "{}",
        result.render_diagnostics()
    );
}

#[test]
fn properties_are_collected() {
    let result = ok(
        "#property indicator_chart_window\n#property indicator_buffers 2\n#property indicator_color1 clrRed, clrGreen\n#property description \"first\"\n#property description \"second\"\nint x = 1;\n",
    );
    assert_eq!(result.tree.properties.len(), 5);
    let printed = pretty_print(&result.tree, &result.interner);
    assert!(
        printed.contains("#property indicator_chart_window"),
        "{printed}"
    );
    assert!(printed.contains("indicator_color1 clrRed"), "{printed}");
    assert!(printed.contains("clrGreen"), "{printed}");
    assert!(
        printed.contains("#property description \"first\""),
        "{printed}"
    );
}

#[test]
fn refusals_are_named_diagnostics() {
    let files = |_path: &str, _from: &str| None;
    let result = parse_with(
        r#"
#import "user32.dll"
int MessageBoxA(int h, string text, string caption, int flags);
#import
#resource "\\Images\\test.bmp"
#pragma optimize on
#include <missing.mqh>
int x = 1;
"#,
        &files,
        false,
    );
    let codes: Vec<Code> = result.diagnostics.iter().map(|d| d.code).collect();
    assert!(codes.contains(&Code::ImportRefused), "{:?}", codes);
    assert!(codes.contains(&Code::ResourceRefused), "{:?}", codes);
    assert!(codes.contains(&Code::PragmaRefused), "{:?}", codes);
    assert!(codes.contains(&Code::IncludeNotFound), "{:?}", codes);
    assert!(result.diagnostics.iter().all(Diagnostic::is_error));
}

#[test]
fn unknown_directives_and_conditional_balance_errors() {
    assert!(codes("#frobnicate 1\n").contains(&Code::UnknownDirective));
    assert!(codes("#else\n").contains(&Code::ConditionalBalance));
    assert!(codes("#endif\n").contains(&Code::ConditionalBalance));
    assert!(codes("#ifdef X\nint a = 1;\n").contains(&Code::ConditionalBalance));
    assert!(codes("#ifdef X\n#else\n#else\n#endif\n").contains(&Code::ConditionalBalance));
    assert!(codes("#ifdef 123\n#endif\n").contains(&Code::MalformedConditional));
}

#[test]
fn macro_expansion_errors_point_at_invocation_in_original_text() {
    let files = |_path: &str, _from: &str| None;
    let result = parse_with(
        "#define BAD )\nint good = 1;\nint broken = BAD;\n",
        &files,
        false,
    );
    let error = result
        .diagnostics
        .iter()
        .find(|d| d.is_error())
        .expect("parse error");
    let (line, _) = result.source_map.line_col(error.span).expect("line");
    assert_eq!(line, 3, "{}", result.render_diagnostics());
}

#[test]
fn macro_expansion_limit_terminates() {
    let files = |_path: &str, _from: &str| None;
    let mut source = String::new();
    for index in 0..=5 {
        source.push_str(&format!("#define M{index} M{}\n", index + 1));
    }
    source.push_str("#define M6 1\nint a = M0;\n");
    let options = ParseOptions {
        files: &files,
        limits: Limits {
            max_macro_depth: 3,
            ..Limits::default()
        },
        ..ParseOptions::default()
    };
    let result = parse(&source, &options);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == Code::MacroExpansionLimit),
        "{}",
        result.render_diagnostics()
    );
}

#[test]
fn preprocess_entry_point_exposes_tokens_and_properties() {
    let mut interner = degenview_mql::Interner::new();
    let mut sources = SourceMap::new();
    let mut diagnostics = Vec::new();
    let files = |_path: &str, _from: &str| None;
    let options = PreprocessOptions {
        files: &files,
        root_name: "x.mq5",
        ..PreprocessOptions::default()
    };
    let preprocessed = preprocess(
        "#define N 1\nint a = N;\n#property foo\n",
        &options,
        &Limits::DEFAULT,
        &mut interner,
        &mut sources,
        &mut diagnostics,
    );
    assert!(diagnostics.is_empty());
    assert_eq!(preprocessed.properties.len(), 1);
    assert!(
        preprocessed
            .tokens
            .iter()
            .any(|token| matches!(token.kind, degenview_mql::TokenKind::IntLit(1)))
    );
}
