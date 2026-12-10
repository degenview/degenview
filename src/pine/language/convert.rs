//! "Convert to v6": rewrites a v5 script so that it means in v6 what it meant in v5, as far as
//! TradingView's own converter does, and says what is left for its author.
//!
//! The script is edited, not printed again, so comments and layout stay. What TradingView's
//! converter does was read off its `convert` service (2026-12-10). Three things differ on
//! purpose: of an argument given twice the first is kept, which is the one v5 used; every number
//! standing for a bool is cast, where TradingView leaves some that v6 then refuses; and `nz()` of
//! a bool is dropped.

use std::collections::{HashMap, HashSet};

use super::{LanguageVersion, annotation};
use crate::pine::check::{builtin_overloads, type_checker::TypeChecker};
use crate::pine::compiler::{self, LibraryResolver, constant_value, signatures};
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::syntax::ast::{
    Argument, AssignmentOperator, BinaryOperator, Expression, Literal, Statement,
};
use crate::pine::syntax::lexer::Lexer;
use crate::pine::syntax::parser::Parser;
use crate::pine::syntax::token::{Limits, TokenKind};
use crate::pine::syntax::traversal::{children, expressions, for_each_nested_block};
use crate::pine::{Diagnostic, DiagnosticSeverity};

/// Something the author should look at: the new script may not behave as the old one there.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Concern {
    /// `transp` is gone and nothing stands in for it.
    TransparencyDropped,
    DuplicateDropped,
    /// `when` is on a line that holds more than the call.
    WhenNotMoved,
    /// The order's arguments are worked out only inside the new `if`.
    ArgumentsNowConditional,
    DefaultMargin,
    ExitLevels,
    Period,
    ColorShade,
    LabelText,
    LoopEnd,
    LazyOperand,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Note {
    /// 1-based, in the old source.
    pub line: usize,
    pub concern: Concern,
}

#[derive(Clone, Debug)]
pub struct Conversion {
    pub source: String,
    pub notes: Vec<Note>,
    /// What the v6 compiler still refuses.
    pub errors: Vec<Diagnostic>,
}

#[derive(Clone, Debug)]
pub enum Refusal {
    /// The script is not a v5 script.
    NotV5,
    /// Only a script that compiles can be converted.
    DoesNotCompile,
}

pub fn convert(source: &str, libraries: &dyn LibraryResolver) -> Result<Conversion, Refusal> {
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let Some(version) = annotation(&source).filter(|found| found.number == 5) else {
        return Err(Refusal::NotV5);
    };
    let program = compiler::compile(&source, Limits::default(), libraries);
    if !program.is_valid() {
        return Err(Refusal::DoesNotCompile);
    }
    let mut writer = Writer::new(&source);
    writer.edits.push(Edit::replace(
        version.number_span.0,
        version.number_span.1,
        "6",
    ));
    writer.rewrite(&source);
    let mut converted = writer.apply();
    let mut notes = writer.notes;

    // v6 has no `na` bool. Its compiler says where one is written.
    let compiled = compiler::compile(&converted, Limits::default(), libraries);
    let blanks: Vec<Edit> = {
        let text: Vec<u16> = converted.encode_utf16().collect();
        compiled
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "PINE3021")
            .filter_map(|diagnostic| {
                let at = diagnostic.range.start.offset;
                let written = String::from_utf16_lossy(text.get(at..at + 2)?);
                (written == "na").then(|| Edit::replace(at, at + 2, "false"))
            })
            .collect()
    };
    if !blanks.is_empty() {
        converted = apply(&converted, &blanks);
    }

    let compiled = compiler::compile(&converted, Limits::default(), libraries);
    // v6 skips the right side of `and`/`or`, where v5 ran it on every bar.
    notes.extend(
        compiled
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "CW10002")
            .map(|diagnostic| Note {
                line: diagnostic.range.start.line,
                concern: Concern::LazyOperand,
            }),
    );
    notes.sort_by_key(|note| (note.line, note.concern));
    notes.dedup();
    Ok(Conversion {
        source: converted,
        notes,
        errors: compiled
            .diagnostics
            .into_iter()
            .filter(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
            .collect(),
    })
}

/// A change to the source, in UTF-16 units. Two insertions at one place are ordered by what
/// they enclose: an opening one by the longer reach first, a closing one by the shorter.
#[derive(Clone, Debug)]
struct Edit {
    start: usize,
    end: usize,
    text: String,
    order: (u8, isize),
}

impl Edit {
    fn replace(start: usize, end: usize, text: &str) -> Self {
        Self {
            start,
            end,
            text: text.to_owned(),
            order: (1, 0),
        }
    }

    /// `before` and `after` around `start..end`.
    fn around(start: usize, end: usize, before: &str, after: &str) -> [Self; 2] {
        let reach = (end - start) as isize;
        [
            Self {
                start,
                end: start,
                text: before.to_owned(),
                order: (2, -reach),
            },
            Self {
                start: end,
                end,
                text: after.to_owned(),
                order: (0, reach),
            },
        ]
    }
}

fn apply(source: &str, edits: &[Edit]) -> String {
    let text: Vec<u16> = source.encode_utf16().collect();
    let mut ordered: Vec<&Edit> = edits.iter().collect();
    ordered.sort_by_key(|edit| (edit.start, edit.order));
    let mut out: Vec<u16> = Vec::with_capacity(text.len());
    let mut at = 0;
    for edit in ordered {
        if edit.start > at {
            out.extend_from_slice(&text[at..edit.start]);
            at = edit.start;
        }
        out.extend(edit.text.encode_utf16());
        at = at.max(edit.end);
    }
    out.extend_from_slice(&text[at..]);
    String::from_utf16_lossy(&out)
}

struct Piece {
    kind: TokenKind,
    start: usize,
    end: usize,
    line: usize,
}

struct Writer {
    text: Vec<u16>,
    pieces: Vec<Piece>,
    edits: Vec<Edit>,
    notes: Vec<Note>,
    /// The expressions already rewritten where they were moved to.
    moved: HashSet<usize>,
}

/// The facts of the check that the edits follow.
struct Facts {
    sites: super::lower::Sites,
}

impl Writer {
    fn new(source: &str) -> Self {
        let pieces = Lexer::new(source)
            .lex()
            .tokens
            .into_iter()
            .filter(|token| {
                !matches!(
                    token.kind,
                    TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent | TokenKind::Eof
                )
            })
            .map(|token| Piece {
                start: token.range.start.offset,
                end: token.range.end.offset,
                line: token.range.start.line,
                kind: token.kind,
            })
            .collect();
        Self {
            text: source.encode_utf16().collect(),
            pieces,
            edits: Vec::new(),
            notes: Vec::new(),
            moved: HashSet::new(),
        }
    }

    fn apply(&self) -> String {
        apply(&String::from_utf16_lossy(&self.text), &self.edits)
    }

    fn rewrite(&mut self, source: &str) {
        // The same front end as the compiler's, which has already accepted the script.
        let tokens = Lexer::new(source).lex().tokens;
        let imports = compiler::import_aliases(source);
        let has_imports = !imports.is_empty();
        let mut parser = Parser::new(tokens, Limits::default(), imports);
        let (mut statements, _) = parser.parse();
        builtin_overloads::mark(&mut statements, has_imports, LanguageVersion::V5);
        let checked = TypeChecker::check_program(&statements, has_imports, LanguageVersion::V5);
        let facts = Facts {
            sites: checked.sites,
        };
        self.block(&statements, &facts);
    }

    fn note(&mut self, offset: usize, concern: Concern) {
        let line = self
            .pieces
            .iter()
            .find(|piece| piece.start >= offset)
            .map_or(1, |piece| piece.line);
        self.notes.push(Note { line, concern });
    }

    // MARK: Where things are written

    fn piece_at(&self, offset: usize) -> usize {
        self.pieces
            .partition_point(|piece| piece.start < offset)
            .min(self.pieces.len().saturating_sub(1))
    }

    fn is(&self, index: usize, kind: &TokenKind) -> bool {
        self.pieces
            .get(index)
            .is_some_and(|piece| &piece.kind == kind)
    }

    /// The bracket that closes the one at `open`.
    fn closing(&self, open: usize) -> usize {
        let mut depth = 0_i32;
        for (index, piece) in self.pieces.iter().enumerate().skip(open) {
            depth += nesting(&piece.kind);
            if depth == 0 {
                return index;
            }
        }
        open
    }

    /// The first and last token of `expression`. The parser only keeps where one starts.
    fn extent(&self, expression: &Expression) -> (usize, usize) {
        let own = self.piece_at(expression.range().start.offset);
        let (mut low, mut high) = (own, own);
        while self.is(high + 1, &TokenKind::Dot) {
            high += 2;
        }
        if matches!(
            expression,
            Expression::Call { .. } | Expression::MethodCall { .. }
        ) {
            // `array.new<float>(…)`: the arguments follow the type.
            let mut open = high + 1;
            while open < self.pieces.len() && !self.is(open, &TokenKind::LeftParen) {
                open += 1;
            }
            high = self.closing(open).max(high);
        }
        for child in children(expression) {
            let (from, to) = self.extent(child);
            low = low.min(from);
            high = high.max(to);
        }
        // Brackets around an operand are not part of its tree.
        loop {
            let (mut depth, mut unopened) = (0_i32, 0_i32);
            for piece in &self.pieces[low..=high.min(self.pieces.len() - 1)] {
                depth += nesting(&piece.kind);
                if depth < 0 {
                    unopened += 1;
                    depth = 0;
                }
            }
            if unopened > 0 && low > 0 {
                low -= 1;
            } else if depth > 0 && high + 1 < self.pieces.len() {
                high += 1;
            } else {
                return (low, high);
            }
        }
    }

    /// The source offsets `expression` covers.
    fn offsets(&self, expression: &Expression) -> (usize, usize) {
        let (low, high) = self.extent(expression);
        (self.pieces[low].start, self.pieces[high].end)
    }

    fn written(&self, start: usize, end: usize) -> String {
        String::from_utf16_lossy(&self.text[start..end])
    }

    fn wrap(&mut self, expression: &Expression, before: &str, after: &str) {
        let (start, end) = self.offsets(expression);
        self.edits.extend(Edit::around(start, end, before, after));
    }

    /// Takes `argument` out of its call, with the comma that belongs to it.
    fn remove(&mut self, argument: &Argument) {
        let (mut low, high) = self.extent(&argument.value);
        if let Some(name) = argument.name_range {
            low = self.piece_at(name.start.offset);
        }
        let (start, end) = (self.pieces[low].start, self.pieces[high].end);
        let (start, end) = if low > 0 && self.is(low - 1, &TokenKind::Comma) {
            (self.pieces[low - 2].end, end)
        } else if self.is(high + 1, &TokenKind::Comma) {
            (start, self.pieces[high + 2].start)
        } else {
            (start, end)
        };
        self.edits.push(Edit::replace(start, end, ""));
    }

    // MARK: The walk

    fn block(&mut self, statements: &[Statement], facts: &Facts) {
        for statement in statements {
            if let Statement::Assignment {
                op: AssignmentOperator::Compound(BinaryOperator::Divide),
                name,
                value,
                range,
            } = statement
                && facts
                    .sites
                    .truncated_assignments
                    .contains(&range.start.offset)
            {
                // `x /= n` of constant ints: written out, so that it can be cut to an int.
                let (start, _) = self.offsets(value);
                let operator = self.piece_at(range.start.offset) + 1;
                let from = self.pieces[operator].start;
                self.edits
                    .push(Edit::replace(from, start, &format!(":= int({name} / (")));
                let (_, end) = self.offsets(value);
                self.edits.push(Edit::replace(end, end, "))"));
            }
            if let Statement::ForRange {
                to, body, range, ..
            } = statement
            {
                let mut assigned = HashSet::new();
                assigned_names(body, &mut assigned);
                if reads_any(to, &assigned) {
                    self.note(range.start.offset, Concern::LoopEnd);
                }
            }
            if let Statement::Expression(call @ Expression::Call { .. }) = statement {
                self.order_condition(call, facts);
            }
            for expression in expressions(statement) {
                self.expression(expression, facts);
            }
            for_each_nested_block(statement, |block| self.block(block, facts));
        }
    }

    fn expression(&mut self, expression: &Expression, facts: &Facts) {
        let at = super::lower::Sites::of(expression);
        if self.moved.contains(&at) {
            return;
        }
        if facts.sites.truncations.contains(&at) {
            self.wrap(expression, "int(", ")");
        }
        if facts.sites.truths.contains(&at) {
            match expression {
                // A v6 bool is never `na`, so `nz()` of one is the bool.
                Expression::Call {
                    name, arguments, ..
                } if name == "nz" && arguments.len() == 1 => {
                    let (start, end) = self.offsets(expression);
                    let (from, to) = self.offsets(&arguments[0].value);
                    self.edits.push(Edit::replace(start, from, ""));
                    self.edits.push(Edit::replace(to, end, ""));
                }
                Expression::Call { name, .. } if name == "nz" => {}
                _ => self.wrap(expression, "bool(", ")"),
            }
        }
        match expression {
            Expression::Statement(statement, _) => {
                self.block(std::slice::from_ref(statement.as_ref()), facts);
            }
            Expression::Identifier(name, range) => {
                if matches!(name.as_str(), "color.red" | "color.teal" | "color.yellow") {
                    self.note(range.start.offset, Concern::ColorShade);
                }
            }
            Expression::History { base, .. } => {
                let literal = match base.as_ref() {
                    Expression::Literal(value, _) => *value != Literal::Na,
                    Expression::Identifier(name, _) => {
                        crate::pine::builtins::color(name).is_some()
                            || crate::pine::builtins::constant(name).is_some()
                    }
                    _ => false,
                };
                if literal {
                    // The value never changed, so its past is itself.
                    let (_, end) = self.offsets(expression);
                    let (_, kept) = self.offsets(base);
                    self.edits.push(Edit::replace(kept, end, ""));
                }
            }
            Expression::Binary {
                lhs,
                op: BinaryOperator::Equal | BinaryOperator::NotEqual,
                rhs,
                ..
            } => {
                for (side, other) in [(lhs, rhs), (rhs, lhs)] {
                    if matches!(side.as_ref(), Expression::Identifier(name, _)
                            if name == "timeframe.period")
                        && matches!(other.as_ref(), Expression::Literal(Literal::String(text), _)
                            if matches!(text.as_str(), "D" | "W" | "M"))
                    {
                        self.note(other.range().start.offset, Concern::Period);
                    }
                }
            }
            Expression::Call {
                name,
                arguments,
                range,
                ..
            } => self.call(name, arguments, range.start.offset),
            _ => {}
        }
        for child in children(expression) {
            self.expression(child, facts);
        }
    }

    fn call(&mut self, name: &str, arguments: &[Argument], offset: usize) {
        let named = |parameter: &str| {
            arguments
                .iter()
                .any(|argument| argument.name.as_deref() == Some(parameter))
        };
        let parameters = signatures::parameters(name).unwrap_or_default();
        let positional = arguments
            .iter()
            .take_while(|argument| argument.name.is_none())
            .count();
        let mut given: HashSet<&str> = parameters.iter().take(positional).copied().collect();
        for (position, argument) in arguments.iter().enumerate() {
            let label = argument.name.as_deref();
            if let Some(label) = label {
                if label == "transp" {
                    self.remove(argument);
                    self.note(offset, Concern::TransparencyDropped);
                    continue;
                }
                if !given.insert(label) {
                    self.remove(argument);
                    self.note(offset, Concern::DuplicateDropped);
                    continue;
                }
            }
            let parameter = label.or_else(|| parameters.get(position).copied());
            if parameter == Some("linewidth") && matches!(name, "plot" | "hline") {
                let positive = matches!(
                    argument.value,
                    Expression::Literal(Literal::Int(width), _) if width > 0
                );
                if !positive {
                    self.wrap(&argument.value, "math.max(1, ", ")");
                }
            }
        }
        match name {
            "strategy" if !named("margin_long") || !named("margin_short") => {
                self.note(offset, Concern::DefaultMargin)
            }
            "strategy.exit"
                if (named("profit") && named("limit")) || (named("loss") && named("stop")) =>
            {
                self.note(offset, Concern::ExitLevels);
            }
            "label.new" if !named("textcolor") => self.note(offset, Concern::LabelText),
            _ => {}
        }
    }

    /// `strategy.entry(…, when = c)` becomes the call inside `if c`.
    fn order_condition(&mut self, call: &Expression, facts: &Facts) {
        let Expression::Call {
            name, arguments, ..
        } = call
        else {
            return;
        };
        let Some(index) = when_argument(name, arguments) else {
            return;
        };
        let (low, high) = self.extent(call);
        let line = self.pieces[low].line;
        // Only a call that has its lines to itself can be put in a block.
        let alone = (low == 0 || self.pieces[low - 1].line < line)
            && self
                .pieces
                .get(high + 1)
                .is_none_or(|next| next.line > self.pieces[high].line);
        if !alone {
            self.note(self.pieces[low].start, Concern::WhenNotMoved);
            return;
        }
        let argument = &arguments[index];
        // The condition's own edits go with it.
        let before = self.edits.len();
        self.expression(&argument.value, facts);
        let (from, to) = self.offsets(&argument.value);
        let inner: Vec<Edit> = self
            .edits
            .split_off(before)
            .into_iter()
            .map(|edit| Edit {
                start: edit.start - from,
                end: edit.end - from,
                ..edit
            })
            .collect();
        let condition = apply(&self.written(from, to), &inner);
        self.moved.insert(super::lower::Sites::of(&argument.value));
        self.remove(argument);

        let start = self.pieces[low].start;
        let line_start = self.text[..start]
            .iter()
            .rposition(|unit| *unit == u16::from(b'\n'))
            .map_or(0, |at| at + 1);
        let indent = self.written(line_start, start);
        self.edits.push(Edit::replace(
            line_start,
            line_start,
            &format!("{indent}if {condition}\n    "),
        ));
        // The call's own further lines move in with it.
        let end = self.pieces[high].end;
        for at in start..end {
            if self.text[at] == u16::from(b'\n') {
                self.edits.push(Edit::replace(at + 1, at + 1, "    "));
            }
        }
        // The condition itself stays at the script's level, as the `if`'s.
        let conditional = arguments.iter().enumerate();
        if conditional
            .filter(|(at, _)| *at != index)
            .any(|(_, argument)| calls_history(&argument.value))
        {
            self.note(start, Concern::ArgumentsNowConditional);
        }
    }
}

/// Which argument of a `strategy.*` call is v5's `when`.
fn when_argument(name: &str, arguments: &[Argument]) -> Option<usize> {
    if !name.starts_with("strategy.") {
        return None;
    }
    arguments
        .iter()
        .position(|argument| argument.name.as_deref() == Some("when"))
        .or_else(|| {
            let position = crate::pine::strategy::builtins::when_position(name)?;
            let argument = arguments.get(position)?;
            (argument.name.is_none() && is_condition(&argument.value)).then_some(position)
        })
}

/// A positional argument that can only be a condition.
fn is_condition(expression: &Expression) -> bool {
    match expression {
        Expression::Literal(Literal::Bool(_), _) => true,
        Expression::Binary { op, .. } => !matches!(
            op,
            BinaryOperator::Add
                | BinaryOperator::Subtract
                | BinaryOperator::Multiply
                | BinaryOperator::Divide
                | BinaryOperator::Modulo
        ),
        _ => matches!(
            constant_value(expression, &HashMap::new()),
            Some(RuntimeValue::Bool(_))
        ),
    }
}

fn nesting(kind: &TokenKind) -> i32 {
    match kind {
        TokenKind::LeftParen | TokenKind::LeftBracket => 1,
        TokenKind::RightParen | TokenKind::RightBracket => -1,
        _ => 0,
    }
}

fn assigned_names(statements: &[Statement], names: &mut HashSet<String>) {
    for statement in statements {
        if let Statement::Assignment { name, .. } = statement {
            names.insert(name.clone());
        }
        for_each_nested_block(statement, |block| assigned_names(block, names));
    }
}

fn reads_any(expression: &Expression, names: &HashSet<String>) -> bool {
    matches!(expression, Expression::Identifier(name, _) if names.contains(name))
        || children(expression)
            .into_iter()
            .any(|child| reads_any(child, names))
}

fn calls_history(expression: &Expression) -> bool {
    matches!(expression, Expression::Call { name, .. } if name.starts_with("ta."))
        || children(expression).into_iter().any(calls_history)
}
