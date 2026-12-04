#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! End-to-end tests for typed declarations (#61).

use assert_cmd::Command;
use predicates::prelude::*;

fn doni() -> Command {
    let mut cmd = Command::cargo_bin("doni").unwrap();
    cmd.env("DONI_NO_AUDIO", "1");
    cmd
}

#[test]
fn types_fixture_runs() {
    doni()
        .arg("tests/fixtures/types.doni")
        .assert()
        .success()
        .stdout(predicate::str::contains("count: 42"))
        .stdout(predicate::str::contains("bigCount: 9223372036854775807"))
        .stdout(predicate::str::contains("volume: 0.5"))
        .stdout(predicate::str::contains("ref: reverb"))
        .stdout(predicate::str::contains("recent: [2, 3]"))
        .stdout(predicate::str::contains("buffer: 0"));
}

#[test]
fn types_fixture_dumps_ast() {
    doni()
        .args(["--dump-ast", "tests/fixtures/types.doni"])
        .assert()
        .success()
        .stdout(predicate::str::contains("TypedDecl"))
        .stdout(predicate::str::contains("RingBuffer"));
}

#[test]
fn crlf_and_non_ascii_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mélange types.doni");
    let source = "constructor {\r\n    float f = 0.1;\r\n    double d = 0.1;\r\n    \
                  println << f << \" \" << d << endl;\r\n}\r\n";
    std::fs::write(&path, source).unwrap();
    doni()
        .arg(&path)
        .assert()
        .success()
        .stdout(predicate::str::contains("0.10000000149011612 0.1"));
}

#[test]
fn const_reassignment_fails_with_location() {
    doni()
        .args(["-e", "constructor {\nconst int c = 1;\n  c = 2;\n}"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("it is const"))
        .stderr(predicate::str::contains("3:5"));
}

#[test]
fn int_overflow_fails() {
    doni()
        .args(["-e", "constructor { int big = 2147483648; }"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("overflows int"));
}

#[test]
fn llint_literal_past_range_fails() {
    doni()
        .args(["-e", "constructor { llint big = 9223372036854775808; }"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("invalid integer"));
}

#[test]
fn buffer_overflow_fails() {
    doni()
        .args([
            "-e",
            "constructor { buffer<int, 1> b; b.push(1); b.push(2); }",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("buffer is full"));
}
