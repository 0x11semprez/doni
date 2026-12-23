#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Top-level code and user functions, run through the `doni` binary.

use assert_cmd::Command;
use predicates::prelude::*;
use std::io::Write;
use std::path::Path;

fn doni() -> Command {
    let mut cmd = Command::cargo_bin("doni").unwrap();
    cmd.env("DONI_NO_AUDIO", "1");
    cmd
}

/// Write a short silent mono WAV file at `path`.
fn write_wav(path: &Path) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 8000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for _ in 0..80 {
        writer.write_sample(0_i16).unwrap();
    }
    writer.finalize().unwrap();
}

fn write_program(dir: &Path, name: &str, source: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    let mut file = std::fs::File::create(&path).unwrap();
    file.write_all(source.as_bytes()).unwrap();
    path
}

fn program(wav: &Path) -> String {
    let escaped = wav.display().to_string().replace('\\', "\\\\");
    format!(
        "// top-level code and functions\n\
         announce(\"track\");\n\
         sound track = loadTrack(\"{escaped}\");\n\
         println << \"rate \" << rate(track);\n\
         \n\
         void announce(string what) noexcept {{\n\
         \x20   println << \"loading \" << what;\n\
         }}\n\
         \n\
         nodiscard sound loadTrack(string path) {{\n\
         \x20   return load(path);\n\
         }}\n\
         \n\
         double rate(const sound& s) {{\n\
         \x20   return s.sampleRate();\n\
         }}\n\
         \n\
         constructor {{\n\
         \x20   println << \"constructor\";\n\
         }}\n\
         \n\
         realtime {{\n\
         \x20   track.play();\n\
         }}\n",
    )
}

#[test]
fn functions_and_top_level_code_run_before_constructor() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("callme.wav");
    write_wav(&wav);
    let file = write_program(dir.path(), "functions.doni", &program(&wav));

    doni()
        .arg(&file)
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "loading track\nrate 8000\nconstructor",
        ));
}

#[test]
fn crlf_line_endings_and_non_ascii_names() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("señal été.wav");
    write_wav(&wav);
    let source = program(&wav).replace('\n', "\r\n");
    let file = write_program(dir.path(), "fonctions_é.doni", &source);

    doni()
        .arg(&file)
        .assert()
        .success()
        .stdout(predicate::str::contains("loading track"))
        .stdout(predicate::str::contains("rate 8000"));
}

#[test]
fn ignored_nodiscard_result_fails_with_location() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_program(
        dir.path(),
        "nodiscard.doni",
        "nodiscard int one() {\n    return 1;\n}\none();\n",
    );

    doni()
        .arg(&file)
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "nodiscard function 'one' is ignored",
        ))
        .stderr(predicate::str::contains("4:"));
}

#[test]
fn noexcept_error_is_a_broken_promise() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_program(
        dir.path(),
        "noexcept.doni",
        "void open() noexcept {\n    sound s = load(\"missing.wav\");\n}\nopen();\n",
    );

    doni()
        .arg(&file)
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "noexcept function 'open' broke its promise",
        ));
}

/// Source of an example, run as is.
fn example(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn functions_example_declares_callable_functions() {
    let dir = tempfile::tempdir().unwrap();
    let source = format!(
        "{}\nprintAll();\nfloat g = computeGain(0.5, 2);\nprintSample(0.25, 3);\nprintln << g;\n",
        example("functions.doni")
    );
    let file = write_program(dir.path(), "functions.doni", &source);

    doni()
        .arg(&file)
        .assert()
        .success()
        .stdout("har baby\nsample 3: 0.25\n1\n");
}

#[test]
fn iterators_example_runs_on_generated_callme() {
    let dir = tempfile::tempdir().unwrap();
    write_wav(&dir.path().join("callme.wav"));
    let source = format!(
        "{}\nprintln << numSamples << \" \" << length << \" \" << rate << \" \" << ch;\n",
        example("iterators.doni")
    );
    write_program(dir.path(), "iterators.doni", &source);

    doni()
        .current_dir(dir.path())
        .arg("iterators.doni")
        .assert()
        .success()
        .stdout("80 80 8000 1\n");
}

#[test]
fn types_example_runs_at_top_level() {
    let dir = tempfile::tempdir().unwrap();
    let source = format!(
        "{}\nprintln << count << \" \" << x << \" \" << ref << \" \" << bigCount;\n",
        example("types.doni")
    );
    let file = write_program(dir.path(), "types.doni", &source);

    doni()
        .arg(&file)
        .assert()
        .success()
        .stdout("42 42 reverb 9223372036854775807\n");
}

#[test]
fn syntaxe_example_runs_at_top_level() {
    doni()
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/syntaxe.doni"))
        .assert()
        .success()
        .stdout("current sample: 10\ndone processing\n");
}

#[test]
fn return_inside_loop_leaves_function() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_program(
        dir.path(),
        "early.doni",
        "int firstAbove(vector<int> xs, int limit) {\r\n    for (const auto& x : xs) {\r\n        if (x > limit) {\r\n            return x;\r\n        }\r\n    }\r\n    return -1;\r\n}\r\nprintln << firstAbove({1, 5, 9}, 4) << \" \" << firstAbove({1}, 4);\r\n",
    );

    doni().arg(&file).assert().success().stdout("5 -1\n");
}
