use degenview_mql::syntax::lexer::lex;
use degenview_mql::{FileId, Interner, Limits, ParseOptions, ParseResult, parse, pretty_print};

fn parse_small(source: &str) -> ParseResult {
    let options = ParseOptions {
        limits: Limits::SMALL,
        ..ParseOptions::default()
    };
    parse(source, &options)
}

/// Parse, render every diagnostic, pretty print, parse the printed tree again and lex directly.
/// Any panic (including inside the standard library from bad indexing or recursion) fails the
/// test; the assertions also guard against unbounded diagnostics or runaway output.
fn exercise(source: &str) {
    let mut interner = Interner::new();
    let mut diagnostics = Vec::new();
    let _tokens = lex(
        source,
        FileId::ROOT,
        &mut interner,
        &mut diagnostics,
        &Limits::SMALL,
    );
    assert!(diagnostics.len() < 1_000);
    for diagnostic in &diagnostics {
        let _ = diagnostic.render(&degenview_mql::SourceMap::new());
    }

    let result = parse_small(source);
    assert!(result.diagnostics.len() < 2_000, "too many diagnostics");
    for diagnostic in &result.diagnostics {
        let rendered = diagnostic.render(&result.source_map);
        assert!(!rendered.is_empty());
    }
    let printed = pretty_print(&result.tree, &result.interner);
    let second = parse_small(&printed);
    assert!(second.diagnostics.len() < 2_000);
    let _ = pretty_print(&second.tree, &second.interner);
    let _ = result.symbol_catalog();

    let checked = result.check();
    assert!(
        checked.diagnostics.len() < 1_000,
        "too many check diagnostics"
    );
    for diagnostic in &checked.diagnostics {
        let _ = diagnostic.render(&result.source_map);
    }
    let checked_printed = second.check();
    assert!(checked_printed.diagnostics.len() < 1_000);
    let lowered = degenview_mql::lower(checked.program);
    assert!(lowered.program.info.expr_types.len() >= lowered.call_targets.len());
    let lowered_printed = degenview_mql::lower(checked_printed.program);
    let _ = lowered_printed.call_targets.len();
}

fn corpus_valid_sources() -> Vec<&'static str> {
    vec![
        include_str!("../corpus/valid/basics.mq5"),
        include_str!("../corpus/valid/classes.mq5"),
        include_str!("../corpus/valid/preprocessor.mq5"),
        include_str!("../corpus/valid/indicator_average.mq5"),
    ]
}

mod proptest_fuzz {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn arbitrary_text_never_panics(chars in proptest::collection::vec(any::<char>(), 0..240)) {
            let source: String = chars.into_iter().collect();
            exercise(&source);
        }

        #[test]
        fn token_soup_never_panics(pieces in proptest::collection::vec(
            prop_oneof![
                Just("int"), Just("double"), Just("void"), Just("class"), Just("struct"),
                Just("enum"), Just("template"), Just("typename"), Just("if"), Just("else"),
                Just("for"), Just("while"), Just("switch"), Just("case"), Just("return"),
                Just("operator"), Just("new"), Just("delete"), Just("this"), Just("NULL"),
                Just("true"), Just("false"), Just("const"), Just("static"), Just("input"),
                Just("sinput"), Just("("), Just(")"), Just("{"), Just("}"), Just("["),
                Just("]"), Just(";"), Just(","), Just(":"), Just("::"), Just("."),
                Just("="), Just("=="), Just("!="), Just("<"), Just(">"), Just("<<"),
                Just(">>"), Just("&&"), Just("||"), Just("+"), Just("-"), Just("*"),
                Just("/"), Just("%"), Just("&"), Just("|"), Just("^"), Just("~"),
                Just("!"), Just("?"), Just("++"), Just("--"), Just("##"), Just("#define"),
                Just("#undef"), Just("#ifdef"), Just("#ifndef"), Just("#if"), Just("#elif"),
                Just("#else"), Just("#endif"), Just("#include"), Just("#property"),
                Just("#import"), Just("#resource"), Just("#pragma"), Just("\"x\""),
                Just("'a'"), Just("D'2026.01.01'"), Just("C'1,2,3'"), Just("B'101'"),
                Just("0x1F"), Just("1.5e2"), Just("/*"), Just("*/"), Just("//"), Just("\\"),
                Just("\n"), Just(" "), Just("_x"), Just("α"), Just("A"), Just("B1"),
            ],
            0..120
        )) {
            let source: String = pieces.into_iter().collect();
            exercise(&source);
        }
    }
}

fn xorshift(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

#[test]
fn structured_mutation_fuzz_never_panics() {
    let seeds = corpus_valid_sources();
    let pieces: &[&str] = &[
        "#define", "#if", "#endif", "#include", "\"", "'", "/*", "*/", "//", "\\", "\n", "{", "}",
        "(", ")", "[", "]", ";", ",", ":", "::", "=", "++", "--", "template", "class", "operator",
        "new", "delete", "input", "group", "D'", "C'", "B'", "α", "@", "#", "##", "1e", "0x",
        "'\\", "sizeof", "return", "else", "case", "default",
    ];
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    for iteration in 0..1_500u32 {
        let seed = seeds[(iteration as usize) % seeds.len()];
        let mut source = seed.to_owned();
        let mutations = 1 + (xorshift(&mut state) % 5) as usize;
        for _ in 0..mutations {
            if source.is_empty() {
                source.push_str(pieces[0]);
                continue;
            }
            // Choose a character boundary.
            let mut offset = (xorshift(&mut state) as usize) % source.len();
            while offset > 0 && !source.is_char_boundary(offset) {
                offset -= 1;
            }
            let kind = xorshift(&mut state) % 3;
            match kind {
                0 => {
                    // Delete a few characters.
                    let length =
                        ((xorshift(&mut state) % 8) as usize + 1).min(source.len() - offset);
                    let mut end = offset + length;
                    while end > offset && !source.is_char_boundary(end) {
                        end -= 1;
                    }
                    source.replace_range(offset..end, "");
                }
                1 => {
                    let piece = pieces[(xorshift(&mut state) as usize) % pieces.len()];
                    source.insert_str(offset, piece);
                }
                _ => {
                    let piece = pieces[(xorshift(&mut state) as usize) % pieces.len()];
                    let mut end = offset;
                    if end < source.len() {
                        let ch = source[offset..].chars().next().unwrap_or('x');
                        end += ch.len_utf8();
                    }
                    source.replace_range(offset..end, piece);
                }
            }
            if source.len() > 20_000 {
                source.truncate(20_000);
            }
        }
        exercise(&source);
    }
}

#[test]
fn deep_nesting_is_bounded_without_stack_overflow() {
    let cases: Vec<String> = vec![
        "(".repeat(5_000) + "1" + &")".repeat(5_000),
        "{".repeat(5_000) + &"}".repeat(5_000),
        "if(1)".repeat(5_000),
        "-".repeat(5_000) + "1;",
        "array<".repeat(2_000) + "int" + &">".repeat(2_000) + " x;",
        "template<".repeat(1_000),
        "namespace A {".repeat(2_000),
        "#if 1\n".repeat(1_000) + &"#endif\n".repeat(1_000),
        "#define A(".repeat(1_000),
        "\"".repeat(2_000),
        "/*".repeat(2_000),
        "1+".repeat(10_000) + "1",
    ];
    for source in &cases {
        exercise(source);
    }
}

#[test]
fn long_flat_inputs_are_linear_and_bounded() {
    // A long but shallow input: must parse quickly and not overflow.
    let source = format!("int x = {};", "1+".repeat(4_000) + "1");
    let result = parse(
        &source,
        &ParseOptions {
            limits: Limits::SMALL,
            ..ParseOptions::default()
        },
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == degenview_mql::Code::NodeLimit)
    );
}
