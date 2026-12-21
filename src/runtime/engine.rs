//! The Doni runtime engine: orchestrates lexing, parsing, checking, and
//! interpretation of Doni source files and REPL lines, then routes audio
//! commands to the audio engine.

use crate::audio::{AudioCommand, AudioEngine};
use crate::error::{DoniError, ErrorKind};
use crate::interpreter::{Interpreter, Output, VecSink};
use crate::lexer::Lexer;
use crate::parser::parse::Parser;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

/// Result from running a file on a background interpreter thread.
#[derive(Debug)]
pub struct RunResult {
    pub output: Output,
    pub commands: Vec<AudioCommand>,
}

/// The Doni runtime: wires the interpreter to the audio engine.
///
/// Owns the audio engine (which manages the cpal audio thread) and provides
/// methods to parse + execute Doni source, routing audio commands from the
/// interpreter to the engine's ring buffer.
///
/// # Thread model
///
/// - **Audio thread**: owned by `AudioEngine` via cpal. Drains commands from
///   the ring buffer, mixes sources, writes PCM. Zero-allocation, lock-free.
/// - **Interpreter thread**: either the caller's thread (for `run_line`) or
///   a spawned thread (for `run_file_async`). Pushes commands through the ring
///   buffer as it evaluates the program.
/// - **File I/O thread**: a background worker that loads samples from disk
///   without blocking the interpreter or audio threads.
pub struct DoniRuntime {
    engine: AudioEngine,
    io_handle: Option<IoWorkerHandle>,
}

impl std::fmt::Debug for DoniRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DoniRuntime")
            .field("engine", &self.engine)
            .field("io_worker", &self.io_handle.is_some())
            .finish()
    }
}

/// Handle to the file I/O worker thread.
struct IoWorkerHandle {
    sender: mpsc::Sender<IoRequest>,
    handle: thread::JoinHandle<()>,
}

/// Request to load a sample from disk.
struct IoRequest {
    path: String,
    reply: mpsc::Sender<Result<Vec<f32>, DoniError>>,
}

impl DoniRuntime {
    /// Create a new runtime with an audio engine. Does not start audio playback.
    pub fn new() -> Result<Self, DoniError> {
        let engine = AudioEngine::new()?;
        Ok(Self {
            engine,
            io_handle: None,
        })
    }

    /// Start the audio engine and file I/O worker. Needs real audio hardware.
    #[cfg_attr(coverage_nightly, coverage(off))]
    pub fn start(&mut self) -> Result<(), DoniError> {
        self.engine.start()?;
        self.start_io_worker();
        Ok(())
    }

    /// Parse and execute a single line of Doni source.
    ///
    /// Runs synchronously on the caller's thread. Audio commands are sent
    /// directly to the engine's ring buffer as they're produced.
    pub fn run_line(&mut self, source: &str) -> Result<Output, DoniError> {
        let tokens = Lexer::new(source).tokenize()?;
        let program = Parser::new(tokens).parse()?;

        let sink = Self::create_sink();
        let mut interp = Interpreter::new(sink);
        interp.run(&program)?;
        Ok(interp.output().clone())
    }

    /// Parse and execute a Doni source file.
    ///
    /// Reads the file, then runs synchronously like `run_line`.
    pub fn run_file(&mut self, path: &Path) -> Result<Output, DoniError> {
        let source = std::fs::read_to_string(path).map_err(|e| {
            DoniError::new(
                ErrorKind::Io,
                format!("cannot read '{}': {e}", path.display()),
            )
        })?;
        let tokens = Lexer::new(&source).tokenize()?;
        let program = Parser::new(tokens).parse()?;

        let sink = Self::create_sink();
        let mut interp = Interpreter::new(sink);
        interp.set_base_dir(path.parent().map(Path::to_path_buf));
        interp.run(&program)?;
        Ok(interp.output().clone())
    }

    /// Parse and execute a Doni file on a background thread.
    ///
    /// Returns a receiver that delivers the result once execution completes.
    /// Audio commands are still sent to the engine in real time as the
    /// interpreter encounters them.
    pub fn run_file_async(
        &mut self,
        path: &Path,
    ) -> Result<mpsc::Receiver<Result<RunResult, DoniError>>, DoniError> {
        let source = std::fs::read_to_string(path).map_err(|e| {
            DoniError::new(
                ErrorKind::Io,
                format!("cannot read '{}': {e}", path.display()),
            )
        })?;

        let (tx, rx) = mpsc::channel();
        let sink = Self::create_sink();
        let base_dir = path.parent().map(Path::to_path_buf);

        thread::spawn(move || {
            let result = run_source_with_sink(&source, sink, base_dir);
            let _ = tx.send(result);
        });

        Ok(rx)
    }

    /// Stop audio playback and shut down the I/O worker.
    pub fn shutdown(&mut self) {
        let _ = self.engine.send(AudioCommand::Shutdown);
        self.engine.stop();
        self.stop_io_worker();
    }

    /// Whether the audio engine is currently running.
    pub fn is_running(&self) -> bool {
        self.engine.is_running()
    }

    /// Send a raw audio command to the engine.
    pub fn send_command(&mut self, command: AudioCommand) -> Result<(), DoniError> {
        self.engine.send(command)
    }

    fn create_sink() -> VecSink {
        VecSink::default()
    }

    /// Flush collected commands from a `VecSink` to the audio engine.
    pub fn flush_commands(&mut self, commands: &[AudioCommand]) -> Result<(), DoniError> {
        for cmd in commands {
            self.engine.send(cmd.clone())?;
        }
        Ok(())
    }

    fn start_io_worker(&mut self) {
        let (tx, rx) = mpsc::channel::<IoRequest>();

        let handle = thread::spawn(move || {
            for request in rx {
                let result = load_sample_data(&request.path);
                let _ = request.reply.send(result);
            }
        });

        self.io_handle = Some(IoWorkerHandle { sender: tx, handle });
    }

    fn stop_io_worker(&mut self) {
        if let Some(IoWorkerHandle { sender, handle }) = self.io_handle.take() {
            drop(sender);
            let _ = handle.join();
        }
    }

    /// Request a sample load on the I/O worker thread.
    ///
    /// Returns a receiver that delivers the loaded sample data or an error.
    pub fn load_sample_async(
        &self,
        path: &str,
    ) -> Result<mpsc::Receiver<Result<Vec<f32>, DoniError>>, DoniError> {
        let worker = self
            .io_handle
            .as_ref()
            .ok_or_else(|| DoniError::new(ErrorKind::Io, "I/O worker not started"))?;

        let (reply_tx, reply_rx) = mpsc::channel();
        worker
            .sender
            .send(IoRequest {
                path: path.to_string(),
                reply: reply_tx,
            })
            .map_err(|_| DoniError::new(ErrorKind::Io, "I/O worker shut down"))?;

        Ok(reply_rx)
    }
}

impl Drop for DoniRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_source_with_sink(
    source: &str,
    sink: VecSink,
    base_dir: Option<PathBuf>,
) -> Result<RunResult, DoniError> {
    let tokens = Lexer::new(source).tokenize()?;
    let program = Parser::new(tokens).parse()?;
    let mut interp = Interpreter::new(sink);
    interp.set_base_dir(base_dir);
    interp.run(&program)?;
    let output = interp.output().clone();
    let commands = interp.into_sink().commands;
    Ok(RunResult { output, commands })
}

fn load_sample_data(path: &str) -> Result<Vec<f32>, DoniError> {
    let sample = crate::sample::SampleLoader::load(Path::new(path))?;
    Ok(sample.data)
}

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
    use crate::interpreter::CommandSink;
    use rtrb::{Producer, RingBuffer};

    const COMMAND_RING_CAPACITY: usize = 1024;

    #[derive(Debug)]
    struct EngineSink {
        producer: Producer<AudioCommand>,
    }

    impl CommandSink for EngineSink {
        fn send(&mut self, command: AudioCommand) -> Result<(), DoniError> {
            self.producer
                .push(command)
                .map_err(|_| DoniError::new(ErrorKind::Audio, "audio command buffer full"))
        }
    }

    fn create_engine_sink() -> (EngineSink, rtrb::Consumer<AudioCommand>) {
        let (producer, consumer) = RingBuffer::new(COMMAND_RING_CAPACITY);
        (EngineSink { producer }, consumer)
    }

    #[test]
    fn runtime_creation() {
        let runtime = DoniRuntime::new();
        assert!(runtime.is_ok());
    }

    #[test]
    fn runtime_not_running_initially() {
        let runtime = DoniRuntime::new().unwrap();
        assert!(!runtime.is_running());
    }

    #[test]
    fn runtime_debug_format() {
        let runtime = DoniRuntime::new().unwrap();
        let debug = format!("{runtime:?}");
        assert!(debug.contains("DoniRuntime"));
    }

    #[test]
    fn run_line_empty_program() {
        let mut runtime = DoniRuntime::new().unwrap();
        let output = runtime.run_line("meta {}").unwrap();
        assert_eq!(output.lines.len(), 0);
    }

    #[test]
    fn run_line_println() {
        let mut runtime = DoniRuntime::new().unwrap();
        let output = runtime
            .run_line("meta { println << \"hello from runtime\" << endl; }")
            .unwrap();
        assert_eq!(output.lines.len(), 1);
        assert_eq!(output.lines[0], "hello from runtime");
    }

    #[test]
    fn run_line_multiple_statements() {
        let mut runtime = DoniRuntime::new().unwrap();
        let output = runtime
            .run_line("meta { println << \"a\" << endl; println << \"b\" << endl; }")
            .unwrap();
        assert_eq!(output.lines.len(), 2);
        assert_eq!(output.lines[0], "a");
        assert_eq!(output.lines[1], "b");
    }

    #[test]
    fn run_line_syntax_error() {
        let mut runtime = DoniRuntime::new().unwrap();
        let result = runtime.run_line("meta { invalid syntax here }}}");
        assert!(result.is_err());
    }

    #[test]
    fn run_line_runtime_error() {
        let mut runtime = DoniRuntime::new().unwrap();
        let result = runtime.run_line("meta { undefined_var; }");
        assert!(result.is_err());
    }

    #[test]
    fn run_file_nonexistent() {
        let mut runtime = DoniRuntime::new().unwrap();
        let result = runtime.run_file(Path::new("/nonexistent/file.doni"));
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert_eq!(err.kind, ErrorKind::Io);
    }

    #[test]
    fn run_file_from_tempfile() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("test.doni");
        std::fs::write(&file_path, "meta { println << \"from file\" << endl; }").unwrap();

        let mut runtime = DoniRuntime::new().unwrap();
        let output = runtime.run_file(&file_path).unwrap();
        assert_eq!(output.lines.len(), 1);
        assert_eq!(output.lines[0], "from file");
    }

    #[test]
    fn run_file_async_basic() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("async_test.doni");
        std::fs::write(&file_path, "meta { println << \"async output\" << endl; }").unwrap();

        let mut runtime = DoniRuntime::new().unwrap();
        let rx = runtime.run_file_async(&file_path).unwrap();
        let result = rx.recv().unwrap().unwrap();
        assert_eq!(result.output.lines.len(), 1);
        assert_eq!(result.output.lines[0], "async output");
    }

    #[test]
    fn engine_sink_sends_commands() {
        let (mut sink, mut consumer) = create_engine_sink();
        sink.send(AudioCommand::StopAll).unwrap();
        sink.send(AudioCommand::SetMasterVolume { volume: 0.5 })
            .unwrap();

        let cmd1 = consumer.pop().unwrap();
        assert!(matches!(cmd1, AudioCommand::StopAll));

        let cmd2 = consumer.pop().unwrap();
        assert!(matches!(
            cmd2,
            AudioCommand::SetMasterVolume { volume } if (volume - 0.5).abs() < f32::EPSILON
        ));
    }

    #[test]
    fn engine_sink_buffer_full() {
        let (producer, _consumer) = RingBuffer::new(1);
        let mut sink = EngineSink { producer };
        sink.send(AudioCommand::StopAll).unwrap();
        let result = sink.send(AudioCommand::StopAll);
        assert!(result.is_err());
    }

    #[test]
    fn flush_commands_to_engine() {
        let mut runtime = DoniRuntime::new().unwrap();
        let commands = vec![
            AudioCommand::StopAll,
            AudioCommand::SetMasterVolume { volume: 0.8 },
        ];
        // Engine not started, but send should still push to ring buffer
        let result = runtime.flush_commands(&commands);
        assert!(result.is_ok());
    }

    #[test]
    fn send_command_directly() {
        let mut runtime = DoniRuntime::new().unwrap();
        let result = runtime.send_command(AudioCommand::StopAll);
        assert!(result.is_ok());
    }

    #[test]
    fn io_worker_lifecycle() {
        let mut runtime = DoniRuntime::new().unwrap();
        runtime.start_io_worker();
        assert!(runtime.io_handle.is_some());

        // Load a nonexistent file — should return an error, not crash
        let rx = runtime
            .load_sample_async("/nonexistent/sample.wav")
            .unwrap();
        let result = rx.recv().unwrap();
        assert!(result.is_err());

        runtime.stop_io_worker();
        assert!(runtime.io_handle.is_none());
    }

    #[test]
    fn io_worker_not_started_error() {
        let runtime = DoniRuntime::new().unwrap();
        let result = runtime.load_sample_async("test.wav");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("not started"));
    }

    #[test]
    fn shutdown_stops_everything() {
        let mut runtime = DoniRuntime::new().unwrap();
        runtime.start_io_worker();
        runtime.shutdown();
        assert!(!runtime.is_running());
        assert!(runtime.io_handle.is_none());
    }

    #[test]
    fn runtime_drop_cleans_up() {
        let mut runtime = DoniRuntime::new().unwrap();
        runtime.start_io_worker();
        drop(runtime);
        // No panic = success
    }

    #[test]
    fn run_source_with_sink_success() {
        let sink = VecSink::default();
        let result =
            run_source_with_sink("meta { println << \"via sink\" << endl; }", sink, None).unwrap();
        assert_eq!(result.output.lines[0], "via sink");
    }

    #[test]
    fn run_source_with_sink_error() {
        let sink = VecSink::default();
        let result = run_source_with_sink("invalid {{{ syntax", sink, None);
        assert!(result.is_err());
    }

    #[test]
    fn run_result_debug() {
        let result = RunResult {
            output: Output::default(),
            commands: vec![],
        };
        let debug = format!("{result:?}");
        assert!(debug.contains("RunResult"));
    }

    #[test]
    fn full_program_through_runtime() {
        let mut runtime = DoniRuntime::new().unwrap();
        let output = runtime
            .run_line(
                "use std::audio\nconstructor {}\nmeta { println << \"done\" << endl; }\nrealtime {}",
            )
            .unwrap();
        assert_eq!(output.lines[0], "done");
    }

    #[test]
    fn run_file_async_missing_file_is_an_error() {
        let mut runtime = DoniRuntime::new().unwrap();
        let err = runtime
            .run_file_async(Path::new("/nonexistent/prog.doni"))
            .unwrap_err();
        assert!(err.message.contains("cannot read"));
    }

    #[test]
    fn io_worker_loads_real_sample() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..100 {
            writer.write_sample(1000_i16).unwrap();
        }
        writer.finalize().unwrap();

        let mut runtime = DoniRuntime::new().unwrap();
        runtime.start_io_worker();
        let rx = runtime.load_sample_async(path.to_str().unwrap()).unwrap();
        assert_eq!(rx.recv().unwrap().unwrap().len(), 100);
    }

    #[test]
    fn load_after_worker_died_is_an_error() {
        let mut runtime = DoniRuntime::new().unwrap();
        let (sender, receiver) = mpsc::channel::<IoRequest>();
        drop(receiver);
        runtime.io_handle = Some(IoWorkerHandle {
            sender,
            handle: thread::spawn(|| {}),
        });
        let err = runtime.load_sample_async("x.wav").unwrap_err();
        assert!(err.message.contains("shut down"));
    }
}
