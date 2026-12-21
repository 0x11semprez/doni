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
pub struct Session<W: Write> {
    writer: W,
    sink: SinkKind,
    last_source: String,
    command_log: Vec<crate::audio::AudioCommand>,
}

#[cfg_attr(coverage_nightly, coverage(off))]
impl<W: Write> std::fmt::Debug for Session<W> {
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

impl<W: Write> Session<W> {
    #[cfg_attr(coverage_nightly, coverage(off))]
    pub fn new(writer: W, no_audio: bool) -> Self {
        let sink = if no_audio {
            SinkKind::Vec(VecSink::default())
        } else {
            SinkKind::Playback(Box::new(PlaybackSink::from_env()))
        };
        Self {
            writer,
            sink,
            last_source: String::new(),
            command_log: Vec::new(),
        }
    }

    pub fn run(&mut self, reader: &mut impl BufRead) {
        while let Ok(Some(msg)) = protocol::read_message(reader) {
            if self.handle_message(&msg) {
                break;
            }
        }
    }

    fn handle_message(&mut self, msg: &str) -> bool {
        let Ok(request) = serde_json::from_str::<Request>(msg) else {
            let resp = Response::error(Value::Null, PARSE_ERROR, "parse error");
            let _ = protocol::write_response(&mut self.writer, &resp);
            return false;
        };

        if request.jsonrpc != "2.0" {
            let resp = Response::error(request.id, INVALID_REQUEST, "jsonrpc must be \"2.0\"");
            let _ = protocol::write_response(&mut self.writer, &resp);
            return false;
        }

        let should_exit = request.method == "doni/shutdown";
        let response = self.dispatch(&request);
        let _ = protocol::write_response(&mut self.writer, &response);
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

    fn msg(body: &str) -> String {
        format!("Content-Length: {}\r\n\r\n{}", body.len(), body)
    }

    fn run_session(input: &str) -> String {
        let mut reader = BufReader::new(input.as_bytes());
        let mut output = Vec::new();
        let mut session = Session::new(&mut output, true);
        session.run(&mut reader);
        String::from_utf8(output).unwrap()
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
                &serde_json::json!({"source": "meta { println << 42 << endl; }"})
            ),
            rpc_no_params(2, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 2);
        let result = responses[0].result.as_ref().unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(result["output"][0], "42");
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
        let mut output = Vec::new();
        let mut session = Session::new(&mut output, true);
        session.run(&mut reader);

        // Eval of load on nonexistent file will error, but session stays alive
        let raw = String::from_utf8(output).unwrap();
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
        let mut output = Vec::new();
        let mut session = Session::new(&mut output, true);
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
                &serde_json::json!({"source": "meta { println << 1 << endl; }"})
            ),
            rpc(
                2,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << 2 << endl; }"})
            ),
            rpc_no_params(3, "doni/shutdown"),
        );
        let raw = run_session(&input);
        let responses = parse_responses(&raw);
        assert_eq!(responses.len(), 3);
        assert_eq!(responses[0].result.as_ref().unwrap()["output"][0], "1");
        assert_eq!(responses[1].result.as_ref().unwrap()["output"][0], "2");
    }

    #[test]
    fn valid_then_invalid_keeps_playing() {
        let input = format!(
            "{}{}{}",
            rpc(
                1,
                "doni/eval",
                &serde_json::json!({"source": "meta { println << \"ok\" << endl; }"})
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
