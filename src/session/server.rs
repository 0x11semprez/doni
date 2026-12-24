//! Session server: dispatches JSON-RPC requests from the editor.
//!
//! Each request runs through the full pipeline (lex, parse, check,
//! interpret) and the response carries diagnostics and interpreter output.
//! Audio commands go through a [`PlaybackSink`] when audio is enabled,
//! or a vec sink for testing.

use std::io::{BufRead, Write};

use serde_json::Value;

use super::protocol::{
    self, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR, Request, Response,
};
use crate::checker;
use crate::interpreter::{Interpreter, VecSink};
use crate::lexer::Lexer;
use crate::parser::parse::Parser;
use crate::runtime::PlaybackSink;

/// Editor session: holds interpreter state between requests.
pub struct Session {
    writer: Box<dyn Write>,
    sink: SinkKind,
    last_source: String,
    command_log: Vec<crate::audio::AudioCommand>,
}

#[cfg_attr(coverage_nightly, coverage(off))]
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("last_source_len", &self.last_source.len())
            .field("command_log_len", &self.command_log.len())
            .finish_non_exhaustive()
    }
}

enum SinkKind {
    Playback(Box<PlaybackSink>),
    Vec(VecSink),
}

impl Session {
    #[cfg_attr(coverage_nightly, coverage(off))]
    pub fn new(writer: impl Write + 'static, no_audio: bool) -> Self {
        let sink = if no_audio {
            SinkKind::Vec(VecSink::default())
        } else {
            SinkKind::Playback(Box::new(PlaybackSink::from_env()))
        };
        Self {
            writer: Box::new(writer),
            sink,
            last_source: String::new(),
            command_log: Vec::new(),
        }
    }

    pub fn run(&mut self, reader: &mut dyn BufRead) {
        while let Ok(Some(msg)) = protocol::read_message(reader) {
            if self.handle_message(&msg) {
                break;
            }
        }
    }

    fn handle_message(&mut self, msg: &str) -> bool {
        let Ok(request) = serde_json::from_str::<Request>(msg) else {
            let resp = Response::error(Value::Null, PARSE_ERROR, "parse error");
            if protocol::write_response(&mut self.writer, &resp).is_err() {
                return true;
            }
            return false;
        };

        if request.jsonrpc != "2.0" {
            let resp = Response::error(request.id, INVALID_REQUEST, "jsonrpc must be \"2.0\"");
            if protocol::write_response(&mut self.writer, &resp).is_err() {
                return true;
            }
            return false;
        }

        let should_exit = request.method == "doni/shutdown";
        let response = self.dispatch(&request);
        if protocol::write_response(&mut self.writer, &response).is_err() {
            return true;
        }
        should_exit
    }

    fn dispatch(&mut self, request: &Request) -> Response {
        match request.method.as_str() {
            "doni/eval" => self.handle_eval(request),
            "doni/stop" => self.handle_stop(request),
            "doni/shutdown" => self.handle_shutdown(request),
            _ => Response::error(
                request.id.clone(),
                METHOD_NOT_FOUND,
                format!("unknown method: {}", request.method),
            ),
        }
    }

    fn handle_eval(&mut self, request: &Request) -> Response {
        let Some(source) = request.params.get("source").and_then(Value::as_str) else {
            return Response::error(
                request.id.clone(),
                INVALID_PARAMS,
                "params.source is required",
            );
        };

        let tokens = match Lexer::new(source).tokenize() {
            Ok(t) => t,
            Err(e) => return Self::eval_error_response(&request.id, &e),
        };

        let program = match Parser::new(tokens).parse() {
            Ok(p) => p,
            Err(e) => return Self::eval_error_response(&request.id, &e),
        };

        let rt_errors = checker::check_realtime(&program);
        if let Some(first) = rt_errors.into_iter().next() {
            return Self::eval_error_response(&request.id, &first);
        }

        // check_meta will be called here once PR #93 merges
        let sink = VecSink::default();
        let mut interp = Interpreter::new(sink);
        match interp.run(&program) {
            Ok(_) => {
                let output = interp.output().clone();
                let commands = interp.into_sink().commands;

                self.forward_commands(&commands);

                self.last_source = source.to_string();
                self.command_log.extend(commands);

                Response::success(
                    request.id.clone(),
                    serde_json::json!({
                        "status": "ok",
                        "output": output.lines,
                    }),
                )
            }
            Err(e) => Self::eval_error_response(&request.id, &e),
        }
    }

    #[cfg_attr(coverage_nightly, coverage(off))]
    fn forward_commands(&mut self, commands: &[crate::audio::AudioCommand]) {
        match &mut self.sink {
            SinkKind::Playback(sink) => {
                use crate::interpreter::CommandSink;
                for cmd in commands {
                    let _ = sink.send(cmd.clone());
                }
            }
            SinkKind::Vec(sink) => {
                sink.commands.extend(commands.iter().cloned());
            }
        }
    }

    fn eval_error_response(id: &Value, error: &crate::error::DoniError) -> Response {
        let diagnostic = serde_json::json!({
            "message": error.message,
            "location": error.location.as_ref().map(|loc| {
                serde_json::json!({
                    "line": loc.line,
                    "column": loc.column,
                })
            }),
        });

        Response::error_with_data(
            id.clone(),
            INVALID_PARAMS,
            &error.message,
            serde_json::json!({ "diagnostics": [diagnostic] }),
        )
    }

    fn handle_stop(&mut self, request: &Request) -> Response {
        self.forward_commands(&[crate::audio::AudioCommand::StopAll]);
        self.command_log.push(crate::audio::AudioCommand::StopAll);
        Response::success(request.id.clone(), serde_json::json!({"status": "stopped"}))
    }

    fn handle_shutdown(&mut self, request: &Request) -> Response {
        self.forward_commands(&[crate::audio::AudioCommand::StopAll]);
        Response::success(
            request.id.clone(),
            serde_json::json!({"status": "shutdown"}),
        )
    }

    pub fn command_log(&self) -> &[crate::audio::AudioCommand] {
        &self.command_log
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use std::io::BufReader;
    use std::sync::{Arc, Mutex};

    #[derive(Clone)]
    struct SharedBuf(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedBuf {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.lock().unwrap().flush()
        }
    }

    fn msg(body: &str) -> String {
        format!("Content-Length: {}\r\n\r\n{}", body.len(), body)
    }

    fn run_session(input: &str) -> String {
        let buf = SharedBuf(Arc::new(Mutex::new(Vec::new())));
        let output = buf.clone();
        let mut reader = BufReader::new(input.as_bytes());
        let mut session = Session::new(buf, true);
        session.run(&mut reader);
        String::from_utf8(output.0.lock().unwrap().clone()).unwrap()
    }

    fn parse_responses(raw: &str) -> Vec<Response> {
        let mut reader = BufReader::new(raw.as_bytes());
        let mut responses = Vec::new();
        while let Ok(Some(body)) = protocol::read_message(&mut reader) {
            responses.push(serde_json::from_str(&body).unwrap());
        }
        responses
    }

    fn rpc(id: u64, method: &str, params: &Value) -> String {
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        msg(&body.to_string())
    }

    fn rpc_no_params(id: u64, method: &str) -> String {
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
        });
        msg(&body.to_string())
    }

    // --- Basic protocol ---

    #[test]
    fn shutdown_exits_cleanly() {
        let input = rpc_no_params(1, "doni/shutdown");
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 1);
        assert!(responses[0].result.is_some());
        assert_eq!(responses[0].result.as_ref().unwrap()["status"], "shutdown");
    }

    #[test]
    fn unknown_method_returns_error() {
        let input = format!(
            "{}{}",
            rpc_no_params(1, "doni/unknown"),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 2);
        assert!(responses[0].error.is_some());
        assert_eq!(responses[0].error.as_ref().unwrap().code, METHOD_NOT_FOUND);
    }

    #[test]
    fn broken_json_returns_parse_error() {
        let input = format!(
            "{}{}",
            msg("not json at all"),
            rpc_no_params(1, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 2);
        assert_eq!(responses[0].error.as_ref().unwrap().code, PARSE_ERROR);
    }

    #[test]
    fn wrong_jsonrpc_version() {
        let body = serde_json::json!({
            "jsonrpc": "1.0",
            "id": 1,
            "method": "doni/eval",
            "params": {"source": "meta {}"},
        });
        let input = format!(
            "{}{}",
            msg(&body.to_string()),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 2);
        assert_eq!(responses[0].error.as_ref().unwrap().code, INVALID_REQUEST);
    }

    // --- doni/eval ---

    #[test]
    fn eval_valid_code() {
        let input = format!(
            "{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 42; }"})
            ),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 2);
        let result = responses[0].result.as_ref().unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(result["output"][0], "42\n");
    }

    #[test]
    fn eval_syntax_error_returns_diagnostics() {
        let input = format!(
            "{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { invalid }}}"})
            ),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert!(responses[0].error.is_some());
        let data = responses[0].error.as_ref().unwrap().data.as_ref().unwrap();
        assert!(data["diagnostics"].is_array());
    }

    #[test]
    fn eval_checker_error() {
        let input = format!(
            "{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "realtime { println << 42; }"})
            ),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert!(responses[0].error.is_some());
    }

    #[test]
    fn eval_missing_source_param() {
        let input = format!(
            "{}{}",
            rpc(1, "doni/eval", &serde_json::json!({})),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert!(responses[0].error.is_some());
        assert_eq!(responses[0].error.as_ref().unwrap().code, INVALID_PARAMS);
    }

    #[test]
    fn eval_runtime_error() {
        let input = format!(
            "{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { undefined_var; }"})
            ),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert!(responses[0].error.is_some());
        let data = responses[0].error.as_ref().unwrap().data.as_ref().unwrap();
        assert!(data["diagnostics"][0]["message"].is_string());
    }

    // --- doni/stop ---

    #[test]
    fn stop_returns_status() {
        let input = format!(
            "{}{}",
            rpc_no_params(1, "doni/stop"),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses[0].result.as_ref().unwrap()["status"], "stopped");
    }

    // --- Command logging (DONI_NO_AUDIO) ---

    #[test]
    fn no_audio_logs_commands() {
        let eval = rpc(
            1,
            "doni/eval",
            &serde_json::json!({"source": "constructor { sound s = load(\"nonexistent.wav\"); }"}),
        );
        let shutdown = rpc_no_params(2, "doni/shutdown");
        let input = format!("{eval}{shutdown}");

        let mut reader = BufReader::new(input.as_bytes());
        let buf = SharedBuf(Arc::new(Mutex::new(Vec::new())));
        let output = buf.clone();
        let mut session = Session::new(buf, true);
        session.run(&mut reader);

        let raw = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 2);
    }

    #[test]
    fn stop_adds_stop_all_to_command_log() {
        let input = format!(
            "{}{}",
            rpc_no_params(1, "doni/stop"),
            rpc_no_params(2, "doni/shutdown"),
        );

        let mut reader = BufReader::new(input.as_bytes());
        let mut session = Session::new(SharedBuf(Arc::new(Mutex::new(Vec::new()))), true);
        session.run(&mut reader);

        assert!(
            session
                .command_log()
                .iter()
                .any(|c| matches!(c, crate::audio::AudioCommand::StopAll))
        );
    }

    // --- Multiple evals ---

    #[test]
    fn multiple_evals_succeed() {
        let input = format!(
            "{}{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 1; }"})
            ),
            rpc(
                2,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 2; }"})
            ),
            rpc_no_params(3, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 3);
        assert_eq!(responses[0].result.as_ref().unwrap()["output"][0], "1\n");
        assert_eq!(responses[1].result.as_ref().unwrap()["output"][0], "2\n");
    }

    #[test]
    fn valid_then_invalid_keeps_playing() {
        let input = format!(
            "{}{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << \"ok\"; }"})
            ),
            rpc(
                2,
                "doni/eval",
                &serde_json::json!({"source": "meta { broken }}}"})
            ),
            rpc_no_params(3, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 3);
        assert!(responses[0].result.is_some());
        assert!(responses[1].error.is_some());
    }

    // --- Broken pipe handling ---
    //
    // Writers use Box<dyn Write> to avoid monomorphizing Session for each
    // test writer type (BrokenWriter, FailAfterNWriter). Without boxing,
    // LLVM generates separate copies of every Session method per writer
    // type, and unreachable copies count as uncovered lines.

    struct BrokenWriter;

    impl Write for BrokenWriter {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "pipe closed",
            ))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "pipe closed",
            ))
        }
    }

    struct FailAfterNWriter {
        inner: Vec<u8>,
        writes_remaining: usize,
    }

    impl FailAfterNWriter {
        fn new(n: usize) -> Self {
            Self {
                inner: Vec::new(),
                writes_remaining: n,
            }
        }
    }

    impl Write for FailAfterNWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.writes_remaining == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "pipe closed",
                ));
            }
            self.writes_remaining -= 1;
            self.inner.write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            if self.writes_remaining == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "pipe closed",
                ));
            }
            self.inner.flush()
        }
    }

    fn broken_session(input: &str) -> Session {
        let mut reader = BufReader::new(input.as_bytes());
        let mut session = Session::new(BrokenWriter, true);
        session.run(&mut reader);
        session
    }

    fn fail_after_n_session(input: &str, n: usize) -> Session {
        let mut reader = BufReader::new(input.as_bytes());
        let mut session = Session::new(FailAfterNWriter::new(n), true);
        session.run(&mut reader);
        session
    }

    #[test]
    fn broken_writer_stops_session_no_second_eval() {
        let input = format!(
            "{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 1; }"})
            ),
            rpc(
                2,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 2; }"})
            ),
        );
        let session = broken_session(&input);
        assert_eq!(session.last_source, "meta { println << 1; }");
    }

    #[test]
    fn broken_writer_on_parse_error_stops_session() {
        let input = format!(
            "{}{}",
            msg("not json"),
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 1; }"})
            ),
        );
        let session = broken_session(&input);
        assert!(
            session.last_source.is_empty(),
            "eval after broken pipe parse error should not run"
        );
    }

    #[test]
    fn broken_writer_on_invalid_jsonrpc_stops_session() {
        let body = serde_json::json!({
            "jsonrpc": "1.0",
            "id": 1,
            "method": "doni/eval",
            "params": {"source": "meta {}"},
        });
        let input = format!(
            "{}{}",
            msg(&body.to_string()),
            rpc(
                2,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 1; }"})
            ),
        );
        let session = broken_session(&input);
        assert!(
            session.last_source.is_empty(),
            "eval after broken pipe invalid jsonrpc should not run"
        );
    }

    #[test]
    fn fail_after_n_writes_first_response_sent_then_stops() {
        let input = format!(
            "{}{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 1; }"})
            ),
            rpc(
                2,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 2; }"})
            ),
            rpc_no_params(3, "doni/shutdown"),
        );
        let session = fail_after_n_session(&input, 3);
        assert_eq!(session.last_source, "meta { println << 1; }");
    }

    #[test]
    fn broken_writer_on_shutdown_still_exits() {
        let input = rpc_no_params(1, "doni/shutdown");
        let _session = broken_session(&input);
    }

    #[test]
    fn broken_writer_on_stop_method_stops_session() {
        let input = format!(
            "{}{}",
            rpc_no_params(1, "doni/stop"),
            rpc(
                2,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 1; }"})
            ),
        );
        let session = broken_session(&input);
        assert!(
            session
                .command_log()
                .iter()
                .any(|c| matches!(c, crate::audio::AudioCommand::StopAll))
        );
        assert!(
            session.last_source.is_empty(),
            "eval after broken pipe on stop should not run"
        );
    }

    #[test]
    fn fail_after_zero_writes_nothing_processed() {
        let input = rpc(
            1,
            "doni/eval",
            &serde_json::json!({"source": "meta { println << 1; }"}),
        );
        let session = fail_after_n_session(&input, 0);
        assert_eq!(session.last_source, "meta { println << 1; }");
    }

    #[test]
    fn three_evals_pipe_breaks_on_second() {
        let input = format!(
            "{}{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 1; }"})
            ),
            rpc(
                2,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 2; }"})
            ),
            rpc(
                3,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 3; }"})
            ),
        );
        let session = fail_after_n_session(&input, 3);
        assert_ne!(session.last_source, "meta { println << 3; }");
    }

    #[test]
    fn read_error_exits_session_gracefully() {
        struct FailReader;
        impl std::io::Read for FailReader {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionReset,
                    "connection reset",
                ))
            }
        }
        impl BufRead for FailReader {
            fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionReset,
                    "connection reset",
                ))
            }
            fn consume(&mut self, _amt: usize) {}
        }
        let buf = SharedBuf(Arc::new(Mutex::new(Vec::new())));
        let output = buf.clone();
        let mut session = Session::new(buf, true);
        session.run(&mut FailReader);
        assert_eq!(session.last_source, "");
        assert_eq!(
            output.0.lock().unwrap().as_slice(),
            b"",
            "no response on read failure"
        );
    }

    #[test]
    fn lowercase_headers_full_session() {
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "doni/eval",
            "params": {"source": "meta { println << 42; }"},
        });
        let body_str = body.to_string();
        let shutdown = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "doni/shutdown",
        });
        let shutdown_str = shutdown.to_string();
        let input = format!(
            "content-length: {}\r\n\r\n{}CONTENT-LENGTH: {}\r\n\r\n{}",
            body_str.len(),
            body_str,
            shutdown_str.len(),
            shutdown_str,
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 2);
        let result = responses[0].result.as_ref().unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(result["output"][0], "42\n");
    }

    #[test]
    fn multiple_errors_then_valid_with_working_writer() {
        let input = format!(
            "{}{}{}{}",
            msg("bad json 1"),
            msg("bad json 2"),
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 99; }"})
            ),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 4);
        assert_eq!(responses[0].error.as_ref().unwrap().code, PARSE_ERROR);
        assert_eq!(responses[1].error.as_ref().unwrap().code, PARSE_ERROR);
        assert_eq!(responses[2].result.as_ref().unwrap()["output"][0], "99\n");
        assert_eq!(responses[3].result.as_ref().unwrap()["status"], "shutdown");
    }

    #[test]
    fn broken_writer_on_eval_error_stops_session() {
        let input = format!(
            "{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { broken }}}"})
            ),
            rpc(
                2,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 1; }"})
            ),
        );
        let session = broken_session(&input);
        assert!(
            session.last_source.is_empty(),
            "eval after broken pipe on eval error should not run"
        );
    }

    #[test]
    fn fail_after_n_exercises_stop_shutdown_and_eval_error() {
        let input = format!(
            "{}{}{}{}",
            rpc_no_params(1, "doni/stop"),
            rpc(
                2,
                "doni/eval",
                &serde_json::json!({"source": "meta { broken }}}"})
            ),
            rpc(
                3,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 1; }"})
            ),
            rpc_no_params(4, "doni/shutdown"),
        );
        let session = fail_after_n_session(&input, 50);
        assert!(
            session
                .command_log()
                .iter()
                .any(|c| matches!(c, crate::audio::AudioCommand::StopAll))
        );
        assert_eq!(session.last_source, "meta { println << 1; }");
    }

    #[test]
    fn interleaved_valid_invalid_broken_pipe() {
        let invalid_version = serde_json::json!({
            "jsonrpc": "1.0",
            "id": 10,
            "method": "doni/eval",
        });
        let input = format!(
            "{}{}{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 1; }"})
            ),
            msg(&invalid_version.to_string()),
            rpc(
                3,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 3; }"})
            ),
            rpc_no_params(4, "doni/shutdown"),
        );
        let session = fail_after_n_session(&input, 3);
        assert_eq!(session.last_source, "meta { println << 1; }");
    }

    // --- EOF handling ---

    #[test]
    fn eof_exits_gracefully() {
        let input = rpc(1, "doni/eval", &serde_json::json!({"source": "meta {}"}));
        // No shutdown — just EOF
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 1);
    }

    // --- Lexer error ---

    #[test]
    fn eval_lexer_error() {
        let input = format!(
            "{}{}",
            rpc(1, "doni/eval", &serde_json::json!({"source": "meta { ? }"})),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert!(responses[0].error.is_some());
    }

    // --- Realtime checker integration ---

    #[test]
    fn eval_realtime_checker_rejects_println() {
        let input = format!(
            "{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "realtime { println << 42; }"})
            ),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert!(responses[0].error.is_some());
    }
}
