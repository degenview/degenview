//! Diagnostics with stable codes and original-source locations.

use std::fmt::Write as _;

use crate::span::{SourceMap, Span};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
            Self::Hint => "hint",
        }
    }
}

/// Stable diagnostic codes. Once a code is released its spelling and meaning never change.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Code {
    // MQL1xxx: lexical, preprocessor and source mapping.
    InvalidCharacter,
    UnknownDirective,
    UnsupportedDirective,
    InvalidEscape,
    MalformedLiteral,
    UnterminatedLiteral,
    IncludeNotFound,
    IncludeCycle,
    IncludeDepthExceeded,
    IncludeLimitExceeded,
    MacroDefinition,
    MacroArguments,
    MacroExpansionLimit,
    TokenPaste,
    ConditionalBalance,
    MalformedConditional,
    SourceLimit,
    PredefinedMacro,
    MalformedInclude,
    MacroRedefined,
    // MQL2xxx: syntax.
    ExpectedToken,
    UnexpectedToken,
    ExpectedExpression,
    ExpectedDeclaration,
    ExpectedStatement,
    UnexpectedEof,
    InvalidExpression,
    NodeLimit,
    NestingLimit,
    UnsupportedSyntax,
    // MQL3xxx: semantic errors and warnings.
    UnknownIdentifier,
    UnknownType,
    UnknownFunction,
    WrongArgumentCount,
    TypeMismatch,
    NoMatchingOverload,
    AmbiguousCall,
    InvalidConversion,
    DuplicateDeclaration,
    AssignmentToConst,
    InvalidReturn,
    InvalidOperator,
    NotAnArray,
    MemberNotFound,
    AccessViolation,
    InvalidNewDelete,
    InvalidBreakContinue,
    ConstantDivisionByZero,
    InvalidArraySize,
    InvalidInitializer,
    ConstNotInitialized,
    InvalidCast,
    InvalidTemplate,
    InvalidConstantValue,
    CallNotAFunction,
    DuplicateParameter,
    InvalidAssignmentTarget,
    InvalidFunctionPointer,
    ShadowedLocal,
    ShadowedGlobal,
    HidesPredefined,
    ImplicitConversion,
    UnsupportedClassTemplate,
    // MQL4xxx: runtime errors.
    RuntimeError,
    RuntimeArrayOutOfBounds,
    RuntimeDivisionByZero,
    RuntimeInvalidHandle,
    RuntimeInvalidPointer,
    RuntimeInvalidArguments,
    RuntimeUnsupported,
    RuntimeLimitExceeded,
    RuntimeCallDepth,
    RuntimeNullObject,
    RuntimeStopped,
    // MQL7xxx: unsupported features, refused with a named diagnostic.
    ImportRefused,
    ResourceRefused,
    PragmaRefused,
    UnsupportedFeature,
    // MQL9xxx: internal invariants (must never escape a release run).
    Internal,
}

impl Code {
    pub fn id(self) -> &'static str {
        match self {
            Self::InvalidCharacter => "MQL1001",
            Self::UnknownDirective => "MQL1002",
            Self::UnsupportedDirective => "MQL1003",
            Self::InvalidEscape => "MQL1004",
            Self::MalformedLiteral => "MQL1005",
            Self::UnterminatedLiteral => "MQL1006",
            Self::IncludeNotFound => "MQL1010",
            Self::IncludeCycle => "MQL1011",
            Self::IncludeDepthExceeded => "MQL1012",
            Self::IncludeLimitExceeded => "MQL1013",
            Self::MacroDefinition => "MQL1014",
            Self::MacroArguments => "MQL1015",
            Self::MacroExpansionLimit => "MQL1016",
            Self::TokenPaste => "MQL1017",
            Self::ConditionalBalance => "MQL1018",
            Self::MalformedConditional => "MQL1025",
            Self::SourceLimit => "MQL1019",
            Self::PredefinedMacro => "MQL1020",
            Self::MalformedInclude => "MQL1022",
            Self::MacroRedefined => "MQL1024",
            Self::ExpectedToken => "MQL2001",
            Self::UnexpectedToken => "MQL2002",
            Self::ExpectedExpression => "MQL2003",
            Self::ExpectedDeclaration => "MQL2004",
            Self::ExpectedStatement => "MQL2005",
            Self::UnexpectedEof => "MQL2006",
            Self::InvalidExpression => "MQL2007",
            Self::NodeLimit => "MQL2010",
            Self::NestingLimit => "MQL2011",
            Self::UnsupportedSyntax => "MQL2012",
            Self::UnknownIdentifier => "MQL3001",
            Self::UnknownType => "MQL3002",
            Self::UnknownFunction => "MQL3003",
            Self::WrongArgumentCount => "MQL3004",
            Self::TypeMismatch => "MQL3005",
            Self::NoMatchingOverload => "MQL3006",
            Self::AmbiguousCall => "MQL3007",
            Self::InvalidConversion => "MQL3008",
            Self::DuplicateDeclaration => "MQL3009",
            Self::AssignmentToConst => "MQL3010",
            Self::InvalidReturn => "MQL3011",
            Self::InvalidOperator => "MQL3013",
            Self::NotAnArray => "MQL3014",
            Self::MemberNotFound => "MQL3015",
            Self::AccessViolation => "MQL3016",
            Self::InvalidNewDelete => "MQL3017",
            Self::InvalidBreakContinue => "MQL3018",
            Self::ConstantDivisionByZero => "MQL3019",
            Self::InvalidArraySize => "MQL3020",
            Self::InvalidInitializer => "MQL3021",
            Self::ConstNotInitialized => "MQL3022",
            Self::InvalidCast => "MQL3024",
            Self::InvalidTemplate => "MQL3026",
            Self::InvalidConstantValue => "MQL3027",
            Self::CallNotAFunction => "MQL3028",
            Self::DuplicateParameter => "MQL3029",
            Self::InvalidAssignmentTarget => "MQL3031",
            Self::InvalidFunctionPointer => "MQL3032",
            Self::ShadowedLocal => "MQL3101",
            Self::ShadowedGlobal => "MQL3102",
            Self::HidesPredefined => "MQL3103",
            Self::ImplicitConversion => "MQL3104",
            Self::UnsupportedClassTemplate => "MQL3033",
            Self::RuntimeError => "MQL4001",
            Self::RuntimeArrayOutOfBounds => "MQL4002",
            Self::RuntimeDivisionByZero => "MQL4003",
            Self::RuntimeInvalidHandle => "MQL4004",
            Self::RuntimeInvalidPointer => "MQL4005",
            Self::RuntimeInvalidArguments => "MQL4006",
            Self::RuntimeUnsupported => "MQL4007",
            Self::RuntimeLimitExceeded => "MQL4008",
            Self::RuntimeCallDepth => "MQL4009",
            Self::RuntimeNullObject => "MQL4010",
            Self::RuntimeStopped => "MQL4011",
            Self::ImportRefused => "MQL7001",
            Self::ResourceRefused => "MQL7005",
            Self::PragmaRefused => "MQL7006",
            Self::UnsupportedFeature => "MQL7000",
            Self::Internal => "MQL9001",
        }
    }

    /// The error family: 1 lexical/preprocessor, 2 syntax, 3 semantic, 4 runtime, 7 unsupported,
    /// 9 internal.
    pub fn family(self) -> u16 {
        self.id()
            .get(3..4)
            .and_then(|digit| digit.parse().ok())
            .unwrap_or(9)
    }

    /// Whether this code is a refusal of a feature that exists in MQL5 but is not supported here.
    pub fn is_refusal(self) -> bool {
        self.family() == 7
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: Code,
    pub severity: Severity,
    pub span: Span,
    pub message: String,
    pub notes: Vec<String>,
}

impl Diagnostic {
    pub fn error(code: Code, span: Span, message: impl Into<String>) -> Self {
        Self {
            code,
            severity: Severity::Error,
            span,
            message: message.into(),
            notes: Vec::new(),
        }
    }

    pub fn warning(code: Code, span: Span, message: impl Into<String>) -> Self {
        Self {
            code,
            severity: Severity::Warning,
            span,
            message: message.into(),
            notes: Vec::new(),
        }
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    /// A plain-text rendering with a source line and caret, for tests and the Problems view.
    pub fn render(&self, sources: &SourceMap) -> String {
        let mut out = String::new();
        let line_col = sources.line_col(self.span);
        let name = sources.name(self.span.file);
        write!(
            out,
            "{}[{}]: {}",
            self.severity.as_str(),
            self.code.id(),
            self.message
        )
        .unwrap_or(());
        if let Some((line, column)) = line_col {
            write!(out, "\n --> {name}:{line}:{column}").unwrap_or(());
            if let Some(text) = sources.line_text(self.span) {
                let number = line.to_string();
                write!(out, "\n{} | {text}", " ".repeat(number.len())).unwrap_or(());
                let pad = " ".repeat(number.len() + 3 + column.saturating_sub(1) as usize);
                let width = if self.span.end > self.span.start {
                    let len = self.span.end.saturating_sub(self.span.start) as usize;
                    len.max(1).min(
                        text.chars()
                            .count()
                            .saturating_sub(column.saturating_sub(1) as usize)
                            .max(1),
                    )
                } else {
                    1
                };
                write!(out, "\n{pad}{}", "^".repeat(width.max(1))).unwrap_or(());
            }
        }
        for note in &self.notes {
            write!(out, "\n note: {note}").unwrap_or(());
        }
        out
    }
}
