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
fn repl_stub_message() {
    doni()
        .assert()
        .success()
        .stdout(predicate::str::contains("REPL not yet available"));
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
        .stdout(predicate::str::contains("meta block"))
        .stdout(predicate::str::contains("realtime block"));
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
    writeln!(tmp, "constructor {{ println << \"from file\" << endl; }}").unwrap();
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
        "constructor {{ println << \"line1\" << endl; println << \"line2\" << endl; }}"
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
        "constructor {{ vector<double> x = 99; println << \"val: \" << x << endl; }}"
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
        .args(["-e", "constructor { println << \"hello\" << endl; }"])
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
        .args(["-e", "constructor { println << 42 << endl; }"])
        .assert()
        .success()
        .stdout(predicate::str::contains("42"));
}

#[test]
fn eval_float_output() {
    doni()
        .args(["-e", "constructor { println << 3.14 << endl; }"])
        .assert()
        .success()
        .stdout(predicate::str::contains("3.14"));
}

#[test]
fn eval_string_concatenation() {
    doni()
        .args([
            "-e",
            "constructor { println << \"hello\" << \" \" << \"world\" << endl; }",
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
            "use std::audio\nuse std::io\nconstructor { println << \"imports ok\" << endl; }",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("imports ok"));
}

#[test]
fn eval_meta_block() {
    doni()
        .args(["-e", "meta { println << \"from meta\" << endl; }"])
        .assert()
        .success()
        .stdout(predicate::str::contains("from meta"));
}

#[test]
fn eval_all_three_blocks() {
    doni()
        .args([
            "-e",
            "constructor { println << \"c\" << endl; }\nmeta { println << \"m\" << endl; }\nrealtime { println << \"r\" << endl; }",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("c"))
        .stdout(predicate::str::contains("m"))
        .stdout(predicate::str::contains("r"));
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
