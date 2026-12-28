//! Compiling MQL source for the Studio and the preview: raw engine diagnostics mapped to the
//! editor's diagnostic shape, plus the declared metadata when parsing succeeded enough to read it.

use degenview_mql::indicator::IndicatorMetadata;
use degenview_mql::{
    Diagnostic as MqlDiagnostic, FileId, ParseOptions, Severity, SourceMap, lower, parse,
};
use degenview_pine::syntax::token::{
    Diagnostic, DiagnosticCategory, DiagnosticSeverity, SourcePosition, SourceRange,
};
use std::collections::BTreeMap;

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
        .map(|diagnostic| map_diagnostic(diagnostic, &parsed.source_map, source))
        .collect();
    let lowered = lower(checked.program);
    (diagnostics, lowered.indicator)
}

/// Compile with include files supplied by name (frozen library sources for alerts).
pub fn compile_with_files(
    source: &str,
    files: &BTreeMap<String, String>,
) -> (Vec<Diagnostic>, IndicatorMetadata) {
    let resolver = |path: &str, _including: &str| -> Option<String> {
        let name = path
            .rsplit(['/', '\\'])
            .next()
            .filter(|name| !name.is_empty())?;
        files.get(name).cloned().or_else(|| {
            files
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, source)| source.clone())
        })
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
        .map(|diagnostic| map_diagnostic(diagnostic, &parsed.source_map, source))
        .collect();
    let lowered = lower(checked.program);
    (diagnostics, lowered.indicator)
}

/// Whether `source` calls the MQL5 `Alert()` built-in outside comments and strings.
pub fn has_alert_call(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index += 2;
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2;
                while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                {
                    index += 1;
                }
                index = (index + 2).min(bytes.len());
            }
            b'"' | b'\'' => {
                let quote = bytes[index];
                index += 1;
                while index < bytes.len() {
                    if bytes[index] == b'\\' {
                        index += 2;
                    } else if bytes[index] == quote {
                        index += 1;
                        break;
                    } else {
                        index += 1;
                    }
                }
            }
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = index;
                index += 1;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                if &source[start..index] == "Alert" {
                    let mut look = index;
                    while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                        look += 1;
                    }
                    if bytes.get(look) == Some(&b'(') {
                        return true;
                    }
                }
            }
            _ => index += 1,
        }
    }
    false
}

pub fn map_diagnostic(
    diagnostic: &MqlDiagnostic,
    source_map: &SourceMap,
    source: &str,
) -> Diagnostic {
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
    if diagnostic.span.file == FileId::ROOT {
        let start = byte_position(source, diagnostic.span.start as usize);
        let end = byte_position(source, diagnostic.span.end as usize);
        return Diagnostic {
            code: diagnostic.code.id().to_owned(),
            severity,
            category,
            message: diagnostic.message.clone(),
            range: SourceRange::new(start, end),
        };
    }
    let file_name = source_map.name(diagnostic.span.file);
    let location = source_map
        .file(diagnostic.span.file)
        .map(|file| file.line_col(diagnostic.span.start));
    let message = match location {
        Some((line, column)) => format!("{file_name}:{line}:{column}: {}", diagnostic.message),
        None => format!("{file_name}: {}", diagnostic.message),
    };
    let range = include_line_range(source, file_name).unwrap_or_else(|| {
        SourceRange::new(SourcePosition::new(1, 1, 0), SourcePosition::new(1, 1, 0))
    });
    Diagnostic {
        code: diagnostic.code.id().to_owned(),
        severity,
        category,
        message,
        range,
    }
}

/// The editor range of an engine source span: exact for the root source, the `#include` line for
/// a file included by it.
pub fn map_span(span: degenview_mql::Span, source_map: &SourceMap, source: &str) -> SourceRange {
    if span == degenview_mql::Span::dummy() {
        return SourceRange::ZERO;
    }
    if span.file == FileId::ROOT {
        return SourceRange::new(
            byte_position(source, span.start as usize),
            byte_position(source, span.end as usize),
        );
    }
    let file_name = source_map.name(span.file);
    include_line_range(source, file_name).unwrap_or_else(|| {
        SourceRange::new(SourcePosition::new(1, 1, 0), SourcePosition::new(1, 1, 0))
    })
}

fn include_line_range(source: &str, included: &str) -> Option<SourceRange> {
    let target = include_basename(included);
    let mut offset = 0usize;
    for segment in source.split_inclusive('\n') {
        let line = segment
            .strip_suffix('\n')
            .unwrap_or(segment)
            .trim_end_matches('\r');
        let leading = line.len() - line.trim_start().len();
        let directive = &line[leading..];
        if let Some(rest) = directive.strip_prefix("#include")
            && let Some(path) = include_path(rest.trim_start())
            && include_basename(path) == target
        {
            let start = byte_position(source, offset + leading);
            let end = byte_position(source, offset + segment.len());
            return Some(SourceRange::new(start, end));
        }
        offset += segment.len();
    }
    None
}

fn include_path(rest: &str) -> Option<&str> {
    if let Some(rest) = rest.strip_prefix('"') {
        rest.split('"').next()
    } else {
        rest.strip_prefix('<')?.split('>').next()
    }
}

fn include_basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alert_calls_ignore_comments_and_strings() {
        assert!(has_alert_call("void f() { Alert(\"x\"); }"));
        assert!(has_alert_call("void f() { Alert (x); }"));
        assert!(!has_alert_call(
            "// Alert(x);\n/* Alert(y); */ string s = \"Alert(z)\";"
        ));
        assert!(!has_alert_call("int AlertValue = 1;"));
    }

    #[test]
    fn included_file_diagnostics_point_at_the_include_line() {
        let dir = std::env::temp_dir().join(format!(
            "degenview-mql-compile-{}",
            crate::model::watchlist::new_id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Broken.mqh"),
            "int Helper() { return MissingName; }\n",
        )
        .unwrap();
        let source = "// header\n#include \"Broken.mqh\"\nint OnInit() { return Helper(); }\n";
        let (diagnostics, _) = compile_with_dir(source, Some(&dir));
        let error = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
            .expect("diagnostic from included file");
        assert!(
            error.message.starts_with("Broken.mqh:1:"),
            "{}",
            error.message
        );
        assert_eq!(error.range.start.line, 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
