//! CLI argument definitions and parser.
//!
//! Hand-rolled instead of using clap to keep the binary small and
//! startup instant. The parser is a simple match on the first argument.

use std::path::PathBuf;

/// What the CLI should do after parsing arguments.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Print version string.
    Version,
    /// Print usage help.
    Help,
    /// Execute a source file.
    RunFile(PathBuf),
    /// Evaluate an inline expression.
    Eval(String),
    /// Lex a file and dump tokens.
    DumpTokens(PathBuf),
    /// Parse a file and dump the AST.
    DumpAst(PathBuf),
    /// Format source files in place, or check them with `--check`.
    Format { paths: Vec<PathBuf>, check: bool },
    /// Start a long-lived session (JSON-RPC on stdin/stdout).
    Session,
    /// Start the interactive REPL.
    Repl,
}

/// Parsed command-line interface.
#[derive(Debug)]
pub struct Cli {
    pub action: Action,
}

impl Cli {
    /// Parse CLI arguments from an iterator (excluding the program name).
    ///
    /// Accepts the same iterator shape as `std::env::args().skip(1)`.
    pub fn parse_from<I>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = String>,
    {
        let mut args = args.into_iter();

        let Some(first) = args.next() else {
            return Ok(Self {
                action: Action::Repl,
            });
        };

        let action = match first.as_str() {
            "--version" | "-V" => Action::Version,
            "--help" | "-h" => Action::Help,
            "-e" => {
                let code = args
                    .next()
                    .ok_or_else(|| "-e requires a code argument".to_string())?;
                Action::Eval(code)
            }
            "--dump-tokens" => {
                let path = args
                    .next()
                    .ok_or_else(|| "--dump-tokens requires a file path".to_string())?;
                Action::DumpTokens(PathBuf::from(path))
            }
            "--dump-ast" => {
                let path = args
                    .next()
                    .ok_or_else(|| "--dump-ast requires a file path".to_string())?;
                Action::DumpAst(PathBuf::from(path))
            }
            "session" => Action::Session,
            "fmt" => {
                let mut check = false;
                let mut paths = Vec::new();
                for arg in args.by_ref() {
                    if arg == "--check" {
                        check = true;
                    } else if arg.starts_with('-') {
                        return Err(format!("unknown fmt option: {arg}"));
                    } else {
                        paths.push(PathBuf::from(arg));
                    }
                }
                if paths.is_empty() {
                    return Err("fmt requires at least one file path".to_string());
                }
                Action::Format { paths, check }
            }
            other => {
                if other.starts_with('-') {
                    return Err(format!("unknown option: {other}"));
                }
                Action::RunFile(PathBuf::from(other))
            }
        };

        Ok(Self { action })
    }

    /// Format the help text.
    pub fn help_text() -> &'static str {
        "\
doni — a language for live sound mixing

Usage:
  doni                     Start the interactive REPL
  doni <file.doni>         Execute a source file
  doni -e \"<code>\"         Evaluate an inline expression
  doni --dump-tokens <f>   Lex a file and print tokens
  doni --dump-ast <f>      Parse a file and print the AST
  doni session             Start a long-lived session (JSON-RPC)
  doni fmt [--check] <f>…  Format files in place (--check: only report)

Options:
  -h, --help               Print this help message
  -V, --version            Print version"
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, String> {
        Cli::parse_from(args.iter().map(ToString::to_string))
    }

    #[test]
    fn fmt_collects_paths() {
        let cli = parse(&["fmt", "a.doni", "b.doni"]).unwrap();
        assert_eq!(
            cli.action,
            Action::Format {
                paths: vec![PathBuf::from("a.doni"), PathBuf::from("b.doni")],
                check: false
            }
        );
    }

    #[test]
    fn fmt_check_flag() {
        let cli = parse(&["fmt", "--check", "a.doni"]).unwrap();
        assert_eq!(
            cli.action,
            Action::Format {
                paths: vec![PathBuf::from("a.doni")],
                check: true
            }
        );
    }

    #[test]
    fn fmt_without_paths_is_error() {
        assert!(parse(&["fmt"]).is_err());
        assert!(parse(&["fmt", "--bogus", "a.doni"]).is_err());
    }

    #[test]
    fn no_args_means_repl() {
        let cli = parse(&[]).unwrap();
        assert_eq!(cli.action, Action::Repl);
    }

    #[test]
    fn version_long() {
        let cli = parse(&["--version"]).unwrap();
        assert_eq!(cli.action, Action::Version);
    }

    #[test]
    fn version_short() {
        let cli = parse(&["-V"]).unwrap();
        assert_eq!(cli.action, Action::Version);
    }

    #[test]
    fn help_long() {
        let cli = parse(&["--help"]).unwrap();
        assert_eq!(cli.action, Action::Help);
    }

    #[test]
    fn help_short() {
        let cli = parse(&["-h"]).unwrap();
        assert_eq!(cli.action, Action::Help);
    }

    #[test]
    fn eval_flag() {
        let cli = parse(&["-e", "1 + 2"]).unwrap();
        assert_eq!(cli.action, Action::Eval("1 + 2".to_string()));
    }

    #[test]
    fn eval_missing_arg() {
        let err = parse(&["-e"]).unwrap_err();
        assert!(err.contains("requires"));
    }

    #[test]
    fn run_file() {
        let cli = parse(&["demo.doni"]).unwrap();
        assert_eq!(cli.action, Action::RunFile(PathBuf::from("demo.doni")));
    }

    #[test]
    fn dump_tokens() {
        let cli = parse(&["--dump-tokens", "test.doni"]).unwrap();
        assert_eq!(cli.action, Action::DumpTokens(PathBuf::from("test.doni")));
    }

    #[test]
    fn dump_ast() {
        let cli = parse(&["--dump-ast", "test.doni"]).unwrap();
        assert_eq!(cli.action, Action::DumpAst(PathBuf::from("test.doni")));
    }

    #[test]
    fn dump_tokens_missing_path() {
        let err = parse(&["--dump-tokens"]).unwrap_err();
        assert!(err.contains("requires"));
    }

    #[test]
    fn dump_ast_missing_path() {
        let err = parse(&["--dump-ast"]).unwrap_err();
        assert!(err.contains("requires"));
    }

    #[test]
    fn session_command() {
        let cli = parse(&["session"]).unwrap();
        assert_eq!(cli.action, Action::Session);
    }

    #[test]
    fn unknown_option() {
        let err = parse(&["--bogus"]).unwrap_err();
        assert!(err.contains("unknown option"));
    }

    #[test]
    fn help_text_not_empty() {
        assert_ne!(Cli::help_text(), "");
    }
}
