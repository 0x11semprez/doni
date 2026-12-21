//! Entry point for the `doni` binary.
//!
//! Dispatches to the appropriate mode based on CLI arguments:
//! run a file, evaluate an expression, start a REPL, dump tokens/AST for
//! debugging, format source files, or start a session server for editor
//! integration.

use doni::cli::{Action, Cli};
use doni::interpreter::Interpreter;
use doni::lexer::Lexer;
use doni::parser::parse::Parser;
use doni::repl::Repl;
use doni::runtime::PlaybackSink;
use doni::session::Session;
use std::process::ExitCode;

#[allow(clippy::print_stdout, clippy::print_stderr)]
fn main() -> ExitCode {
    let cli = match Cli::parse_from(std::env::args().skip(1)) {
        Ok(cli) => cli,
        Err(msg) => {
            eprintln!("error: {msg}");
            eprintln!("Run 'doni --help' for usage.");
            return ExitCode::from(2);
        }
    };

    match cli.action {
        Action::Version => {
            println!("doni v{}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Action::Help => {
            println!("{}", Cli::help_text());
            ExitCode::SUCCESS
        }
        Action::RunFile(path) => run_file(&path),
        Action::Eval(code) => run_source(&code, "<eval>", None),
        Action::DumpTokens(path) => dump_tokens(&path),
        Action::DumpAst(path) => dump_ast(&path),
        Action::Format { paths, check } => format_files(&paths, check),
        Action::Session => run_session_mode(),
        Action::Repl => match Repl::new().run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::from(1)
            }
        },
    }
}

/// Start session mode: a JSON-based protocol server that editors use to send
/// commands and receive results over stdin/stdout. Set `DONI_NO_AUDIO=1` to
/// disable audio output (useful for testing or headless environments).
fn run_session_mode() -> ExitCode {
    let no_audio = std::env::var("DONI_NO_AUDIO").is_ok_and(|v| !v.is_empty() && v != "0");
    let stdout = std::io::stdout().lock();
    let mut session = Session::new(stdout, no_audio);
    let stdin = std::io::stdin().lock();
    let mut reader = std::io::BufReader::new(stdin);
    session.run(&mut reader);
    ExitCode::SUCCESS
}

#[allow(clippy::print_stdout, clippy::print_stderr)]
fn run_file(path: &std::path::Path) -> ExitCode {
    let source = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: cannot read '{}': {e}", path.display());
            return ExitCode::from(1);
        }
    };
    let base_dir = path.parent().map(std::path::Path::to_path_buf);
    run_source(&source, &path.display().to_string(), base_dir)
}

#[allow(clippy::print_stdout, clippy::print_stderr)]
fn run_source(source: &str, label: &str, base_dir: Option<std::path::PathBuf>) -> ExitCode {
    let mut lexer = Lexer::new(source);
    let tokens = match lexer.tokenize() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{}", e.in_file(label));
            return ExitCode::from(1);
        }
    };

    let mut parser = Parser::new(tokens);
    let program = match parser.parse() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{}", e.in_file(label));
            return ExitCode::from(1);
        }
    };

    let mut interp = Interpreter::new(PlaybackSink::from_env());
    interp.set_base_dir(base_dir);
    match interp.run(&program) {
        Ok(_) => {
            for line in &interp.output().lines {
                println!("{line}");
            }
            let sink = interp.into_sink();
            if let Some(e) = sink.device_error() {
                eprintln!("warning: sound disabled: {e}");
            }
            // Block until all queued audio finishes playing. Without this,
            // the process would exit and cpal would drop the audio stream
            // before playback completes. Ctrl-C interrupts early.
            sink.wait_until_finished();
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}", e.in_file(label));
            ExitCode::from(1)
        }
    }
}

#[allow(clippy::print_stdout, clippy::print_stderr)]
fn format_files(paths: &[std::path::PathBuf], check: bool) -> ExitCode {
    let mut failed = false;
    let mut unformatted = false;

    for path in paths {
        let raw = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: cannot read '{}': {e}", path.display());
                failed = true;
                continue;
            }
        };

        let source = if raw.contains('\r') {
            std::borrow::Cow::Owned(raw.replace('\r', ""))
        } else {
            std::borrow::Cow::Borrowed(raw.as_str())
        };

        let formatted = match doni::formatter::format_source(&source) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("{}: {e}", path.display());
                failed = true;
                continue;
            }
        };

        if formatted == source {
            continue;
        }

        if check {
            println!("would reformat {}", path.display());
            unformatted = true;
        } else if let Err(e) = std::fs::write(path, &formatted) {
            eprintln!("error: cannot write '{}': {e}", path.display());
            failed = true;
        } else {
            println!("formatted {}", path.display());
        }
    }

    if failed || unformatted {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

#[allow(clippy::print_stdout, clippy::print_stderr)]
fn dump_tokens(path: &std::path::Path) -> ExitCode {
    let source = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: cannot read '{}': {e}", path.display());
            return ExitCode::from(1);
        }
    };

    let mut lexer = Lexer::new(&source);
    match lexer.tokenize() {
        Ok(tokens) => {
            for tok in &tokens {
                println!(
                    "{}:{} {:?} {:?}",
                    tok.span.line, tok.span.column, tok.kind, tok.lexeme
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

#[allow(clippy::print_stdout, clippy::print_stderr)]
fn dump_ast(path: &std::path::Path) -> ExitCode {
    let source = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: cannot read '{}': {e}", path.display());
            return ExitCode::from(1);
        }
    };

    let mut lexer = Lexer::new(&source);
    let tokens = match lexer.tokenize() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };

    let mut parser = Parser::new(tokens);
    match parser.parse() {
        Ok(program) => {
            println!("{program:#?}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}
