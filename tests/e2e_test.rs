#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use assert_cmd::Command;
use predicates::prelude::*;

#[test]
fn binary_prints_version() {
    Command::cargo_bin("doni")
        .unwrap()
        .assert()
        .success()
        .stdout(predicate::str::contains("doni v0.1.0"));
}
