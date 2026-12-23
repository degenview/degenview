//! Compiling MQL source for the Studio and the preview: raw engine diagnostics mapped to the
//! editor's diagnostic shape, plus the declared metadata when parsing succeeded enough to read it.

use degenview_mql::indicator::IndicatorMetadata;
use degenview_mql::{Diagnostic as MqlDiagnostic, ParseOptions, Severity, lower, parse};
use degenview_pine::syntax::token::{
    Diagnostic, DiagnosticCategory, DiagnosticSeverity, SourcePosition, SourceRange,
};

/// Diagnostics and metadata from one compile. Parse and check diagnostics are both mapped; the
/// metadata is the lowered indicator declaration even when there are errors.
pub fn compile(source: &str) -> (Vec<Diagnostic>, IndicatorMetadata) {
    compile_with_dir(source, None)
}

/// Compile with `scripts_dir` searched for `.mqh` includes by file name.
pub fn compile_with_dir(
    source: &str,
    scripts_dir: Option<&std::path::Path>,
) -> (Vec<Diagnostic>, IndicatorMetadata) {
    let resolver = |path: &str, _including: &str| -> Option<String> {
        let dir = scripts_dir?;
        let name = path
            .rsplit(['/', '\\'])
            .next()
            .filter(|name| !name.is_empty())?;
        std::fs::read_to_string(dir.join(name)).ok()
    };
    let options = ParseOptions {
        files: &resolver,
        root_name: "indicator.mq5",
        ..ParseOptions::default()
    };
    let parsed = parse(source, &options);
    let checked = parsed.check();
    let diagnostics = parsed
        .diagnostics
        .iter()
        .chain(checked.diagnostics.iter())
        .map(|diagnostic| map_diagnostic(diagnostic, source))
        .collect();
    let lowered = lower(checked.program);
    (diagnostics, lowered.indicator)
}

pub fn map_diagnostic(diagnostic: &MqlDiagnostic, source: &str) -> Diagnostic {
    let category = match diagnostic.code.id().as_bytes().get(3) {
        Some(b'1' | b'2') => DiagnosticCategory::Syntax,
        Some(b'3') => DiagnosticCategory::Semantic,
        Some(b'4') => DiagnosticCategory::Runtime,
        Some(b'7') => DiagnosticCategory::Unsupported,
        _ => DiagnosticCategory::Semantic,
    };
    let severity = match diagnostic.severity {
        Severity::Error => DiagnosticSeverity::Error,
        Severity::Warning | Severity::Info | Severity::Hint => DiagnosticSeverity::Warning,
    };
    let start = byte_position(source, diagnostic.span.start as usize);
    let end = byte_position(source, diagnostic.span.end as usize);
    Diagnostic {
        code: diagnostic.code.id().to_owned(),
        severity,
        category,
        message: diagnostic.message.clone(),
        range: SourceRange::new(start, end),
    }
}

fn byte_position(source: &str, byte: usize) -> SourcePosition {
    let byte = byte.min(source.len());
    let prefix = source.get(..byte).unwrap_or("");
    let line = 1 + prefix.bytes().filter(|b| *b == b'\n').count();
    let column = prefix
        .rsplit('\n')
        .next()
        .map_or(1, |line| line.chars().count() + 1);
    SourcePosition::new(line, column, prefix.encode_utf16().count())
}
