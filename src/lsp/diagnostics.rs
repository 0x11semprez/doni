//! Converts Doni errors into LSP diagnostics for the editor.
//!
//! Doni uses 1-based lines and columns; LSP uses 0-based. This module
//! handles the translation so squiggly underlines land on the right spot.

use crate::error::{DoniError, ErrorKind};
use tower_lsp::lsp_types::{
    Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, Location, NumberOrString,
    Position, Range, Url,
};

/// Convert a `DoniError` into an LSP `Diagnostic`.
///
/// Line/column in `DoniError` are 1-based; LSP positions are 0-based.
pub fn from_doni_error(err: &DoniError, uri: &Url) -> Diagnostic {
    let range = err.location.as_ref().map_or_else(Range::default, |loc| {
        let line = loc.line.saturating_sub(1) as u32;
        let col = loc.column.saturating_sub(1) as u32;
        Range::new(Position::new(line, col), Position::new(line, col + 1))
    });

    let severity = Some(match err.kind {
        ErrorKind::Syntax | ErrorKind::Runtime | ErrorKind::Io => DiagnosticSeverity::ERROR,
        ErrorKind::Audio | ErrorKind::SampleLoad => DiagnosticSeverity::WARNING,
        ErrorKind::Analysis => DiagnosticSeverity::INFORMATION,
    });

    let code = err.code.map(|c| NumberOrString::String(c.to_string()));

    let related_information = if err.related.is_empty() {
        None
    } else {
        Some(
            err.related
                .iter()
                .map(|span| {
                    let rel_line = span.location.line.saturating_sub(1) as u32;
                    let rel_col = span.location.column.saturating_sub(1) as u32;
                    DiagnosticRelatedInformation {
                        location: Location {
                            uri: uri.clone(),
                            range: Range::new(
                                Position::new(rel_line, rel_col),
                                Position::new(rel_line, rel_col + 1),
                            ),
                        },
                        message: span.label.clone(),
                    }
                })
                .collect(),
        )
    };

    let message = if err.context.is_empty() {
        err.message.clone()
    } else {
        format!("{}\n  {}", err.message, err.context.join("\n  "))
    };

    Diagnostic {
        range,
        severity,
        code,
        code_description: None,
        source: Some("doni".to_string()),
        message,
        related_information,
        tags: None,
        data: None,
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::semicolon_inside_block
)]
mod tests {
    use super::*;
    use crate::error::{ErrorCode, SourceLocation};

    fn test_uri() -> Url {
        Url::parse("file:///test.doni").unwrap()
    }

    #[test]
    fn basic_syntax_error() {
        let err = DoniError::new(ErrorKind::Syntax, "unexpected token")
            .with_location(SourceLocation {
                line: 5,
                column: 10,
                file: None,
                source_line: None,
            })
            .with_code(ErrorCode::E001);

        let diag = from_doni_error(&err, &test_uri());
        assert_eq!(diag.range.start.line, 4);
        assert_eq!(diag.range.start.character, 9);
        assert_eq!(diag.severity, Some(DiagnosticSeverity::ERROR));
        assert_eq!(diag.code, Some(NumberOrString::String("E001".to_string())));
        assert_eq!(diag.source, Some("doni".to_string()));
        assert!(diag.message.contains("unexpected token"));
    }

    #[test]
    fn error_without_location() {
        let err = DoniError::new(ErrorKind::Runtime, "division by zero");
        let diag = from_doni_error(&err, &test_uri());
        assert_eq!(diag.range.start.line, 0);
        assert_eq!(diag.range.start.character, 0);
    }

    #[test]
    fn error_with_context() {
        let err = DoniError::new(ErrorKind::Syntax, "unexpected brace")
            .with_context("in constructor block")
            .with_context("at top level");
        let diag = from_doni_error(&err, &test_uri());
        assert!(diag.message.contains("in constructor block"));
        assert!(diag.message.contains("at top level"));
    }

    #[test]
    fn error_with_related_spans() {
        let err = DoniError::new(ErrorKind::Syntax, "duplicate block")
            .with_code(ErrorCode::E008)
            .with_related(
                SourceLocation {
                    line: 3,
                    column: 1,
                    file: None,
                    source_line: None,
                },
                "first defined here",
            );
        let diag = from_doni_error(&err, &test_uri());
        let related = diag.related_information.unwrap();
        assert_eq!(related.len(), 1);
        assert_eq!(related[0].message, "first defined here");
        assert_eq!(related[0].location.range.start.line, 2);
    }

    #[test]
    fn warning_severity_for_audio_errors() {
        let err = DoniError::new(ErrorKind::Audio, "device unavailable");
        let diag = from_doni_error(&err, &test_uri());
        assert_eq!(diag.severity, Some(DiagnosticSeverity::WARNING));
    }

    #[test]
    fn info_severity_for_analysis() {
        let err = DoniError::new(ErrorKind::Analysis, "low confidence");
        let diag = from_doni_error(&err, &test_uri());
        assert_eq!(diag.severity, Some(DiagnosticSeverity::INFORMATION));
    }
}
