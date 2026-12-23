//! REPL session: prompt, lex, parse, eval, print, repeat.
//!
//! I/O is behind a [`ReplIO`] trait so tests can inject fake
//! stdin/stdout without touching the terminal.

use crate::interpreter::{CommandSink, Interpreter};
use crate::lexer::Lexer;
use crate::parser::parse::Parser;
use crate::runtime::PlaybackSink;
use std::any::Any;
use std::io::{self, BufRead, Write};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// I/O abstraction for the REPL, allowing test injection.
pub trait ReplIO: std::fmt::Debug {
    fn read_line(&mut self, buf: &mut String) -> io::Result<usize>;
    fn write_str(&mut self, s: &str) -> io::Result<()>;
    fn flush(&mut self) -> io::Result<()>;
    fn as_any(&self) -> &dyn Any;
}

/// REPL I/O over any buffered reader and writer (stdin/stdout in practice).
#[derive(Debug)]
struct StreamIO<R, W> {
    input: R,
    output: W,
}

impl<R, W> ReplIO for StreamIO<R, W>
where
    R: BufRead + std::fmt::Debug + 'static,
    W: Write + std::fmt::Debug + 'static,
{
    fn read_line(&mut self, buf: &mut String) -> io::Result<usize> {
        self.input.read_line(buf)
    }

    fn write_str(&mut self, s: &str) -> io::Result<()> {
        self.output.write_all(s.as_bytes())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Result from processing a single REPL command or input.
#[derive(Debug, PartialEq, Eq)]
pub enum ReplAction {
    Continue,
    Exit,
}

/// The Doni REPL.
#[derive(Debug)]
pub struct Repl<S: CommandSink = PlaybackSink> {
    interpreter: Interpreter<S>,
    history: Vec<String>,
    io: Box<dyn ReplIO>,
}

impl Repl<PlaybackSink> {
    /// Create a REPL on stdin/stdout that plays sound on the default
    /// output device. `DONI_NO_AUDIO` turns sound off.
    #[allow(clippy::print_stdout, clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            interpreter: Interpreter::new(PlaybackSink::from_env()),
            history: Vec::new(),
            io: Box::new(StreamIO {
                input: io::stdin().lock(),
                output: io::stdout(),
            }),
        }
    }
}

impl<S: CommandSink> Repl<S> {
    /// Create a REPL with custom I/O and command sink (for testing).
    pub fn with_io(io: Box<dyn ReplIO>, sink: S) -> Self {
        Self {
            interpreter: Interpreter::new(sink),
            history: Vec::new(),
            io,
        }
    }

    /// Run the REPL loop until exit.
    #[allow(clippy::print_stdout, clippy::print_stderr)]
    pub fn run(&mut self) -> Result<(), io::Error> {
        self.write_line(&format!("doni v{VERSION} — interactive shell"))?;
        self.write_line("type .help for commands, .quit to exit")?;

        let mut buffer = String::new();
        let mut continuation = false;

        loop {
            let prompt = if continuation { "  ... " } else { "doni> " };
            self.write_str(prompt)?;
            self.io.flush()?;

            let mut line = String::new();
            let bytes_read = self.io.read_line(&mut line)?;

            if bytes_read == 0 {
                self.write_line("")?;
                break;
            }

            let trimmed = line.trim();

            if !continuation && trimmed.is_empty() {
                continue;
            }

            if !continuation && trimmed.starts_with('.') {
                match self.handle_dot_command(trimmed)? {
                    ReplAction::Exit => break,
                    ReplAction::Continue => continue,
                }
            }

            buffer.push_str(&line);

            if input_is_incomplete(&buffer) {
                continuation = true;
                continue;
            }

            // Never empty: blank lines are skipped above unless a block is
            // already open, and an open block holds its first line.
            let input = buffer.trim().to_string();
            buffer.clear();
            continuation = false;

            self.history.push(input.clone());
            self.eval_and_print(&input)?;
        }

        Ok(())
    }

    /// Process a dot-command.
    fn handle_dot_command(&mut self, cmd: &str) -> Result<ReplAction, io::Error> {
        match cmd {
            ".quit" | ".exit" | ".q" => Ok(ReplAction::Exit),
            ".help" | ".h" => {
                self.write_line("commands:")?;
                self.write_line("  .help    — show this message")?;
                self.write_line("  .quit    — exit the REPL")?;
                self.write_line("  .clear   — reset interpreter state")?;
                self.write_line("  .env     — show defined variables")?;
                self.write_line("  .history — show input history")?;
                Ok(ReplAction::Continue)
            }
            ".clear" => {
                self.interpreter.reset();
                self.write_line("state cleared")?;
                Ok(ReplAction::Continue)
            }
            ".env" => {
                let env_dump = self.interpreter.dump_env();
                if env_dump.is_empty() {
                    self.write_line("(no variables defined)")?;
                } else {
                    for (name, value) in &env_dump {
                        self.write_line(&format!("  {name}: {value}"))?;
                    }
                }
                Ok(ReplAction::Continue)
            }
            ".history" | ".hist" => {
                if self.history.is_empty() {
                    self.write_line("(no history)")?;
                } else {
                    let lines: Vec<String> = self
                        .history
                        .iter()
                        .enumerate()
                        .map(|(i, entry)| format!("  {}: {entry}", i + 1))
                        .collect();
                    for line in &lines {
                        self.write_line(line)?;
                    }
                }
                Ok(ReplAction::Continue)
            }
            _ => {
                self.write_line(&format!("unknown command: {cmd}"))?;
                self.write_line("type .help for available commands")?;
                Ok(ReplAction::Continue)
            }
        }
    }

    /// Evaluate input and print the result or error.
    fn eval_and_print(&mut self, input: &str) -> Result<(), io::Error> {
        let source = wrap_for_repl(input);

        let mut lexer = Lexer::new(&source);
        let tokens = match lexer.tokenize() {
            Ok(t) => t,
            Err(e) => {
                self.write_line(&format!("{e}"))?;
                return Ok(());
            }
        };

        let mut parser = Parser::new(tokens);
        let program = match parser.parse() {
            Ok(p) => p,
            Err(e) => {
                self.write_line(&format!("{e}"))?;
                return Ok(());
            }
        };

        match self.interpreter.run(&program) {
            Ok(value) => {
                let printed: Vec<String> = self.interpreter.output().lines.clone();
                self.interpreter.clear_output();

                for line in &printed {
                    self.write_line(line)?;
                }

                let display = format!("{value}");
                if display != "void" {
                    self.write_line(&format!("=> {display}"))?;
                }
            }
            Err(e) => {
                self.write_line(&format!("{e}"))?;
            }
        }

        Ok(())
    }

    fn write_str(&mut self, s: &str) -> Result<(), io::Error> {
        self.io.write_str(s)
    }

    fn write_line(&mut self, s: &str) -> Result<(), io::Error> {
        self.io.write_str(s)?;
        self.io.write_str("\n")
    }
}

/// Wrap REPL input for the parser. `use` statements pass through;
/// other input is wrapped in a `constructor { ... }` block.
fn wrap_for_repl(input: &str) -> String {
    let trimmed = input.trim();

    if trimmed.starts_with("use ") {
        return trimmed.to_string();
    }

    if trimmed.starts_with("constructor ")
        || trimmed.starts_with("meta ")
        || trimmed.starts_with("realtime ")
    {
        return trimmed.to_string();
    }

    format!("constructor {{ {trimmed} }}")
}

/// Check if input has unclosed braces (needs continuation).
fn input_is_incomplete(input: &str) -> bool {
    let mut depth: i32 = 0;
    let mut in_string = false;
    let mut prev_char = '\0';

    for ch in input.chars() {
        if ch == '"' && prev_char != '\\' {
            in_string = !in_string;
        }
        if !in_string {
            match ch {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
        }
        prev_char = ch;
    }

    depth > 0
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::semicolon_inside_block
)]
mod tests {
    use super::*;
    use crate::interpreter::VecSink;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Test I/O that uses pre-loaded input lines and captures output via shared buffer.
    #[derive(Debug)]
    struct TestIO {
        input_lines: Vec<String>,
        input_pos: usize,
        captured: Rc<RefCell<String>>,
    }

    impl TestIO {
        fn new(lines: Vec<&str>, captured: Rc<RefCell<String>>) -> Self {
            Self {
                input_lines: lines.into_iter().map(|s| format!("{s}\n")).collect(),
                input_pos: 0,
                captured,
            }
        }
    }

    impl ReplIO for TestIO {
        fn read_line(&mut self, buf: &mut String) -> io::Result<usize> {
            if self.input_pos >= self.input_lines.len() {
                return Ok(0);
            }
            let line = &self.input_lines[self.input_pos];
            self.input_pos += 1;
            buf.push_str(line);
            Ok(line.len())
        }

        fn write_str(&mut self, s: &str) -> io::Result<()> {
            self.captured.borrow_mut().push_str(s);
            Ok(())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    fn run_repl(lines: Vec<&str>) -> String {
        let captured = Rc::new(RefCell::new(String::new()));
        let io = Box::new(TestIO::new(lines, Rc::clone(&captured)));
        let mut repl = Repl::with_io(io, VecSink::default());
        repl.run().unwrap();
        captured.borrow().clone()
    }

    #[test]
    fn banner_shown() {
        let output = run_repl(vec![]);
        assert!(output.contains("doni v"));
        assert!(output.contains("interactive shell"));
    }

    #[test]
    fn dot_help() {
        let output = run_repl(vec![".help"]);
        assert!(output.contains(".help"));
        assert!(output.contains(".quit"));
        assert!(output.contains(".clear"));
        assert!(output.contains(".env"));
    }

    #[test]
    fn dot_quit_exits() {
        let output = run_repl(vec![".quit"]);
        assert!(output.contains("doni v"));
        // Only one prompt should appear (before .quit is read), not two
        assert_eq!(output.matches("doni> ").count(), 1);
    }

    #[test]
    fn unknown_dot_command() {
        let output = run_repl(vec![".banana"]);
        assert!(output.contains("unknown command: .banana"));
    }

    #[test]
    fn empty_env() {
        let output = run_repl(vec![".env"]);
        assert!(output.contains("no variables defined"));
    }

    #[test]
    fn empty_history() {
        let output = run_repl(vec![".history"]);
        assert!(output.contains("no history"));
    }

    #[test]
    fn println_output() {
        let output = run_repl(vec!["println << \"hello world\" << endl;"]);
        assert!(output.contains("hello world"));
    }

    #[test]
    fn syntax_error_shown() {
        let output = run_repl(vec!["@@@"]);
        assert!(output.contains("error"));
    }

    #[test]
    fn wrap_use_passthrough() {
        assert_eq!(wrap_for_repl("use std::thread"), "use std::thread");
    }

    #[test]
    fn wrap_bare_statement() {
        let wrapped = wrap_for_repl("println(\"hi\")");
        assert!(wrapped.starts_with("constructor {"));
        assert!(wrapped.contains("println(\"hi\")"));
    }

    #[test]
    fn wrap_block_passthrough() {
        let input = "constructor { println(\"hi\") }";
        assert_eq!(wrap_for_repl(input), input);
    }

    #[test]
    fn incomplete_open_brace() {
        assert!(input_is_incomplete("constructor {"));
        assert!(!input_is_incomplete("constructor { }"));
    }

    #[test]
    fn incomplete_nested() {
        assert!(input_is_incomplete("constructor { if x {"));
        assert!(!input_is_incomplete("constructor { if x { } }"));
    }

    #[test]
    fn string_braces_ignored() {
        assert!(!input_is_incomplete("println(\"{\")"));
    }

    #[test]
    fn dot_clear_resets() {
        let output = run_repl(vec![".clear"]);
        assert!(output.contains("state cleared"));
    }

    #[test]
    fn history_records_input() {
        let output = run_repl(vec!["println << \"hi\" << endl;", ".history"]);
        assert!(output.contains("println << \"hi\" << endl;"));
    }

    #[test]
    fn dot_exit_alias() {
        let output = run_repl(vec![".exit"]);
        assert!(output.contains("doni v"));
    }

    #[test]
    fn dot_q_alias() {
        let output = run_repl(vec![".q"]);
        assert!(output.contains("doni v"));
    }

    #[test]
    fn eof_exits_cleanly() {
        let output = run_repl(vec![]);
        assert!(output.contains("doni v"));
    }

    #[test]
    fn empty_lines_skipped() {
        let output = run_repl(vec!["", "", "println << \"ok\" << endl;"]);
        assert!(output.contains("ok"));
    }

    #[test]
    fn multi_line_block_is_collected() {
        let output = run_repl(vec!["meta {", "    println << 7", "}"]);
        assert!(output.contains("  ... "));
        assert!(output.contains('7'));
    }

    #[test]
    fn env_lists_defined_variables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        writer.write_sample(0_i16).unwrap();
        writer.finalize().unwrap();

        let escaped = path.display().to_string().replace('\\', "\\\\");
        let decl = format!("sound a = load(\"{escaped}\")");
        let output = run_repl(vec![&decl, ".env"]);
        assert!(output.contains("  a: "), "{output}");
    }

    #[test]
    fn parse_error_is_printed() {
        let output = run_repl(vec!["sound = 1"]);
        assert!(output.contains("error"), "{output}");
    }

    #[test]
    fn expression_value_is_echoed() {
        let output = run_repl(vec!["abs(2.5)"]);
        assert!(output.contains("=> 2.5"), "{output}");
    }

    #[test]
    fn runtime_error_is_printed() {
        let output = run_repl(vec!["nosuchfn()"]);
        assert!(output.contains("error"), "{output}");
    }

    #[test]
    fn stream_io_reads_and_writes() {
        let mut io = StreamIO {
            input: io::Cursor::new(b"line\n".to_vec()),
            output: Vec::new(),
        };
        let mut buf = String::new();
        assert_eq!(io.read_line(&mut buf).unwrap(), 5);
        io.write_str("out").unwrap();
        io.flush().unwrap();
        assert_eq!(io.output, b"out");
        assert!(io.as_any().is::<StreamIO<io::Cursor<Vec<u8>>, Vec<u8>>>());
    }

    #[test]
    fn stdio_repl_can_be_created() {
        let repl = Repl::new();
        assert_eq!(repl.history, Vec::<String>::new());
    }
}
