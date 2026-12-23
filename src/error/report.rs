//! Error reporting with rich diagnostics.
//!
//! Errors are displayed in a Rust-compiler-inspired format: a colored header
//! with the error kind and message, a source location with a caret pointing
//! at the problem, optional related spans, context notes, and fix suggestions.

use colored::Colorize;
use std::fmt;

/// Where in the source code an error occurred.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    pub line: usize,
    pub column: usize,
    /// File path, if known. `None` for inline eval or unknown source.
    pub file: Option<String>,
    /// The full text of the source line, used to show context in diagnostics.
    pub source_line: Option<String>,
}

/// A suggestion for how to fix an error, optionally with replacement text
/// that the user (or editor) can apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub message: String,
    /// If present, the exact text that would fix the error.
    pub replacement: Option<String>,
}

/// What category of error this is. Used for the diagnostic header label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    Syntax,
    Runtime,
    Audio,
    SampleLoad,
    Analysis,
    Io,
}

/// Structured error codes for Doni diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// Unexpected token during parsing
    E001,
    /// Unknown identifier reference
    E002,
    /// Type mismatch
    E003,
    /// Missing expected symbol (paren, brace, semicolon, etc.)
    E004,
    /// File not found
    E005,
    /// Audio device error
    E006,
    /// Invalid escape sequence in string literal
    E007,
    /// Duplicate block (constructor, meta, realtime)
    E008,
    /// Missing required argument
    E009,
    /// Invalid parameter value
    E010,
}

impl ErrorCode {
    /// Numeric string form, e.g. "E001".
    const fn as_str(self) -> &'static str {
        match self {
            Self::E001 => "E001",
            Self::E002 => "E002",
            Self::E003 => "E003",
            Self::E004 => "E004",
            Self::E005 => "E005",
            Self::E006 => "E006",
            Self::E007 => "E007",
            Self::E008 => "E008",
            Self::E009 => "E009",
            Self::E010 => "E010",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Secondary span providing additional context for the primary error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedSpan {
    pub location: SourceLocation,
    pub label: String,
}

/// The main error type for all Doni operations.
///
/// Carries everything needed to produce a helpful diagnostic: the error
/// category, a human-readable message, optional source location, fix
/// suggestions, related source spans, and an optional structured error code.
#[derive(Debug, Clone)]
pub struct DoniError {
    pub kind: ErrorKind,
    pub message: String,
    /// Where in the source the error occurred, if applicable.
    pub location: Option<SourceLocation>,
    /// Suggestions for how to fix the error (shown as "help:" lines).
    pub suggestions: Vec<Suggestion>,
    /// Extra context lines (shown as "note:" lines).
    pub context: Vec<String>,
    /// Structured error code like E001, for IDE integration.
    pub code: Option<ErrorCode>,
    /// Secondary source locations that relate to the primary error
    /// (e.g. "first defined here" for a duplicate).
    pub related: Vec<RelatedSpan>,
    /// Set when the `??` operator propagated this error up the call stack.
    /// A function call can catch it and hand it to its caller; at the top
    /// level it stops the program.
    pub propagated: bool,
}

impl DoniError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            location: None,
            suggestions: Vec::new(),
            context: Vec::new(),
            code: None,
            related: Vec::new(),
            propagated: false,
        }
    }

    #[must_use]
    pub fn with_location(mut self, location: SourceLocation) -> Self {
        self.location = Some(location);
        self
    }

    #[must_use]
    pub fn with_suggestion(mut self, suggestion: Suggestion) -> Self {
        self.suggestions.push(suggestion);
        self
    }

    #[must_use]
    pub fn with_context(mut self, context: impl Into<String>) -> Self {
        self.context.push(context.into());
        self
    }

    #[must_use]
    pub fn with_code(mut self, code: ErrorCode) -> Self {
        self.code = Some(code);
        self
    }

    #[must_use]
    pub fn with_related(mut self, location: SourceLocation, label: impl Into<String>) -> Self {
        self.related.push(RelatedSpan {
            location,
            label: label.into(),
        });
        self
    }

    /// Name the file of every location that has none yet, so the report
    /// shows `song.doni:3:5` instead of `<input>:3:5`.
    #[must_use]
    pub fn in_file(mut self, file: &str) -> Self {
        let locations = self
            .location
            .iter_mut()
            .chain(self.related.iter_mut().map(|r| &mut r.location));
        for loc in locations {
            if loc.file.is_none() {
                loc.file = Some(file.to_string());
            }
        }
        self
    }

    const fn kind_label(&self) -> &'static str {
        match self.kind {
            ErrorKind::Syntax => "syntax error",
            ErrorKind::Runtime => "runtime error",
            ErrorKind::Audio => "audio error",
            ErrorKind::SampleLoad => "sample load error",
            ErrorKind::Analysis => "analysis error",
            ErrorKind::Io => "io error",
        }
    }
}

impl fmt::Display for DoniError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Header: "[E001] syntax error: unexpected token" or "syntax error: msg"
        if let Some(code) = self.code {
            write!(
                f,
                "{} {}: {}",
                format!("[{code}]").red().bold(),
                self.kind_label().red().bold(),
                self.message
            )?;
        } else {
            write!(f, "{}: {}", self.kind_label().red().bold(), self.message)?;
        }

        if let Some(ref loc) = self.location {
            let file = loc.file.as_deref().unwrap_or("<input>");
            write!(
                f,
                "\n  {} {}:{}:{}",
                "-->".blue().bold(),
                file,
                loc.line,
                loc.column
            )?;

            if let Some(ref source) = loc.source_line {
                let line_num = loc.line.to_string();
                let padding = " ".repeat(line_num.len());
                write!(f, "\n{} {}", padding, "|".blue().bold())?;
                write!(
                    f,
                    "\n{} {} {}",
                    line_num.blue().bold(),
                    "|".blue().bold(),
                    source
                )?;
                write!(
                    f,
                    "\n{} {} {}{}",
                    padding,
                    "|".blue().bold(),
                    " ".repeat(loc.column.saturating_sub(1)),
                    "^".red().bold()
                )?;
            }
        }

        // Related spans (secondary locations)
        for rel in &self.related {
            let file = rel.location.file.as_deref().unwrap_or("<input>");
            write!(
                f,
                "\n  {} {}:{}:{}",
                "-->".blue().bold(),
                file,
                rel.location.line,
                rel.location.column
            )?;

            if let Some(ref source) = rel.location.source_line {
                let line_num = rel.location.line.to_string();
                let padding = " ".repeat(line_num.len());
                write!(f, "\n{} {}", padding, "|".blue().bold())?;
                write!(
                    f,
                    "\n{} {} {}",
                    line_num.blue().bold(),
                    "|".blue().bold(),
                    source
                )?;
                write!(
                    f,
                    "\n{} {} {}{}",
                    padding,
                    "|".blue().bold(),
                    " ".repeat(rel.location.column.saturating_sub(1)),
                    "-".cyan().bold()
                )?;
            }

            write!(f, "\n  {} {}", "note:".cyan().bold(), rel.label)?;
        }

        for ctx in &self.context {
            write!(f, "\n  {} {}", "note:".cyan().bold(), ctx)?;
        }

        for suggestion in &self.suggestions {
            write!(f, "\n  {} {}", "help:".green().bold(), suggestion.message)?;
            if let Some(ref replacement) = suggestion.replacement {
                write!(f, "\n        {}", replacement.yellow())?;
            }
        }

        Ok(())
    }
}

impl std::error::Error for DoniError {}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::print_stdout,
    clippy::semicolon_inside_block
)]
mod tests {
    use super::*;

    #[test]
    fn error_basic_display() {
        let err = DoniError::new(ErrorKind::Syntax, "unexpected token");
        let output = format!("{err}");
        assert!(output.contains("unexpected token"));
    }

    #[test]
    fn error_with_location() {
        let err =
            DoniError::new(ErrorKind::Syntax, "unexpected '}'").with_location(SourceLocation {
                line: 3,
                column: 5,
                file: Some("test.doni".to_string()),
                source_line: Some("    } extra".to_string()),
            });
        let output = format!("{err}");
        assert!(output.contains("test.doni:3:5"));
    }

    #[test]
    fn error_with_suggestion() {
        let err = DoniError::new(ErrorKind::Syntax, "unknown command 'plya'").with_suggestion(
            Suggestion {
                message: "did you mean 'play'?".to_string(),
                replacement: Some("play".to_string()),
            },
        );
        let output = format!("{err}");
        assert!(output.contains("did you mean"));
        assert!(output.contains("play"));
    }

    #[test]
    fn error_with_context() {
        let err = DoniError::new(ErrorKind::Runtime, "variable not found")
            .with_context("in function 'main'");
        let output = format!("{err}");
        assert!(output.contains("in function"));
    }

    #[test]
    fn in_file_names_locations_without_a_file() {
        let here = SourceLocation {
            line: 1,
            column: 2,
            file: None,
            source_line: None,
        };
        let there = SourceLocation {
            file: Some("other.doni".to_string()),
            ..here.clone()
        };
        let err = DoniError::new(ErrorKind::Runtime, "boom")
            .with_location(here.clone())
            .with_related(here, "a")
            .with_related(there, "b")
            .in_file("song.doni");
        assert_eq!(err.location.unwrap().file.as_deref(), Some("song.doni"));
        assert_eq!(err.related[0].location.file.as_deref(), Some("song.doni"));
        assert_eq!(err.related[1].location.file.as_deref(), Some("other.doni"));
    }

    #[test]
    fn error_kinds_display_correctly() {
        let kinds = [
            (ErrorKind::Syntax, "syntax error"),
            (ErrorKind::Runtime, "runtime error"),
            (ErrorKind::Audio, "audio error"),
            (ErrorKind::SampleLoad, "sample load error"),
            (ErrorKind::Analysis, "analysis error"),
            (ErrorKind::Io, "io error"),
        ];
        for (kind, expected_label) in kinds {
            let err = DoniError::new(kind, "test");
            assert_eq!(err.kind_label(), expected_label);
        }
    }

    #[test]
    fn error_builder_chain() {
        let err = DoniError::new(ErrorKind::Audio, "device not found")
            .with_location(SourceLocation {
                line: 1,
                column: 1,
                file: None,
                source_line: None,
            })
            .with_context("while initializing audio")
            .with_suggestion(Suggestion {
                message: "check audio device".to_string(),
                replacement: None,
            });
        assert_eq!(err.context.len(), 1);
        assert_eq!(err.suggestions.len(), 1);
        assert!(err.location.is_some());
    }

    #[test]
    fn display_anonymous_location_with_source() {
        let err = DoniError::new(ErrorKind::Syntax, "bad").with_location(SourceLocation {
            line: 1,
            column: 3,
            file: None,
            source_line: Some("  @bad".to_string()),
        });
        let output = format!("{err}");
        assert!(output.contains("<input>:1:3"));
        assert!(output.contains("@bad"));
    }

    #[test]
    fn display_suggestion_with_replacement() {
        let err = DoniError::new(ErrorKind::Syntax, "typo")
            .with_suggestion(Suggestion {
                message: "did you mean 'play'?".to_string(),
                replacement: Some("play".to_string()),
            })
            .with_context("in expression");
        let output = format!("{err}");
        assert!(output.contains("play"));
        assert!(output.contains("in expression"));
    }

    // --- Error code tests ---

    #[test]
    fn error_code_display() {
        assert_eq!(ErrorCode::E001.to_string(), "E001");
        assert_eq!(ErrorCode::E010.to_string(), "E010");
    }

    #[test]
    fn error_code_as_str() {
        assert_eq!(ErrorCode::E001.as_str(), "E001");
        assert_eq!(ErrorCode::E005.as_str(), "E005");
        assert_eq!(ErrorCode::E010.as_str(), "E010");
    }

    #[test]
    fn error_code_all_variants() {
        let codes = [
            (ErrorCode::E001, "E001"),
            (ErrorCode::E002, "E002"),
            (ErrorCode::E003, "E003"),
            (ErrorCode::E004, "E004"),
            (ErrorCode::E005, "E005"),
            (ErrorCode::E006, "E006"),
            (ErrorCode::E007, "E007"),
            (ErrorCode::E008, "E008"),
            (ErrorCode::E009, "E009"),
            (ErrorCode::E010, "E010"),
        ];
        for (code, expected) in codes {
            assert_eq!(code.as_str(), expected);
            assert_eq!(code.to_string(), expected);
        }
    }

    #[test]
    fn error_with_code_display() {
        let err =
            DoniError::new(ErrorKind::Syntax, "unexpected token 'foo'").with_code(ErrorCode::E001);
        let output = format!("{err}");
        assert!(output.contains("[E001]"));
        assert!(output.contains("syntax error"));
        assert!(output.contains("unexpected token 'foo'"));
    }

    #[test]
    fn error_without_code_no_bracket() {
        let err = DoniError::new(ErrorKind::Syntax, "some error");
        let output = format!("{err}");
        assert!(!output.contains('['));
    }

    #[test]
    fn error_code_builder() {
        let err = DoniError::new(ErrorKind::Audio, "device error").with_code(ErrorCode::E006);
        assert_eq!(err.code, Some(ErrorCode::E006));
    }

    #[test]
    fn error_code_equality() {
        assert_eq!(ErrorCode::E001, ErrorCode::E001);
        assert_ne!(ErrorCode::E001, ErrorCode::E002);
    }

    #[test]
    fn error_code_copy() {
        let code = ErrorCode::E003;
        let copy = code;
        assert_eq!(code, copy);
    }

    // --- Related span tests ---

    #[test]
    fn related_span_basic() {
        let err = DoniError::new(ErrorKind::Syntax, "duplicate block")
            .with_code(ErrorCode::E008)
            .with_location(SourceLocation {
                line: 10,
                column: 1,
                file: Some("test.doni".to_string()),
                source_line: Some("constructor {}".to_string()),
            })
            .with_related(
                SourceLocation {
                    line: 3,
                    column: 1,
                    file: Some("test.doni".to_string()),
                    source_line: Some("constructor {}".to_string()),
                },
                "first declared here",
            );

        let output = format!("{err}");
        assert!(output.contains("[E008]"));
        assert!(output.contains("test.doni:10:1"));
        assert!(output.contains("test.doni:3:1"));
        assert!(output.contains("first declared here"));
    }

    #[test]
    fn related_span_without_source() {
        let err = DoniError::new(ErrorKind::Syntax, "conflict").with_related(
            SourceLocation {
                line: 5,
                column: 3,
                file: None,
                source_line: None,
            },
            "previously seen here",
        );
        let output = format!("{err}");
        assert!(output.contains("<input>:5:3"));
        assert!(output.contains("previously seen here"));
    }

    #[test]
    fn related_span_with_source_shows_caret() {
        let err = DoniError::new(ErrorKind::Syntax, "conflict").with_related(
            SourceLocation {
                line: 7,
                column: 5,
                file: Some("a.doni".to_string()),
                source_line: Some("    constructor {}".to_string()),
            },
            "declared here",
        );
        let output = format!("{err}");
        assert!(output.contains("a.doni:7:5"));
        assert!(output.contains("constructor"));
        assert!(output.contains("declared here"));
    }

    #[test]
    fn multiple_related_spans() {
        let err = DoniError::new(ErrorKind::Runtime, "conflict")
            .with_related(
                SourceLocation {
                    line: 1,
                    column: 1,
                    file: None,
                    source_line: None,
                },
                "first here",
            )
            .with_related(
                SourceLocation {
                    line: 2,
                    column: 1,
                    file: None,
                    source_line: None,
                },
                "second here",
            );
        assert_eq!(err.related.len(), 2);
        let output = format!("{err}");
        assert!(output.contains("first here"));
        assert!(output.contains("second here"));
    }

    #[test]
    fn full_error_with_all_fields() {
        let err = DoniError::new(ErrorKind::Syntax, "duplicate constructor block")
            .with_code(ErrorCode::E008)
            .with_location(SourceLocation {
                line: 10,
                column: 1,
                file: Some("test.doni".to_string()),
                source_line: Some("constructor {}".to_string()),
            })
            .with_related(
                SourceLocation {
                    line: 3,
                    column: 1,
                    file: Some("test.doni".to_string()),
                    source_line: Some("constructor {}".to_string()),
                },
                "first declared here",
            )
            .with_context("only one constructor block allowed")
            .with_suggestion(Suggestion {
                message: "remove the duplicate block".to_string(),
                replacement: None,
            });

        let output = format!("{err}");
        assert!(output.contains("[E008]"));
        assert!(output.contains("syntax error"));
        assert!(output.contains("duplicate constructor block"));
        assert!(output.contains("test.doni:10:1"));
        assert!(output.contains("test.doni:3:1"));
        assert!(output.contains("first declared here"));
        assert!(output.contains("only one constructor block allowed"));
        assert!(output.contains("remove the duplicate block"));
    }

    #[test]
    fn builder_chain_with_code_and_related() {
        let err = DoniError::new(ErrorKind::Audio, "device failed")
            .with_code(ErrorCode::E006)
            .with_location(SourceLocation {
                line: 1,
                column: 1,
                file: None,
                source_line: None,
            })
            .with_related(
                SourceLocation {
                    line: 2,
                    column: 2,
                    file: None,
                    source_line: None,
                },
                "device config here",
            )
            .with_context("in audio engine")
            .with_suggestion(Suggestion {
                message: "check audio device".to_string(),
                replacement: None,
            });

        assert_eq!(err.code, Some(ErrorCode::E006));
        assert_eq!(err.related.len(), 1);
        assert_eq!(err.context.len(), 1);
        assert_eq!(err.suggestions.len(), 1);
        assert!(err.location.is_some());
    }

    #[test]
    fn error_code_debug() {
        let code = ErrorCode::E001;
        let debug = format!("{code:?}");
        assert_eq!(debug, "E001");
    }

    #[test]
    fn related_span_struct_fields() {
        let span = RelatedSpan {
            location: SourceLocation {
                line: 5,
                column: 10,
                file: Some("x.doni".to_string()),
                source_line: Some("let x = 1".to_string()),
            },
            label: "defined here".to_string(),
        };
        assert_eq!(span.location.line, 5);
        assert_eq!(span.location.column, 10);
        assert_eq!(span.label, "defined here");
    }

    #[test]
    fn display_suggestion_without_replacement() {
        let err = DoniError::new(ErrorKind::Audio, "device error").with_suggestion(Suggestion {
            message: "check audio device".to_string(),
            replacement: None,
        });
        let output = format!("{err}");
        assert!(output.contains("check audio device"));
        assert!(output.contains("help:"));
    }

    #[test]
    fn display_location_without_source_line() {
        let err = DoniError::new(ErrorKind::Runtime, "fail").with_location(SourceLocation {
            line: 10,
            column: 5,
            file: Some("test.doni".to_string()),
            source_line: None,
        });
        let output = format!("{err}");
        assert!(output.contains("test.doni:10:5"));
        assert!(!output.contains('^'));
    }

    #[test]
    fn display_anonymous_location_without_source_line() {
        let err = DoniError::new(ErrorKind::Syntax, "unexpected").with_location(SourceLocation {
            line: 1,
            column: 1,
            file: None,
            source_line: None,
        });
        let output = format!("{err}");
        assert!(output.contains("<input>:1:1"));
        assert!(!output.contains('^'));
    }

    #[test]
    fn display_full_error_all_fields() {
        let err = DoniError::new(ErrorKind::Syntax, "unexpected '}'")
            .with_location(SourceLocation {
                line: 5,
                column: 3,
                file: Some("main.doni".to_string()),
                source_line: Some("  } extra".to_string()),
            })
            .with_context("while parsing block")
            .with_context("in function 'main'")
            .with_suggestion(Suggestion {
                message: "remove extra brace".to_string(),
                replacement: Some(String::new()),
            })
            .with_suggestion(Suggestion {
                message: "check matching braces".to_string(),
                replacement: None,
            });
        let output = format!("{err}");
        assert!(output.contains("main.doni:5:3"));
        assert!(output.contains("} extra"));
        assert!(output.contains('^'));
        assert!(output.contains("while parsing block"));
        assert!(output.contains("in function"));
        assert!(output.contains("remove extra brace"));
        assert!(output.contains("check matching braces"));
    }

    #[test]
    fn error_is_std_error() {
        let err = DoniError::new(ErrorKind::Io, "file not found");
        let std_err: &dyn std::error::Error = &err;
        assert!(std_err.to_string().contains("file not found"));
    }

    #[test]
    fn error_clone() {
        let err = DoniError::new(ErrorKind::Audio, "device failed")
            .with_location(SourceLocation {
                line: 1,
                column: 1,
                file: None,
                source_line: None,
            })
            .with_suggestion(Suggestion {
                message: "hint".to_string(),
                replacement: None,
            })
            .with_context("ctx");
        let cloned = err.clone();
        assert_eq!(cloned.kind, err.kind);
        assert_eq!(cloned.message, err.message);
        assert_eq!(cloned.location, err.location);
        assert_eq!(cloned.suggestions, err.suggestions);
        assert_eq!(cloned.context, err.context);
    }

    /// A writer that fails once `limit` bytes have been written.
    struct FailAfter {
        limit: usize,
        written: usize,
    }

    impl fmt::Write for FailAfter {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            self.written += s.len();
            if self.written > self.limit {
                Err(fmt::Error)
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn display_propagates_writer_errors_at_every_step() {
        use std::fmt::Write as _;

        let source = "sound a = load(\"x.wav\")";
        let loc = SourceLocation {
            file: Some("demo.doni".to_string()),
            line: 3,
            column: 5,
            source_line: Some(source.to_string()),
        };
        let errors = [
            DoniError::new(ErrorKind::Syntax, "boom")
                .with_code(ErrorCode::E001)
                .with_location(loc.clone())
                .with_related(loc.clone(), "first defined here")
                .with_context("while loading")
                .with_suggestion(Suggestion {
                    message: "try this".to_string(),
                    replacement: Some("load(\"y.wav\")".to_string()),
                }),
            DoniError::new(ErrorKind::Runtime, "boom").with_location(loc),
        ];

        for err in &errors {
            let full = err.to_string().len();
            for limit in 0..full {
                let mut w = FailAfter { limit, written: 0 };
                assert!(write!(w, "{err}").is_err(), "limit {limit} should fail");
            }
        }
    }
}
