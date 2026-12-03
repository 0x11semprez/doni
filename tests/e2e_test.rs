#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use assert_cmd::Command;
use predicates::prelude::*;
use std::io::Write;

fn doni() -> Command {
    Command::cargo_bin("doni").unwrap()
}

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
fn missing_file_fails() {
    doni()
        .arg("nonexistent.doni")
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot read"));
}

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
fn dump_ast_missing_file() {
    doni()
        .args(["--dump-ast", "nope.doni"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot read"));
}

#[test]
fn repl_stub_message() {
    doni()
        .assert()
        .success()
        .stdout(predicate::str::contains("REPL not yet available"));
}

#[test]
fn eval_syntax_error_reports_error() {
    doni()
        .args(["-e", "constructor { ??? }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("error"));
}
