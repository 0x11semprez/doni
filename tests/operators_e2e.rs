#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use assert_cmd::Command;
use predicates::prelude::*;
use std::io::Write;

fn doni() -> Command {
    let mut cmd = Command::cargo_bin("doni").unwrap();
    cmd.env("DONI_NO_AUDIO", "1");
    cmd
}

#[test]
fn eval_respects_precedence() {
    doni()
        .args(["-e", "meta { println << 1 + 2 * 3; }"])
        .assert()
        .success()
        .stdout(predicate::str::contains("7"));
}

#[test]
fn eval_mixes_int_and_float() {
    doni()
        .args(["-e", "meta { println << (1 + 2) * 0.5 << \" \" << 7 % 4; }"])
        .assert()
        .success()
        .stdout(predicate::str::contains("1.5 3"));
}

#[test]
fn division_by_zero_reports_location() {
    doni()
        .args(["-e", "meta { println << 1 / 0; }"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("division by zero"))
        .stderr(predicate::str::contains("1:21"));
}

#[test]
fn file_with_crlf_assignment_and_indexing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mélange.doni");
    let mut file = std::fs::File::create(&path).unwrap();
    file.write_all(
        b"meta {\r\n    vector<double> xs = {0.1, -0.3, 0.5};\r\n    \
          vector<int> i = {0};\r\n    i[0]++;\r\n    xs[i[0]] += 1;\r\n    \
          println << xs[1] << \" \" << (xs[2.0] > 0.4);\r\n}\r\n",
    )
    .unwrap();

    doni()
        .arg(&path)
        .assert()
        .success()
        .stdout(predicate::str::contains("0.7 true"));
}
