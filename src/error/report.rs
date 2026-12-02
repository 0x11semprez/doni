use colored::Colorize;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    pub line: usize,
    pub column: usize,
    pub file: Option<String>,
    pub source_line: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub message: String,
    pub replacement: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    Syntax,
    Runtime,
    Audio,
    SampleLoad,
    Analysis,
    Plugin,
    Io,
}

#[derive(Debug, Clone)]
pub struct DoniError {
    pub kind: ErrorKind,
    pub message: String,
    pub location: Option<SourceLocation>,
    pub suggestions: Vec<Suggestion>,
    pub context: Vec<String>,
}

impl DoniError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            location: None,
            suggestions: Vec::new(),
            context: Vec::new(),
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

    const fn kind_label(&self) -> &'static str {
        match self.kind {
            ErrorKind::Syntax => "syntax error",
            ErrorKind::Runtime => "runtime error",
            ErrorKind::Audio => "audio error",
            ErrorKind::SampleLoad => "sample load error",
            ErrorKind::Analysis => "analysis error",
            ErrorKind::Plugin => "plugin error",
            ErrorKind::Io => "io error",
        }
    }
}

impl fmt::Display for DoniError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind_label().red().bold(), self.message)?;

        if let Some(ref loc) = self.location {
            let file = loc.file.as_deref().unwrap_or("<repl>");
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
    fn error_kinds_display_correctly() {
        let kinds = [
            (ErrorKind::Syntax, "syntax error"),
            (ErrorKind::Runtime, "runtime error"),
            (ErrorKind::Audio, "audio error"),
            (ErrorKind::SampleLoad, "sample load error"),
            (ErrorKind::Analysis, "analysis error"),
            (ErrorKind::Plugin, "plugin error"),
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
    fn display_repl_location_with_source() {
        let err = DoniError::new(ErrorKind::Syntax, "bad").with_location(SourceLocation {
            line: 1,
            column: 3,
            file: None,
            source_line: Some("  @bad".to_string()),
        });
        let output = format!("{err}");
        assert!(output.contains("<repl>:1:3"));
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
}
