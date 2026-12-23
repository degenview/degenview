use degenview_mql::syntax::lexer::lex;
use degenview_mql::{Code, FileId, Interner, Keyword, Limits, Punct, TokenKind};

fn tokenize(source: &str) -> (Vec<TokenKind>, Vec<Code>, Interner) {
    let mut interner = Interner::new();
    let mut diagnostics = Vec::new();
    let tokens = lex(
        source,
        FileId::ROOT,
        &mut interner,
        &mut diagnostics,
        &Limits::DEFAULT,
    );
    let kinds = tokens.iter().map(|token| token.kind).collect();
    let codes = diagnostics.iter().map(|d| d.code).collect();
    (kinds, codes, interner)
}

fn kinds_without_trivia(source: &str) -> Vec<TokenKind> {
    let (kinds, codes, _) = tokenize(source);
    assert!(codes.is_empty(), "lex diagnostics: {codes:?}");
    kinds
        .into_iter()
        .filter(|kind| !matches!(kind, TokenKind::Newline | TokenKind::Eof))
        .collect()
}

#[test]
fn lexes_keywords_identifiers_and_punctuation() {
    let kinds = kinds_without_trivia("int value = 0; if(value >= 10) value++;");
    assert_eq!(kinds[0], TokenKind::Keyword(Keyword::Int));
    assert!(matches!(kinds[1], TokenKind::Ident(_)));
    assert_eq!(kinds[2], TokenKind::Punct(Punct::Eq));
    assert_eq!(kinds[3], TokenKind::IntLit(0));
    assert_eq!(kinds[4], TokenKind::Punct(Punct::Semicolon));
    assert!(kinds.contains(&TokenKind::Punct(Punct::PlusPlus)));
    assert!(kinds.contains(&TokenKind::Punct(Punct::GtEq)));
}

#[test]
fn lexes_all_operators_longest_match() {
    let source = "++ -- += -= *= /= %= &= |= ^= <<= >>= == != <= >= && || << >> :: ## ... ->";
    let (kinds, codes, _) = tokenize(source);
    assert!(codes.is_empty(), "unexpected diagnostics {codes:?}");
    let tokens: Vec<TokenKind> = kinds
        .into_iter()
        .filter(|kind| !matches!(kind, TokenKind::Newline | TokenKind::Eof))
        .collect();
    let expected = [
        Punct::PlusPlus,
        Punct::MinusMinus,
        Punct::PlusEq,
        Punct::MinusEq,
        Punct::StarEq,
        Punct::SlashEq,
        Punct::PercentEq,
        Punct::AmpEq,
        Punct::PipeEq,
        Punct::CaretEq,
        Punct::ShlEq,
        Punct::ShrEq,
        Punct::EqEq,
        Punct::BangEq,
        Punct::LtEq,
        Punct::GtEq,
        Punct::AmpAmp,
        Punct::PipePipe,
        Punct::Shl,
        Punct::Shr,
        Punct::ColonColon,
        Punct::HashHash,
        Punct::Ellipsis,
        Punct::Minus,
        Punct::Gt,
    ];
    assert_eq!(tokens.len(), expected.len(), "{tokens:?}");
    for (kind, punct) in tokens.iter().zip(expected) {
        assert_eq!(*kind, TokenKind::Punct(punct));
    }
}

#[test]
fn lexes_numeric_literals() {
    let kinds = kinds_without_trivia("0 42 0xFF 0X1a 1.5 .5 5. 1e3 2.5E-2");
    let values: Vec<TokenKind> = kinds
        .into_iter()
        .filter(|kind| !matches!(kind, TokenKind::Punct(Punct::Semicolon)))
        .collect();
    assert_eq!(
        values,
        vec![
            TokenKind::IntLit(0),
            TokenKind::IntLit(42),
            TokenKind::IntLit(255),
            TokenKind::IntLit(26),
            TokenKind::FloatLit(1.5),
            TokenKind::FloatLit(0.5),
            TokenKind::FloatLit(5.0),
            TokenKind::FloatLit(1000.0),
            TokenKind::FloatLit(0.025),
        ]
    );
}

#[test]
fn lexes_strings_characters_dates_colors_and_binary() {
    let source =
        r#""hello\nworld" 'A' '\x263A' D'2026.12.23 11:30:59' C'255,128,0' B'1010' "a" "b""#;
    let (kinds, codes, interner) = tokenize(source);
    assert!(codes.is_empty(), "{codes:?}");
    let tokens: Vec<TokenKind> = kinds
        .into_iter()
        .filter(|kind| !matches!(kind, TokenKind::Newline | TokenKind::Eof))
        .collect();
    match tokens[0] {
        TokenKind::StringLit(symbol) => assert_eq!(interner.resolve(symbol), "hello\nworld"),
        other => panic!("expected string, got {other:?}"),
    }
    assert_eq!(tokens[1], TokenKind::CharLit(65));
    assert_eq!(tokens[2], TokenKind::CharLit(0x263A));
    // 2026-12-23 11:30:59 UTC
    assert!(
        matches!(tokens[3], TokenKind::DateLit(value) if value == 1798025459),
        "{:?}",
        tokens[3]
    );
    // red=255, green=128, blue=0 => 0x0080FF
    assert_eq!(tokens[4], TokenKind::ColorLit(0x0080FF));
    assert_eq!(tokens[5], TokenKind::IntLit(10));
    match tokens[6] {
        TokenKind::StringLit(symbol) => assert_eq!(interner.resolve(symbol), "a"),
        other => panic!("expected string, got {other:?}"),
    }
}

#[test]
fn string_escapes_and_unknown_escape_diagnostic() {
    let (kinds, codes, interner) = tokenize(r#""tab\there\\quote\"end\q""#);
    assert!(codes.contains(&Code::InvalidEscape), "{codes:?}");
    let string = kinds
        .iter()
        .find_map(|kind| match kind {
            TokenKind::StringLit(symbol) => Some(*symbol),
            _ => None,
        })
        .expect("string");
    assert_eq!(interner.resolve(string), "tab\there\\quote\"endq");
}

#[test]
fn lexes_comments_line_continuations_and_newlines() {
    let source = "int a = 1; // comment\n/* block\ncomment */ int b = 2;\nint c = \\\n3;";
    let (kinds, codes, _) = tokenize(source);
    assert!(codes.is_empty(), "{codes:?}");
    let newlines = kinds
        .iter()
        .filter(|kind| **kind == TokenKind::Newline)
        .count();
    // One newline after line 1, one after line 2, none for the continuation line consumed, one
    // after line 3 ends.
    assert!(newlines >= 2, "{kinds:?}");
    let ints: Vec<u64> = kinds
        .iter()
        .filter_map(|kind| match kind {
            TokenKind::IntLit(value) => Some(*value),
            _ => None,
        })
        .collect();
    assert_eq!(ints, vec![1, 2, 3]);
}

#[test]
fn reports_literal_and_character_errors_without_panicking() {
    let cases: &[(&str, Code)] = &[
        ("\"unterminated", Code::UnterminatedLiteral),
        ("'x", Code::UnterminatedLiteral),
        ("/* unterminated", Code::UnterminatedLiteral),
        ("0x", Code::MalformedLiteral),
        ("9999999999999999999999999999", Code::MalformedLiteral),
        ("D'2026.13.40'", Code::MalformedLiteral),
        ("C'300,0,0'", Code::MalformedLiteral),
        ("B'102'", Code::MalformedLiteral),
        ("''", Code::MalformedLiteral),
        ("'ab'", Code::MalformedLiteral),
        ("1e", Code::MalformedLiteral),
    ];
    for (source, expected) in cases {
        let (_, codes, _) = tokenize(source);
        assert!(
            codes.contains(expected),
            "source {source:?}: expected {expected:?}, got {codes:?}"
        );
    }
}

#[test]
fn invalid_characters_are_reported_and_skipped() {
    let (kinds, codes, _) = tokenize("int @ x = 1;");
    assert!(codes.contains(&Code::InvalidCharacter));
    assert!(
        kinds
            .iter()
            .any(|kind| matches!(kind, TokenKind::IntLit(1)))
    );
}

#[test]
fn token_limit_stops_lexing() {
    let mut interner = Interner::new();
    let mut diagnostics = Vec::new();
    let limits = Limits {
        max_tokens: 5,
        ..Limits::default()
    };
    let tokens = lex(
        "int a = 1; int b = 2; int c = 3;",
        FileId::ROOT,
        &mut interner,
        &mut diagnostics,
        &limits,
    );
    assert!(diagnostics.iter().any(|d| d.code == Code::SourceLimit));
    assert!(tokens.len() <= 6);
    assert_eq!(tokens.last().map(|token| token.kind), Some(TokenKind::Eof));
}

#[test]
fn source_limit_truncates_on_char_boundary() {
    let mut interner = Interner::new();
    let mut diagnostics = Vec::new();
    let limits = Limits {
        max_source_bytes: 10,
        ..Limits::default()
    };
    let source = "int x = \"αβγδεζη\";";
    let tokens = lex(
        source,
        FileId::ROOT,
        &mut interner,
        &mut diagnostics,
        &limits,
    );
    assert!(diagnostics.iter().any(|d| d.code == Code::SourceLimit));
    assert!(!tokens.is_empty());
}
