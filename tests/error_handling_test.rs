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
                .stderr(predicate::str::contains("set.doni:3:"));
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
    let location = text.find("set.doni:3:").unwrap();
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

// --- ?? inside functions ---

/// Run `source` from a `set.doni` file in `dir`.
fn run_program(dir: &Path, source: &str) -> assert_cmd::assert::Assert {
    std::fs::write(dir.join("set.doni"), source).unwrap();
    doni().current_dir(dir).arg("set.doni").assert()
}

const OPEN: &str = "sound open(string path) {\n    sound s = load(path)??;\n    return s;\n}\n";

#[test]
fn question_marks_in_function_return_the_error_to_the_caller() {
    let dir = sounds();
    run_program(
        dir.path(),
        &format!("{OPEN}sound a = open(\"callme.wav\")??.expect(\"no\");\nprintln << a.name;\n"),
    )
    .success()
    .stdout(predicate::str::contains("callme.wav"));

    run_program(
        dir.path(),
        &format!("{OPEN}sound a = open(\"missing.wav\")??.expect(\"could not open the set\");\n"),
    )
    .code(1)
    .stderr(predicate::str::contains("could not open the set"))
    .stderr(predicate::str::contains(
        "caused by: failed to load 'missing.wav'",
    ))
    .stderr(predicate::str::contains("set.doni:5:"));

    run_program(
        dir.path(),
        &format!("{OPEN}sound a = open(\"wrong.wav\")??;\n"),
    )
    .code(1)
    .stderr(predicate::str::contains("failed to load 'wrong.wav'"))
    .stderr(predicate::str::contains("error passed on by '??' here"));
}

#[test]
fn noexcept_function_with_an_error_breaks_its_promise() {
    let dir = sounds();
    run_program(
        dir.path(),
        "void sure() noexcept {\n    sound s = load(\"missing.wav\")??;\n}\nsure();\n",
    )
    .code(1)
    .stderr(predicate::str::contains(
        "noexcept function 'sure' broke its promise: failed to load 'missing.wav'",
    ))
    .stderr(predicate::str::contains("set.doni:4:1"));
}

// --- Examples ---

/// Copy `examples/<name>` into `dir` and run it from there.
fn run_example(dir: &Path, name: &str) -> assert_cmd::assert::Assert {
    let example = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join(name);
    std::fs::copy(example, dir.join(name)).unwrap();
    doni().current_dir(dir).arg(name).assert()
}

#[test]
fn error_handling_example_runs_with_callme() {
    let dir = sounds();
    run_example(dir.path(), "errorHandling.doni").success();
}

#[test]
fn error_handling_example_panics_without_callme() {
    let dir = sounds();
    std::fs::remove_file(dir.path().join("callme.wav")).unwrap();
    run_example(dir.path(), "errorHandling.doni")
        .code(1)
        .stderr(predicate::str::contains("failed to load 'callme.wav'"))
        .stderr(predicate::str::contains("errorHandling.doni:6:"))
        .stderr(predicate::str::contains("stopped by .panic()"));
}

#[test]
fn demo_example_runs_with_its_tracks() {
    let dir = sounds();
    for track in ["drums.wav", "melody.wav"] {
        std::fs::copy(dir.path().join("callme.wav"), dir.path().join(track)).unwrap();
    }
    run_example(dir.path(), "demo.doni")
        .success()
        .stdout(predicate::str::contains("drums samples: 80"));
}

#[test]
fn demo_example_names_the_missing_track() {
    let dir = sounds();
    std::fs::copy(dir.path().join("callme.wav"), dir.path().join("drums.wav")).unwrap();
    run_example(dir.path(), "demo.doni")
        .code(1)
        .stderr(predicate::str::contains("melody not found"))
        .stderr(predicate::str::contains(
            "caused by: failed to load 'melody.wav'",
        ))
        .stderr(predicate::str::contains("demo.doni:10:"));
}
