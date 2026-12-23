#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use assert_cmd::Command;
use predicates::prelude::*;
use std::io::Write;

fn doni() -> Command {
    Command::cargo_bin("doni").unwrap()
}

// --- Version and help ---

#[test]
fn binary_prints_version() {
    doni()
        .assert()
        .success()
        .stdout(predicate::str::contains("doni v0.1.0"));
}

#[test]
fn version_flag_long() {
    doni()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains("doni v0.1.0"));
}

#[test]
fn version_flag_short() {
    doni()
        .arg("-V")
        .assert()
        .success()
        .stdout(predicate::str::contains("doni v0.1.0"));
}

#[test]
fn help_flag_long() {
    doni()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("Usage:"))
        .stdout(predicate::str::contains("--help"));
}

#[test]
fn help_flag_short() {
    doni()
        .arg("-h")
        .assert()
        .success()
        .stdout(predicate::str::contains("Usage:"));
}

#[test]
fn unknown_flag_fails() {
    doni()
        .arg("--bogus")
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown option"));
}

#[test]
fn repl_runs_commands_and_code() {
    doni()
        .env("DONI_NO_AUDIO", "1")
        .write_stdin(".help\nmeta {\n  println << \"hi\";\n}\n.quit\n")
        .assert()
        .success()
        .stdout(predicate::str::contains("interactive shell"))
        .stdout(predicate::str::contains(".history"))
        .stdout(predicate::str::contains("hi"));
}

#[cfg(unix)]
#[test]
fn repl_reports_output_error() {
    // A pipe with no reader makes the first write fail with EPIPE.
    let (reader, stdout) = std::io::pipe().unwrap();
    drop(reader);
    let out = std::process::Command::new(assert_cmd::cargo::cargo_bin("doni"))
        .env("DONI_NO_AUDIO", "1")
        .stdin(std::process::Stdio::null())
        .stdout(stdout)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("error:"));
}

// --- File execution ---

#[test]
fn missing_file_fails() {
    doni()
        .arg("nonexistent.doni")
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot read"));
}

#[test]
fn run_valid_fixture() {
    doni()
        .arg("tests/fixtures/valid.doni")
        .assert()
        .success()
        .stdout(predicate::str::contains("doni works"));
}

#[test]
fn run_full_demo_fixture() {
    doni()
        .arg("tests/fixtures/full_demo.doni")
        .assert()
        .success()
        .stdout(predicate::str::contains("bpm: 120"))
        .stdout(predicate::str::contains("gain: 0.8"))
        .stdout(predicate::str::contains("analysis complete"));
}

#[test]
fn run_multi_block_fixture() {
    doni()
        .arg("tests/fixtures/multi_block.doni")
        .assert()
        .success()
        .stdout(predicate::str::contains("init: 42"))
        .stdout(predicate::str::contains("meta block"));
}

#[test]
fn run_hello_example() {
    doni()
        .arg("examples/hello.doni")
        .assert()
        .success()
        .stdout(predicate::str::contains("doni session"))
        .stdout(predicate::str::contains("bpm: 128"))
        .stdout(predicate::str::contains("ready to mix"));
}

#[test]
fn run_file_println() {
    let mut tmp = tempfile::NamedTempFile::new().unwrap();
    writeln!(tmp, "constructor {{ println << \"from file\"; }}").unwrap();
    let path = tmp.path().to_str().unwrap();

    doni()
        .arg(path)
        .assert()
        .success()
        .stdout(predicate::str::contains("from file"));
}

#[test]
fn run_file_multiple_outputs() {
    let mut tmp = tempfile::NamedTempFile::new().unwrap();
    writeln!(
        tmp,
        "constructor {{ println << \"line1\"; println << \"line2\"; }}"
    )
    .unwrap();
    let path = tmp.path().to_str().unwrap();

    doni()
        .arg(path)
        .assert()
        .success()
        .stdout(predicate::str::contains("line1"))
        .stdout(predicate::str::contains("line2"));
}

#[test]
fn run_file_with_variables() {
    let mut tmp = tempfile::NamedTempFile::new().unwrap();
    writeln!(
        tmp,
        "constructor {{ vector<double> x = 99; println << \"val: \" << x; }}"
    )
    .unwrap();
    let path = tmp.path().to_str().unwrap();

    doni()
        .arg(path)
        .assert()
        .success()
        .stdout(predicate::str::contains("val: 99"));
}

// --- Inline eval ---

#[test]
fn eval_simple_println() {
    doni()
        .args(["-e", "constructor { println << \"hello\"; }"])
        .assert()
        .success()
        .stdout(predicate::str::contains("hello"));
}

#[test]
fn eval_missing_code() {
    doni()
        .arg("-e")
        .assert()
        .failure()
        .stderr(predicate::str::contains("requires"));
}

#[test]
fn eval_integer_output() {
    doni()
        .args(["-e", "constructor { println << 42; }"])
        .assert()
        .success()
        .stdout(predicate::str::contains("42"));
}

#[test]
fn eval_float_output() {
    doni()
        .args(["-e", "constructor { println << 3.14; }"])
        .assert()
        .success()
        .stdout(predicate::str::contains("3.14"));
}

#[test]
fn eval_string_concatenation() {
    doni()
        .args([
            "-e",
            "constructor { println << \"hello\" << \" \" << \"world\"; }",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("hello world"));
}

#[test]
fn eval_with_use_statements() {
    doni()
        .args([
            "-e",
            "use std::audio\nuse std::io\nconstructor { println << \"imports ok\"; }",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("imports ok"));
}

#[test]
fn eval_braced_use_imports() {
    doni()
        .args([
            "-e",
            "use std::thread::{ constructor, realtime, actual }\nconstructor { println << \"braced ok\"; }",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("braced ok"));
}

#[test]
fn eval_meta_block() {
    doni()
        .args(["-e", "meta { println << \"from meta\"; }"])
        .assert()
        .success()
        .stdout(predicate::str::contains("from meta"));
}

#[test]
fn eval_all_three_blocks() {
    doni()
        .args([
            "-e",
            "constructor { println << \"c\"; }\nmeta { println << \"m\"; }\nrealtime { int x = 1; }",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("c"))
        .stdout(predicate::str::contains("m"));
}

// --- Error reporting ---

#[test]
fn syntax_error_fixture_reports_error_code() {
    doni()
        .arg("tests/fixtures/syntax_error.doni")
        .assert()
        .failure()
        .stderr(predicate::str::contains("[E001]"))
        .stderr(predicate::str::contains("syntax error"));
}

#[test]
fn syntax_error_fixture_shows_line_column() {
    doni()
        .arg("tests/fixtures/syntax_error.doni")
        .assert()
        .failure()
        .stderr(predicate::str::contains("3:"));
}

#[test]
fn runtime_error_fixture_reports_undefined() {
    doni()
        .arg("tests/fixtures/runtime_error.doni")
        .assert()
        .failure()
        .stderr(predicate::str::contains("undefined variable"))
        .stderr(predicate::str::contains("undefined_var"));
}

#[test]
fn eval_syntax_error_reports_error() {
    doni()
        .args(["-e", "constructor { ??? }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("error"));
}

#[test]
fn eval_syntax_error_has_error_code() {
    doni()
        .args(["-e", "constructor { ??? }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("[E001]"));
}

#[test]
fn eval_unknown_function_error() {
    doni()
        .args(["-e", "constructor { nonexistent(); }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown function"));
}

#[test]
fn eval_unknown_module_error() {
    doni()
        .args(["-e", "use std::nonexistent\nconstructor {}"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown standard module"));
}

// --- Dump modes ---

#[test]
fn dump_tokens_on_file() {
    let mut tmp = tempfile::NamedTempFile::new().unwrap();
    writeln!(tmp, "constructor {{ }}").unwrap();
    let path = tmp.path().to_str().unwrap();

    doni()
        .args(["--dump-tokens", path])
        .assert()
        .success()
        .stdout(predicate::str::contains("Constructor"));
}

#[test]
fn dump_tokens_on_fixture() {
    doni()
        .args(["--dump-tokens", "tests/fixtures/valid.doni"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Constructor"))
        .stdout(predicate::str::contains("Identifier"))
        .stdout(predicate::str::contains("StringLiteral"));
}

#[test]
fn dump_tokens_missing_file() {
    doni()
        .args(["--dump-tokens", "nope.doni"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot read"));
}

#[test]
fn dump_ast_on_file() {
    let mut tmp = tempfile::NamedTempFile::new().unwrap();
    writeln!(tmp, "constructor {{ }}").unwrap();
    let path = tmp.path().to_str().unwrap();

    doni()
        .args(["--dump-ast", path])
        .assert()
        .success()
        .stdout(predicate::str::contains("Program"));
}

#[test]
fn dump_ast_on_fixture() {
    doni()
        .args(["--dump-ast", "tests/fixtures/valid.doni"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Program"))
        .stdout(predicate::str::contains("Constructor"))
        .stdout(predicate::str::contains("PrintLn"));
}

#[test]
fn dump_ast_missing_file() {
    doni()
        .args(["--dump-ast", "nope.doni"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot read"));
}

#[test]
fn dump_ast_syntax_error_file() {
    doni()
        .args(["--dump-ast", "tests/fixtures/syntax_error.doni"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("error"));
}

#[test]
fn dump_tokens_syntax_error_file() {
    doni()
        .args(["--dump-tokens", "tests/fixtures/syntax_error.doni"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("error"));
}

// --- Exit codes ---

#[test]
fn success_exit_code_zero() {
    doni().arg("tests/fixtures/valid.doni").assert().code(0);
}

#[test]
fn syntax_error_exit_code_one() {
    doni()
        .arg("tests/fixtures/syntax_error.doni")
        .assert()
        .code(1);
}

#[test]
fn runtime_error_exit_code_one() {
    doni()
        .arg("tests/fixtures/runtime_error.doni")
        .assert()
        .code(1);
}

#[test]
fn missing_file_exit_code_one() {
    doni().arg("no_such_file.doni").assert().code(1);
}

#[test]
fn bad_flag_exit_code_two() {
    doni().arg("--nonsense").assert().code(2);
}

// --- Formatter ---

fn temp_doni(contents: &str) -> tempfile::NamedTempFile {
    let mut file = tempfile::Builder::new().suffix(".doni").tempfile().unwrap();
    file.write_all(contents.as_bytes()).unwrap();
    file
}

#[test]
fn fmt_rewrites_unformatted_file() {
    let file = temp_doni("meta {\nprintln<<1\n}");
    doni()
        .args(["fmt"])
        .arg(file.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("formatted"));
    let contents = std::fs::read_to_string(file.path()).unwrap();
    assert_eq!(contents, "meta {\n    println << 1\n}\n");
}

#[test]
fn fmt_leaves_formatted_file_alone() {
    let file = temp_doni("meta {\n    println << 1\n}\n");
    doni()
        .args(["fmt"])
        .arg(file.path())
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
}

#[test]
fn fmt_check_reports_without_writing() {
    let file = temp_doni("meta {\nprintln<<1\n}");
    doni()
        .args(["fmt", "--check"])
        .arg(file.path())
        .assert()
        .code(1)
        .stdout(predicate::str::contains("would reformat"));
    let contents = std::fs::read_to_string(file.path()).unwrap();
    assert_eq!(contents, "meta {\nprintln<<1\n}");
}

#[test]
fn fmt_missing_file_fails() {
    doni()
        .args(["fmt", "/nonexistent/file.doni"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("cannot read"));
}

#[test]
fn fmt_lex_error_fails() {
    let file = temp_doni("meta { x = 1 @ 2 }");
    doni().args(["fmt"]).arg(file.path()).assert().code(1);
}

#[cfg(unix)]
#[test]
fn fmt_unwritable_file_fails() {
    use std::os::unix::fs::PermissionsExt;
    let file = temp_doni("meta {\nprintln<<1\n}");
    std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o444)).unwrap();
    let result = doni().args(["fmt"]).arg(file.path()).assert();
    // Root can write read-only files; only check the failure path otherwise.
    if std::fs::OpenOptions::new()
        .write(true)
        .open(file.path())
        .is_err()
    {
        result
            .code(1)
            .stderr(predicate::str::contains("cannot write"));
    }
}

#[test]
fn fmt_normalizes_crlf() {
    let file = temp_doni("meta {\r\n    println << 1\r\n}\r\n");
    doni()
        .args(["fmt", "--check"])
        .arg(file.path())
        .assert()
        .success();
}

#[test]
fn fmt_rewrites_crlf_file() {
    let file = temp_doni("meta {\r\nprintln<<1\r\n}\r\n");
    doni()
        .args(["fmt"])
        .arg(file.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("formatted"));
    let contents = std::fs::read_to_string(file.path()).unwrap();
    assert_eq!(contents, "meta {\n    println << 1\n}\n");
}

// --- Playback ---

#[test]
fn play_without_audio_warns_and_succeeds() {
    let file = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(file.path(), spec).unwrap();
    for _ in 0..80 {
        writer.write_sample(0_i16).unwrap();
    }
    writer.finalize().unwrap();

    let escaped = file.path().display().to_string().replace('\\', "\\\\");
    let code = format!(
        "constructor {{\n    sound s = load(\"{escaped}\")\n}}\nrealtime {{\n    s.play()\n}}\n",
    );
    doni()
        .env("DONI_NO_AUDIO", "1")
        .args(["-e", &code])
        .assert()
        .success()
        .stderr(predicate::str::contains("sound disabled"));
}

#[test]
fn eval_parse_error_after_lexing() {
    doni().args(["-e", "meta { println << }"]).assert().code(1);
}

#[test]
fn gain_non_numeric_arg_errors() {
    let file = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(file.path(), spec).unwrap();
    for _ in 0..80 {
        writer.write_sample(0_i16).unwrap();
    }
    writer.finalize().unwrap();

    let escaped = file.path().display().to_string().replace('\\', "\\\\");
    let code =
        format!("constructor {{\n    sound s = load(\"{escaped}\");\n    s.gain(\"loud\");\n}}");
    doni()
        .env("DONI_NO_AUDIO", "1")
        .args(["-e", &code])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("expected numeric argument"));
}

#[test]
fn dump_ast_parse_error_after_lexing() {
    let file = temp_doni("meta { println << }");
    doni().arg("--dump-ast").arg(file.path()).assert().code(1);
}

// --- Language server binary ---

fn lsp_message(body: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{body}", body.len())
}

#[test]
fn lsp_binary_answers_initialize_and_exits_on_eof() {
    let input = lsp_message(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#,
    );

    Command::cargo_bin("doni-lsp")
        .unwrap()
        .write_stdin(input)
        .timeout(std::time::Duration::from_secs(10))
        .assert()
        .success()
        .stdout(predicate::str::contains("completionProvider"));
}

// --- Control flow (#62) ---

#[test]
fn if_el_e_runs_one_branch() {
    let code = "meta {\n    if (0) {\n        println << \"if\";\n    } el (2) {\n        println << \"el\";\n    } e {\n        println << \"e\";\n    }\n}\n";
    doni()
        .env("DONI_NO_AUDIO", "1")
        .args(["-e", code])
        .assert()
        .success()
        .stdout("el\n");
}

#[test]
fn switch_runs_matching_case_only() {
    let file = temp_doni(
        "meta {\r\n    switch (8) {\r\n        case 4:\r\n        case 8:\r\n            println << \"short loop\";\r\n        case 16:\r\n            println << \"long loop\";\r\n        default:\r\n            println << \"free length\";\r\n    }\r\n    while (0) {\r\n        println << \"never\";\r\n    }\r\n}\r\n",
    );
    doni()
        .env("DONI_NO_AUDIO", "1")
        .arg(file.path())
        .assert()
        .success()
        .stdout("short loop\n");
}

#[test]
fn reserved_word_as_name_fails() {
    doni()
        .env("DONI_NO_AUDIO", "1")
        .args(["-e", "meta { sound e = load(\"a.wav\"); }"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("'e' is a reserved word"));
}

#[test]
fn range_for_index_and_size_over_generated_wav() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("callmé.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&path, spec).unwrap();
    for v in [0_i16, 16384, 0] {
        writer.write_sample(v).unwrap();
    }
    writer.finalize().unwrap();

    let code = format!(
        "constructor {{\n    sound callme = load(\"{}\");\n    vector<double> samplesArray = callme.arraySamples();\n}}\nmeta {{\n    println << samplesArray.size();\n    for (const auto& sample : samplesArray) {{\n        println << sample.index() << \" \" << sample;\n    }}\n}}\n",
        path.display().to_string().replace('\\', "/")
    );
    doni()
        .env("DONI_NO_AUDIO", "1")
        .args(["-e", &code])
        .assert()
        .success()
        .stdout("3\n0 0\n1 0.5\n2 0\n");
}

/// Source of an example, run as is: its code sits at the top level.
fn example_source(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn ifelse_example_runs() {
    let file = temp_doni(&example_source("ifelse.doni"));
    doni()
        .env("DONI_NO_AUDIO", "1")
        .arg(file.path())
        .assert()
        .success()
        .stdout("fast\nfast\nhouse\nshort loop\n");
}

#[test]
fn loop_example_runs_on_generated_callme() {
    let dir = tempfile::tempdir().unwrap();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(dir.path().join("callme.wav"), spec).unwrap();
    for v in [0_i16, 16384, -8192] {
        writer.write_sample(v).unwrap();
    }
    writer.finalize().unwrap();
    std::fs::write(dir.path().join("loop.doni"), example_source("loop.doni")).unwrap();

    let out = doni()
        .env("DONI_NO_AUDIO", "1")
        .current_dir(dir.path())
        .arg("loop.doni")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let lines: Vec<&str> = std::str::from_utf8(&out).unwrap().lines().collect();
    assert_eq!(
        lines,
        [
            "0", "1", "2", // .index()
            "0", "0.5", "-0.25", // range-based for
            "0", "0.5", "-0.25", // C-style for, implicit i++
            "-0.25", "0.5", "0", // while, backwards
        ]
    );
}

// --- Realtime block enforcement ---

#[test]
fn realtime_rejects_println() {
    doni()
        .args(["-e", "realtime { println << \"hello\"; }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("print or println"));
}

#[test]
fn realtime_rejects_load() {
    doni()
        .args(["-e", "realtime { sound s = load(\"a.wav\"); }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("file I/O"));
}

#[test]
fn realtime_rejects_while() {
    doni()
        .args(["-e", "realtime { while (true) {} }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unbounded"));
}

#[test]
fn realtime_rejects_string_decl() {
    doni()
        .args(["-e", "realtime { string name = \"test\"; }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("heap allocation"));
}

#[test]
fn realtime_rejects_vector_decl() {
    doni()
        .args(["-e", "realtime { vector<double> v = {1.0}; }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("heap allocation"));
}

#[test]
fn realtime_transitive_check() {
    doni()
        .args([
            "-e",
            "void bad() { println << \"x\"; }\nrealtime { bad(); }",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("called from: bad"));
}

#[test]
fn realtime_allows_safe_code() {
    doni()
        .args(["-e", "realtime { int x = 42; float g = 0.8; }"])
        .assert()
        .success();
}

// --- Session mode ---

fn session_msg(body: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body)
}

fn session_rpc(id: u64, method: &str, params: &serde_json::Value) -> String {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    session_msg(&body.to_string())
}

fn session_rpc_no_params(id: u64, method: &str) -> String {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
    });
    session_msg(&body.to_string())
}

#[test]
fn session_eval_and_shutdown() {
    let input = format!(
        "{}{}",
        session_rpc(
            1,
            "doni/eval",
            &serde_json::json!({"source": "meta { println << \"session works\"; }"}),
        ),
        session_rpc_no_params(2, "doni/shutdown"),
    );

    doni()
        .args(["session"])
        .env("DONI_NO_AUDIO", "1")
        .write_stdin(input)
        .assert()
        .success()
        .stdout(
            predicate::str::contains("\"status\":\"ok\"")
                .and(predicate::str::contains("session works")),
        );
}

#[test]
fn session_eval_error_returns_diagnostics() {
    let input = format!(
        "{}{}",
        session_rpc(
            1,
            "doni/eval",
            &serde_json::json!({"source": "meta { broken }}}"}),
        ),
        session_rpc_no_params(2, "doni/shutdown"),
    );

    doni()
        .args(["session"])
        .env("DONI_NO_AUDIO", "1")
        .write_stdin(input)
        .assert()
        .success()
        .stdout(predicate::str::contains("\"diagnostics\""));
}

#[test]
fn session_stop_and_shutdown() {
    let input = format!(
        "{}{}",
        session_rpc_no_params(1, "doni/stop"),
        session_rpc_no_params(2, "doni/shutdown"),
    );

    doni()
        .args(["session"])
        .env("DONI_NO_AUDIO", "1")
        .write_stdin(input)
        .assert()
        .success()
        .stdout(
            predicate::str::contains("\"status\":\"stopped\"")
                .and(predicate::str::contains("\"status\":\"shutdown\"")),
        );
}

#[test]
fn session_unknown_method() {
    let input = format!(
        "{}{}",
        session_rpc_no_params(1, "doni/bogus"),
        session_rpc_no_params(2, "doni/shutdown"),
    );

    doni()
        .args(["session"])
        .env("DONI_NO_AUDIO", "1")
        .write_stdin(input)
        .assert()
        .success()
        .stdout(predicate::str::contains("-32601"));
}

// --- Meta checker ---

#[test]
fn meta_rejects_play() {
    doni()
        .args(["-e", "meta { drums.play(); }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("play()").and(predicate::str::contains("mutates")));
}

#[test]
fn meta_rejects_load() {
    doni()
        .args(["-e", "meta { load(\"x.wav\"); }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("load()").and(predicate::str::contains("file I/O")));
}

#[test]
fn meta_rejects_gain() {
    doni()
        .args(["-e", "meta { drums.gain(0.5); }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("gain()"));
}

#[test]
fn meta_allows_println() {
    doni()
        .args(["-e", "meta { println << \"hello meta\"; }"])
        .assert()
        .success()
        .stdout(predicate::str::contains("hello meta"));
}

#[test]
fn meta_allows_analysis() {
    doni()
        .args(["-e", "meta { int x = 42; println << x; }"])
        .assert()
        .success()
        .stdout(predicate::str::contains("42"));
}

// --- Parser depth limit (#112) ---

#[test]
fn deeply_nested_expression_returns_error() {
    let open = "(".repeat(200);
    let close = ")".repeat(200);
    let source = format!("constructor {{ println << {open}1{close}; }}");
    doni()
        .args(["-e", &source])
        .assert()
        .failure()
        .stderr(predicate::str::contains("nesting is too deep"));
}
