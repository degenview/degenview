//! Hand-written lexer for MQL5 (including the few preprocessor tokens `#`, `##` and newlines).
//!
//! The lexer never panics: it works on byte offsets with checked access and advances past any
//! character it cannot classify, recording a diagnostic with the original span.

use crate::diagnostic::{Code, Diagnostic};
use crate::intern::Interner;
use crate::limits::Limits;
use crate::span::{FileId, Span};
use crate::syntax::token::{Keyword, Punct, Token, TokenKind};

pub struct Lexer<'a> {
    source: &'a str,
    bytes: &'a [u8],
    file: FileId,
    pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(source: &'a str, file: FileId) -> Self {
        Self {
            source,
            bytes: source.as_bytes(),
            file,
            pos: 0,
        }
    }

    fn peek(&self, ahead: usize) -> Option<u8> {
        self.bytes.get(self.pos.checked_add(ahead)?).copied()
    }

    fn current(&self) -> Option<u8> {
        self.peek(0)
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.current()?;
        self.pos = self.pos.saturating_add(1);
        Some(byte)
    }

    fn bytes_at(&self, start: usize, end: usize) -> &'a [u8] {
        self.bytes.get(start..end).unwrap_or(&[])
    }

    fn text_between(&self, start: usize, end: usize) -> &'a str {
        if start > end || end > self.source.len() {
            return "";
        }
        self.source.get(start..end).unwrap_or("")
    }

    fn span(&self, start: usize, end: usize) -> Span {
        Span::new(
            self.file,
            u32::try_from(start).unwrap_or(u32::MAX),
            u32::try_from(end).unwrap_or(u32::MAX),
        )
    }

    fn push(
        &self,
        tokens: &mut Vec<Token>,
        interner: &mut Interner,
        kind: TokenKind,
        start: usize,
        end: usize,
    ) -> bool {
        let text = interner.intern(self.text_between(start, end));
        tokens.push(Token::new(kind, self.span(start, end), text));
        true
    }

    /// Tokenize until the end of the source. `Newline` tokens are kept for the preprocessor.
    pub fn run(
        mut self,
        interner: &mut Interner,
        diagnostics: &mut Vec<Diagnostic>,
        limits: &Limits,
    ) -> Vec<Token> {
        let mut tokens = Vec::new();
        loop {
            if tokens.len() >= limits.max_tokens {
                diagnostics.push(Diagnostic::error(
                    Code::SourceLimit,
                    self.span(self.pos, self.pos),
                    format!(
                        "token limit of {} exceeded; the rest of the file is ignored",
                        limits.max_tokens
                    ),
                ));
                let text = interner.intern("");
                tokens.push(Token::new(
                    TokenKind::Eof,
                    self.span(self.pos, self.pos),
                    text,
                ));
                return tokens;
            }
            if !self.next_token(&mut tokens, interner, diagnostics) {
                let text = interner.intern("");
                tokens.push(Token::new(
                    TokenKind::Eof,
                    self.span(self.pos, self.pos),
                    text,
                ));
                return tokens;
            }
        }
    }

    /// Lex one token (or skip whitespace/comments). Returns false at end of input.
    fn next_token(
        &mut self,
        tokens: &mut Vec<Token>,
        interner: &mut Interner,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        loop {
            let Some(byte) = self.current() else {
                return false;
            };
            match byte {
                b' ' | b'\t' | 0x0b | 0x0c => {
                    self.pos = self.pos.saturating_add(1);
                }
                b'\r' | b'\n' => {
                    let start = self.pos;
                    if byte == b'\r' && self.peek(1) == Some(b'\n') {
                        self.pos = self.pos.saturating_add(2);
                    } else {
                        self.pos = self.pos.saturating_add(1);
                    }
                    self.push(tokens, interner, TokenKind::Newline, start, self.pos);
                    return true;
                }
                b'\\' => {
                    // Line continuation: backslash, optional CR, LF.
                    let after = match self.peek(1) {
                        Some(b'\n') => Some(self.pos.saturating_add(2)),
                        Some(b'\r') if self.peek(2) == Some(b'\n') => {
                            Some(self.pos.saturating_add(3))
                        }
                        _ => None,
                    };
                    if let Some(next) = after {
                        self.pos = next;
                        continue;
                    }
                    let start = self.pos;
                    self.pos = self.pos.saturating_add(1);
                    diagnostics.push(Diagnostic::error(
                        Code::InvalidCharacter,
                        self.span(start, self.pos),
                        "a backslash is only valid at the end of a line as a continuation",
                    ));
                }
                b'/' => {
                    if self.peek(1) == Some(b'/') {
                        self.pos = self.pos.saturating_add(2);
                        while let Some(c) = self.current() {
                            if c == b'\n' || c == b'\r' {
                                break;
                            }
                            self.pos = self.pos.saturating_add(1);
                        }
                    } else if self.peek(1) == Some(b'*') {
                        let start = self.pos;
                        self.pos = self.pos.saturating_add(2);
                        let mut closed = false;
                        while self.pos < self.source.len() {
                            if self.current() == Some(b'*') && self.peek(1) == Some(b'/') {
                                self.pos = self.pos.saturating_add(2);
                                closed = true;
                                break;
                            }
                            let next = self.current().map_or(1, |c| {
                                if c < 0x80 {
                                    1
                                } else {
                                    self.source
                                        .get(self.pos..)
                                        .and_then(|rest| rest.chars().next())
                                        .map_or(1, char::len_utf8)
                                }
                            });
                            self.pos = self.pos.saturating_add(next);
                        }
                        if !closed {
                            diagnostics.push(Diagnostic::error(
                                Code::UnterminatedLiteral,
                                self.span(start, self.pos),
                                "unterminated block comment",
                            ));
                        }
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        let start = self.pos;
        let Some(byte) = self.current() else {
            return false;
        };

        // Identifiers and keywords, including literal prefixes D'...', C'...', B'...'.
        if is_ident_start(byte) {
            if let Some((kind_start, kind)) = self.literal_prefix_kind() {
                return self.lex_prefixed_literal(tokens, interner, diagnostics, kind_start, kind);
            }
            self.pos = self.pos.saturating_add(1);
            while let Some(c) = self.current() {
                if is_ident_continue(c) {
                    self.pos = self.pos.saturating_add(1);
                } else {
                    break;
                }
            }
            let raw = self.text_between(start, self.pos);
            let text = interner.intern(raw);
            if let Some(keyword) = Keyword::from_spelling(raw) {
                tokens.push(Token::new(
                    TokenKind::Keyword(keyword),
                    self.span(start, self.pos),
                    text,
                ));
            } else {
                tokens.push(Token::new(
                    TokenKind::Ident(text),
                    self.span(start, self.pos),
                    text,
                ));
            }
            return true;
        }

        if byte.is_ascii_digit()
            || (byte == b'.' && self.peek(1).is_some_and(|next| next.is_ascii_digit()))
        {
            return self.lex_number(tokens, interner, diagnostics, start);
        }

        match byte {
            b'"' => self.lex_string(tokens, interner, diagnostics, start),
            b'\'' => self.lex_char(tokens, interner, diagnostics, start),
            _ => self.lex_punct(tokens, interner, diagnostics, start),
        }
    }

    fn literal_prefix_kind(&self) -> Option<(LiteralKind, LiteralKind)> {
        let first = self.current()?;
        if self.peek(1) != Some(b'\'') {
            return None;
        }
        let kind = match first {
            b'D' | b'd' => LiteralKind::Date,
            b'C' | b'c' => LiteralKind::Color,
            b'B' | b'b' => LiteralKind::Binary,
            _ => return None,
        };
        // Avoid treating an identifier such as `Data'x'` as a prefix: the prefix is one letter.
        let before_ok =
            self.pos == 0 || self.peek_back().is_none_or(|prev| !is_ident_continue(prev));
        if before_ok { Some((kind, kind)) } else { None }
    }

    fn peek_back(&self) -> Option<u8> {
        self.pos
            .checked_sub(1)
            .and_then(|index| self.bytes.get(index).copied())
    }

    fn lex_prefixed_literal(
        &mut self,
        tokens: &mut Vec<Token>,
        interner: &mut Interner,
        diagnostics: &mut Vec<Diagnostic>,
        _kind_start: LiteralKind,
        kind: LiteralKind,
    ) -> bool {
        let start = self.pos;
        // prefix letter and quote
        self.pos = self.pos.saturating_add(2);
        let content_start = self.pos;
        let mut terminated = false;
        while let Some(c) = self.current() {
            if c == b'\'' {
                terminated = true;
                break;
            }
            if c == b'\n' || c == b'\r' {
                break;
            }
            self.pos = self.pos.saturating_add(1);
        }
        let content_end = self.pos;
        if terminated {
            self.pos = self.pos.saturating_add(1); // closing quote
        }
        let content = self.text_between(content_start, content_end);
        if !terminated {
            diagnostics.push(Diagnostic::error(
                Code::UnterminatedLiteral,
                self.span(start, self.pos),
                match kind {
                    LiteralKind::Date => "unterminated date literal",
                    LiteralKind::Color => "unterminated colour literal",
                    LiteralKind::Binary => "unterminated binary literal",
                },
            ));
        }
        let (token_kind, value_ok) = match kind {
            LiteralKind::Date => match parse_date_literal(content) {
                Some(seconds) => (TokenKind::DateLit(seconds), true),
                None => (TokenKind::DateLit(0), false),
            },
            LiteralKind::Color => match parse_color_literal(content) {
                Some(color) => (TokenKind::ColorLit(color), true),
                None => (TokenKind::ColorLit(0), false),
            },
            LiteralKind::Binary => match parse_binary_literal(content) {
                Some(value) => (TokenKind::IntLit(value), true),
                None => (TokenKind::IntLit(0), false),
            },
        };
        if !value_ok && terminated {
            diagnostics.push(Diagnostic::error(
                Code::MalformedLiteral,
                self.span(start, self.pos),
                match kind {
                    LiteralKind::Date => "invalid date literal; expected D'yyyy.mm.dd hh:mi:ss'",
                    LiteralKind::Color => {
                        "invalid colour literal; expected C'r,g,b' with components 0..255"
                    }
                    LiteralKind::Binary => {
                        "invalid binary literal; expected B'1010' with at least one bit"
                    }
                },
            ));
        }
        self.push(tokens, interner, token_kind, start, self.pos);
        true
    }

    fn lex_string(
        &mut self,
        tokens: &mut Vec<Token>,
        interner: &mut Interner,
        diagnostics: &mut Vec<Diagnostic>,
        start: usize,
    ) -> bool {
        self.pos = self.pos.saturating_add(1); // opening quote
        let mut value = String::new();
        let mut terminated = false;
        while let Some(c) = self.current() {
            if c == b'"' {
                self.pos = self.pos.saturating_add(1);
                terminated = true;
                break;
            }
            if c == b'\n' || c == b'\r' {
                break;
            }
            if c == b'\\' {
                self.pos = self.pos.saturating_add(1);
                if let Some(escaped) = self.lex_escape(diagnostics, start) {
                    value.push(escaped);
                }
                continue;
            }
            let ch = self
                .source
                .get(self.pos..)
                .and_then(|rest| rest.chars().next());
            match ch {
                Some(ch) => {
                    value.push(ch);
                    self.pos = self.pos.saturating_add(ch.len_utf8());
                }
                None => {
                    self.pos = self.pos.saturating_add(1);
                }
            }
        }
        if !terminated {
            diagnostics.push(Diagnostic::error(
                Code::UnterminatedLiteral,
                self.span(start, self.pos),
                "unterminated string literal",
            ));
        }
        let symbol = interner.intern(&value);
        self.push(
            tokens,
            interner,
            TokenKind::StringLit(symbol),
            start,
            self.pos,
        );
        true
    }

    fn lex_char(
        &mut self,
        tokens: &mut Vec<Token>,
        interner: &mut Interner,
        diagnostics: &mut Vec<Diagnostic>,
        start: usize,
    ) -> bool {
        self.pos = self.pos.saturating_add(1); // opening quote
        let mut chars: Vec<char> = Vec::new();
        let mut terminated = false;
        while let Some(c) = self.current() {
            if c == b'\'' {
                self.pos = self.pos.saturating_add(1);
                terminated = true;
                break;
            }
            if c == b'\n' || c == b'\r' {
                break;
            }
            if c == b'\\' {
                self.pos = self.pos.saturating_add(1);
                if let Some(escaped) = self.lex_escape(diagnostics, start) {
                    chars.push(escaped);
                }
                continue;
            }
            let ch = self
                .source
                .get(self.pos..)
                .and_then(|rest| rest.chars().next());
            match ch {
                Some(ch) => {
                    chars.push(ch);
                    self.pos = self.pos.saturating_add(ch.len_utf8());
                }
                None => {
                    self.pos = self.pos.saturating_add(1);
                }
            }
        }
        let span = self.span(start, self.pos);
        if !terminated {
            diagnostics.push(Diagnostic::error(
                Code::UnterminatedLiteral,
                span,
                "unterminated character literal",
            ));
        }
        let value = match chars.as_slice() {
            [only] => {
                let code = *only as u32;
                if code <= 0xFFFF {
                    code as u16
                } else {
                    diagnostics.push(Diagnostic::error(
                        Code::MalformedLiteral,
                        span,
                        "character literal is outside the 0..65535 range of a character constant",
                    ));
                    0
                }
            }
            [] => {
                if terminated {
                    diagnostics.push(Diagnostic::error(
                        Code::MalformedLiteral,
                        span,
                        "empty character literal",
                    ));
                }
                0
            }
            _ => {
                diagnostics.push(Diagnostic::error(
                    Code::MalformedLiteral,
                    span,
                    "a character constant holds exactly one character",
                ));
                chars
                    .first()
                    .map_or(0, |ch| u16::try_from(*ch as u32).unwrap_or(0))
            }
        };
        self.push(tokens, interner, TokenKind::CharLit(value), start, self.pos);
        true
    }

    fn lex_escape(
        &mut self,
        diagnostics: &mut Vec<Diagnostic>,
        literal_start: usize,
    ) -> Option<char> {
        let escape_pos = self.pos;
        let Some(c) = self.bump() else {
            diagnostics.push(Diagnostic::error(
                Code::UnterminatedLiteral,
                self.span(literal_start, self.pos),
                "escape sequence is not finished",
            ));
            return None;
        };
        let ch = match c {
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'a' => '\u{0007}',
            b'b' => '\u{0008}',
            b'f' => '\u{000C}',
            b'v' => '\u{000B}',
            b'0'..=b'7' => {
                let mut value = u32::from(c - b'0');
                let mut digits = 1;
                while digits < 3 {
                    match self.current() {
                        Some(d @ b'0'..=b'7') => {
                            value = value.wrapping_mul(8).wrapping_add(u32::from(d - b'0'));
                            self.pos = self.pos.saturating_add(1);
                            digits += 1;
                        }
                        _ => break,
                    }
                }
                char::from_u32(value).unwrap_or('\u{FFFD}')
            }
            b'x' => {
                let mut value: u32 = 0;
                let mut digits = 0;
                while digits < 4 {
                    let Some(d) = self.current().and_then(hex_value) else {
                        break;
                    };
                    value = value.wrapping_mul(16).wrapping_add(u32::from(d));
                    self.pos = self.pos.saturating_add(1);
                    digits += 1;
                }
                if digits == 0 {
                    diagnostics.push(Diagnostic::error(
                        Code::InvalidEscape,
                        self.span(escape_pos, self.pos),
                        "\\x needs at least one hexadecimal digit",
                    ));
                    return None;
                }
                char::from_u32(value).unwrap_or('\u{FFFD}')
            }
            b'u' => {
                let mut value: u32 = 0;
                let mut digits = 0;
                while digits < 4 {
                    let Some(d) = self.current().and_then(hex_value) else {
                        break;
                    };
                    value = value.wrapping_mul(16).wrapping_add(u32::from(d));
                    self.pos = self.pos.saturating_add(1);
                    digits += 1;
                }
                if digits != 4 {
                    diagnostics.push(Diagnostic::error(
                        Code::InvalidEscape,
                        self.span(escape_pos, self.pos),
                        "\\u needs exactly four hexadecimal digits",
                    ));
                    return None;
                }
                char::from_u32(value).unwrap_or('\u{FFFD}')
            }
            b'\\' => '\\',
            b'\'' => '\'',
            b'"' => '"',
            b'?' => '?',
            other if other < 0x80 => {
                diagnostics.push(Diagnostic::error(
                    Code::InvalidEscape,
                    self.span(escape_pos, self.pos),
                    format!("unknown escape sequence \\{}", other as char),
                ));
                other as char
            }
            _ => {
                // Non-ASCII character after a backslash: take the whole character.
                let ch = self
                    .source
                    .get(escape_pos..)
                    .and_then(|rest| rest.chars().next())
                    .unwrap_or('\u{FFFD}');
                self.pos = escape_pos.saturating_add(ch.len_utf8());
                diagnostics.push(Diagnostic::error(
                    Code::InvalidEscape,
                    self.span(escape_pos, self.pos),
                    "unknown escape sequence",
                ));
                ch
            }
        };
        Some(ch)
    }

    fn lex_number(
        &mut self,
        tokens: &mut Vec<Token>,
        interner: &mut Interner,
        diagnostics: &mut Vec<Diagnostic>,
        start: usize,
    ) -> bool {
        let first = self.current();
        let second = self.peek(1);
        if first == Some(b'0') && matches!(second, Some(b'x' | b'X')) {
            self.pos = self.pos.saturating_add(2);
            let digits_start = self.pos;
            while self.current().is_some_and(|c| c.is_ascii_hexdigit()) {
                self.pos = self.pos.saturating_add(1);
            }
            let digits = self.text_between(digits_start, self.pos);
            let span = self.span(start, self.pos);
            let value = if digits.is_empty() {
                diagnostics.push(Diagnostic::warning(
                    Code::MalformedLiteral,
                    span,
                    "hexadecimal constant is incomplete; 0 assumed",
                ));
                Some(0)
            } else {
                parse_radix_u64(digits, 16)
            };
            let value = match value {
                Some(value) => value,
                None => {
                    diagnostics.push(Diagnostic::error(
                        Code::MalformedLiteral,
                        span,
                        "integer literal does not fit in 64 bits",
                    ));
                    u64::MAX
                }
            };
            self.push(tokens, interner, TokenKind::IntLit(value), start, self.pos);
            return true;
        }

        let mut float = false;
        while self.current().is_some_and(|c| c.is_ascii_digit()) {
            self.pos = self.pos.saturating_add(1);
        }
        if self.current() == Some(b'.') {
            float = true;
            self.pos = self.pos.saturating_add(1);
            while self.current().is_some_and(|c| c.is_ascii_digit()) {
                self.pos = self.pos.saturating_add(1);
            }
        }
        if matches!(self.current(), Some(b'e' | b'E')) {
            let mark = self.pos;
            self.pos = self.pos.saturating_add(1);
            if matches!(self.current(), Some(b'+' | b'-')) {
                self.pos = self.pos.saturating_add(1);
            }
            let digits_start = self.pos;
            while self.current().is_some_and(|c| c.is_ascii_digit()) {
                self.pos = self.pos.saturating_add(1);
            }
            if self.pos == digits_start {
                diagnostics.push(Diagnostic::error(
                    Code::MalformedLiteral,
                    self.span(start, self.pos),
                    "exponent has no digits",
                ));
                // Leave the `e` part consumed so we make progress.
                let _ = mark;
            }
            float = true;
        }
        let raw = self.text_between(start, self.pos);
        let span = self.span(start, self.pos);
        if float {
            let value = raw.parse::<f64>().unwrap_or(0.0);
            self.push(
                tokens,
                interner,
                TokenKind::FloatLit(value),
                start,
                self.pos,
            );
        } else {
            let value = match parse_radix_u64(raw, 10) {
                Some(value) => value,
                None => {
                    diagnostics.push(Diagnostic::error(
                        Code::MalformedLiteral,
                        span,
                        "integer literal does not fit in 64 bits",
                    ));
                    u64::MAX
                }
            };
            self.push(tokens, interner, TokenKind::IntLit(value), start, self.pos);
        }
        true
    }

    fn lex_punct(
        &mut self,
        tokens: &mut Vec<Token>,
        interner: &mut Interner,
        diagnostics: &mut Vec<Diagnostic>,
        start: usize,
    ) -> bool {
        let (punct, len) = match self.match_punct() {
            Some(found) => found,
            None => {
                // Unknown character (or a non-ASCII character outside strings/comments).
                let char_len = self
                    .source
                    .get(start..)
                    .and_then(|rest| rest.chars().next())
                    .map_or(1, char::len_utf8);
                self.pos = start.saturating_add(char_len);
                diagnostics.push(Diagnostic::error(
                    Code::InvalidCharacter,
                    self.span(start, self.pos),
                    "invalid character",
                ));
                return true;
            }
        };
        self.pos = start.saturating_add(len);
        self.push(tokens, interner, TokenKind::Punct(punct), start, self.pos);
        true
    }

    fn match_punct(&self) -> Option<(Punct, usize)> {
        let three = self.bytes_at(self.pos, self.pos.saturating_add(3));
        match three {
            b"<<=" => return Some((Punct::ShlEq, 3)),
            b">>=" => return Some((Punct::ShrEq, 3)),
            b"..." => return Some((Punct::Ellipsis, 3)),
            _ => {}
        }
        let two = self.bytes_at(self.pos, self.pos.saturating_add(2));
        let punct = match two {
            b"++" => Some(Punct::PlusPlus),
            b"--" => Some(Punct::MinusMinus),
            b"+=" => Some(Punct::PlusEq),
            b"-=" => Some(Punct::MinusEq),
            b"*=" => Some(Punct::StarEq),
            b"/=" => Some(Punct::SlashEq),
            b"%=" => Some(Punct::PercentEq),
            b"&=" => Some(Punct::AmpEq),
            b"|=" => Some(Punct::PipeEq),
            b"^=" => Some(Punct::CaretEq),
            b"==" => Some(Punct::EqEq),
            b"!=" => Some(Punct::BangEq),
            b"<=" => Some(Punct::LtEq),
            b">=" => Some(Punct::GtEq),
            b"&&" => Some(Punct::AmpAmp),
            b"||" => Some(Punct::PipePipe),
            b"<<" => Some(Punct::Shl),
            b">>" => Some(Punct::Shr),
            b"::" => Some(Punct::ColonColon),
            b"##" => Some(Punct::HashHash),
            _ => None,
        };
        if let Some(punct) = punct {
            return Some((punct, 2));
        }
        let single = match self.current()? {
            b'+' => Punct::Plus,
            b'-' => Punct::Minus,
            b'*' => Punct::Star,
            b'/' => Punct::Slash,
            b'%' => Punct::Percent,
            b'=' => Punct::Eq,
            b'<' => Punct::Lt,
            b'>' => Punct::Gt,
            b'!' => Punct::Bang,
            b'&' => Punct::Amp,
            b'|' => Punct::Pipe,
            b'^' => Punct::Caret,
            b'~' => Punct::Tilde,
            b'?' => Punct::Question,
            b':' => Punct::Colon,
            b';' => Punct::Semicolon,
            b',' => Punct::Comma,
            b'.' => Punct::Dot,
            b'(' => Punct::LParen,
            b')' => Punct::RParen,
            b'[' => Punct::LBracket,
            b']' => Punct::RBracket,
            b'{' => Punct::LBrace,
            b'}' => Punct::RBrace,
            b'#' => Punct::Hash,
            _ => return None,
        };
        Some((single, 1))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LiteralKind {
    Date,
    Color,
    Binary,
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn parse_radix_u64(digits: &str, radix: u32) -> Option<u64> {
    if digits.is_empty() {
        return None;
    }
    let mut value: u64 = 0;
    for byte in digits.bytes() {
        let digit = match byte {
            b'0'..=b'9' => u32::from(byte - b'0'),
            b'a'..=b'f' => u32::from(byte - b'a' + 10),
            b'A'..=b'F' => u32::from(byte - b'A' + 10),
            _ => return None,
        };
        if digit >= radix {
            return None;
        }
        value = value
            .checked_mul(u64::from(radix))?
            .checked_add(u64::from(digit))?;
    }
    Some(value)
}

fn parse_binary_literal(content: &str) -> Option<u64> {
    let content = content.trim();
    if content.is_empty() {
        return None;
    }
    let mut value: u64 = 0;
    for byte in content.bytes() {
        match byte {
            b'0' | b'1' => {
                value = value.checked_mul(2)?.checked_add(u64::from(byte - b'0'))?;
            }
            b' ' | b'\t' | b'_' => {}
            _ => return None,
        }
    }
    Some(value)
}

fn parse_color_literal(content: &str) -> Option<u32> {
    let mut parts = content.split(',');
    let red = parse_component(parts.next()?.trim())?;
    let green = parse_component(parts.next()?.trim())?;
    let blue = parse_component(parts.next()?.trim())?;
    if parts.next().is_some() {
        return None;
    }
    // MQL5 integer colour is 0x00BBGGRR: red in the lowest byte.
    Some((u32::from(blue) << 16) | (u32::from(green) << 8) | u32::from(red))
}

fn parse_component(text: &str) -> Option<u8> {
    let value = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        text.parse::<u32>().ok()?
    };
    u8::try_from(value).ok()
}

fn parse_date_literal(content: &str) -> Option<i64> {
    let mut parts = content.split_whitespace();
    let date = parts.next()?;
    let time = parts.next();
    let mut pieces = date.split('.');
    let year: i64 = pieces.next()?.parse().ok()?;
    let month: i64 = pieces.next()?.parse().ok()?;
    let day: i64 = pieces.next()?.parse().ok()?;
    if pieces.next().is_some() {
        return None;
    }
    let (hour, minute, second) = match time {
        Some(time) => {
            let mut pieces = time.split(':');
            let hour: i64 = pieces.next()?.parse().ok()?;
            let minute: i64 = pieces.next()?.parse().ok()?;
            let second = match pieces.next() {
                Some(value) => value.parse().ok()?,
                None => 0,
            };
            if pieces.next().is_some() {
                return None;
            }
            (hour, minute, second)
        }
        None => (0, 0, 0),
    };
    if !(1970..=3000).contains(&year)
        || !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Lex a small pasted fragment (`##`) into tokens (without an `Eof`). Diagnostics are suppressed;
/// the caller reports a paste failure.
pub(crate) fn lex_fragment(text: &str, interner: &mut Interner) -> (Vec<Token>, Vec<Diagnostic>) {
    let mut diagnostics = Vec::new();
    let mut tokens =
        Lexer::new(text, FileId::ROOT).run(interner, &mut diagnostics, &Limits::DEFAULT);
    if tokens
        .last()
        .is_some_and(|token| token.kind == TokenKind::Eof)
    {
        tokens.pop();
    }
    (tokens, diagnostics)
}

/// Convenience entry point: lex a whole file.
pub fn lex(
    source: &str,
    file: FileId,
    interner: &mut Interner,
    diagnostics: &mut Vec<Diagnostic>,
    limits: &Limits,
) -> Vec<Token> {
    let source = crate::source_limit(
        source,
        limits.max_source_bytes,
        Span::point(file, 0),
        diagnostics,
    )
    .unwrap_or_default();
    Lexer::new(source.as_str(), file).run(interner, diagnostics, limits)
}
