#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! E2E tests for `.panic()`, `??.expect("msg")` and bare `??` (#64).

use assert_cmd::Command;
use predicates::prelude::*;
use std::path::Path;

fn doni() -> Command {
    let mut cmd = Command::cargo_bin("doni").unwrap();
    cmd.env("DONI_NO_AUDIO", "1");
    cmd
}

/// A directory holding a valid `callme.wav`, a `wrong.wav` that is not
/// audio, and no `missing.wav`.
fn sounds() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(dir.path().join("callme.wav"), spec).unwrap();
    for _ in 0..80 {
        writer.write_sample(0_i16).unwrap();
    }
    writer.finalize().unwrap();
    std::fs::write(dir.path().join("wrong.wav"), "not audio").unwrap();
    dir
}

/// Write a program that loads `file` with `form` and run it from `dir`.
fn run(dir: &Path, file: &str, form: &str, newline: &str) -> assert_cmd::assert::Assert {
    let load = form.replace("FILE", file);
    let source = [
        "use std::io",
        "constructor {",
        &format!("    sound s = {load};"),
        "}",
        "meta {",
        "    println << \"loaded \" << s.name << endl;",
        "}",
        "",
    ]
    .join(newline);
    let path = dir.join("set.doni");
    std::fs::write(&path, source).unwrap();
    doni().current_dir(dir).arg("set.doni").assert()
}

const FORMS: [&str; 3] = [
    "load(\"FILE\").panic()",
    "load(\"FILE\")??.expect(\"the file didn't load\")",
    "load(\"FILE\")??",
];

#[test]
fn valid_file_runs_with_every_form() {
    let dir = sounds();
    for form in FORMS {
        for newline in ["\n", "\r\n"] {
            run(dir.path(), "callme.wav", form, newline)
                .success()
                .stdout(predicate::str::contains("loaded callme.wav"));
        }
    }
}

#[test]
fn failing_file_stops_before_music_with_every_form() {
    let dir = sounds();
    for file in ["missing.wav", "wrong.wav"] {
        for form in FORMS {
            run(dir.path(), file, form, "\n")
                .code(1)
                .stdout(predicate::str::contains("loaded").not())
                .stderr(predicate::str::contains(format!("failed to load '{file}'")))
                .stderr(predicate::str::contains(":3:"));
        }
    }
}

#[test]
fn panic_names_itself() {
    let dir = sounds();
    run(dir.path(), "missing.wav", FORMS[0], "\n")
        .code(1)
        .stderr(predicate::str::contains("stopped by .panic()"));
}

#[test]
fn expect_shows_message_then_cause_then_location() {
    let dir = sounds();
    let output = run(dir.path(), "missing.wav", FORMS[1], "\r\n")
        .code(1)
        .get_output()
        .stderr
        .clone();
    let text = String::from_utf8(output).unwrap();
    let message = text.find("the file didn't load").unwrap();
    let cause = text
        .find("caused by: failed to load 'missing.wav'")
        .unwrap();
    let location = text.find(":3:").unwrap();
    assert!(message < cause && cause < location, "{text}");
}

#[test]
fn bare_question_marks_show_where_the_error_was_passed_on() {
    let dir = sounds();
    run(dir.path(), "wrong.wav", FORMS[2], "\n")
        .code(1)
        .stderr(predicate::str::contains("error passed on by '??' here"));
}

#[test]
fn non_ascii_file_name_is_reported() {
    let dir = sounds();
    run(dir.path(), "chanson_été.wav", FORMS[1], "\n")
        .code(1)
        .stderr(predicate::str::contains("chanson_été.wav"));
}
