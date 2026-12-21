//! I/O stdlib: `load` (sample loading) and `info` (sample analysis).
//!
//! These run on the interpreter thread, never on the audio thread.
//! Each loaded sample gets a unique ID from an atomic counter so the
//! audio engine can tell sounds apart.

use crate::analysis;
use crate::error::{DoniError, ErrorKind};
use crate::interpreter::Value;
use crate::sample::SampleLoader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Monotonic counter for unique sample handle IDs.
static NEXT_HANDLE_ID: AtomicU64 = AtomicU64::new(1_000_000);

fn next_handle_id() -> u64 {
    NEXT_HANDLE_ID.fetch_add(1, Ordering::Relaxed)
}

/// Evaluate a stdlib I/O function call by name.
/// `base_dir` is the directory of the executing .doni file, used for path resolution.
pub fn call(name: &str, args: &[Value], base_dir: Option<&Path>) -> Result<Value, DoniError> {
    match name {
        "load" => eval_load(args, base_dir),
        "info" => eval_info(args),
        _ => Err(DoniError::new(
            ErrorKind::Runtime,
            format!("unknown io function '{name}'"),
        )),
    }
}

/// All I/O function names for registration.
pub fn names() -> &'static [&'static str] {
    &["load", "info"]
}

fn resolve_path(path_str: &str, base_dir: Option<&Path>) -> PathBuf {
    let p = Path::new(path_str);
    if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(base) = base_dir {
        base.join(p)
    } else {
        p.to_path_buf()
    }
}

fn eval_load(args: &[Value], base_dir: Option<&Path>) -> Result<Value, DoniError> {
    let path_str = match args {
        [Value::String(s)] => s.clone(),
        [other] => {
            return Err(DoniError::new(
                ErrorKind::Runtime,
                format!("load() expected string path, got {}", other.type_name()),
            ));
        }
        _ => {
            return Err(DoniError::new(
                ErrorKind::Runtime,
                format!("load() takes 1 argument, got {}", args.len()),
            ));
        }
    };

    let resolved = resolve_path(&path_str, base_dir);
    let sample = SampleLoader::load(&resolved).map_err(|e| {
        DoniError::new(
            ErrorKind::SampleLoad,
            format!("load('{path_str}'): {}", e.message),
        )
    })?;

    let id = next_handle_id();
    let data_arc = Arc::new(sample.data.clone());
    Ok(Value::Sound {
        sample: Arc::new(sample),
        data_arc,
        id,
        name: path_str,
    })
}

fn eval_info(args: &[Value]) -> Result<Value, DoniError> {
    match args {
        [Value::Sound { sample, .. }] => {
            let info = analysis::analyze(sample);
            let key_str = info
                .key
                .as_ref()
                .map_or_else(|| "unknown".to_string(), ToString::to_string);
            let bpm_str = bpm_label(info.bpm);
            let summary = format!(
                "rate={} ch={} dur={:.2}s frames={} peak={:.4} rms={:.4} bpm={} key={}",
                info.sample_rate,
                info.channels,
                info.duration_secs,
                info.total_frames,
                info.peak_amplitude,
                info.rms_level,
                bpm_str,
                key_str
            );
            Ok(Value::String(summary))
        }
        [other] => Err(DoniError::new(
            ErrorKind::Runtime,
            format!("info() expected Sound, got {}", other.type_name()),
        )),
        _ => Err(DoniError::new(
            ErrorKind::Runtime,
            format!("info() takes 1 argument, got {}", args.len()),
        )),
    }
}

fn bpm_label(bpm: Option<f64>) -> String {
    bpm.map_or_else(|| "unknown".to_string(), |b| format!("{b:.1}"))
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::semicolon_inside_block
)]
mod tests {
    use super::*;
    use crate::sample::Sample;

    #[test]
    fn load_missing_file_errors() {
        let result = call(
            "load",
            &[Value::String("/no/such/file.wav".to_string())],
            None,
        );
        assert!(result.is_err());
    }

    #[test]
    fn load_wrong_arg_type_errors() {
        let result = call("load", &[Value::Int(42)], None);
        assert!(result.is_err());
    }

    #[test]
    fn load_no_args_errors() {
        let result = call("load", &[], None);
        assert!(result.is_err());
    }

    #[test]
    fn info_requires_sound() {
        let result = call("info", &[Value::String("x".to_string())], None);
        assert!(result.is_err());
    }

    #[test]
    fn info_no_args_errors() {
        let result = call("info", &[], None);
        assert!(result.is_err());
    }

    #[test]
    fn info_on_sound() {
        let sample = Arc::new(Sample {
            data: vec![0.0; 44100],
            sample_rate: 44100,
            channels: 1,
            duration_secs: 1.0,
        });
        let val = Value::Sound {
            data_arc: Arc::new(sample.data.clone()),
            sample,
            id: 1,
            name: "test".to_string(),
        };
        let result = call("info", &[val], None).unwrap();
        if let Value::String(s) = result {
            assert!(s.contains("rate=44100"));
            assert!(s.contains("ch=1"));
            assert!(s.contains("dur=1.00s"));
        } else {
            panic!("expected String");
        }
    }

    #[test]
    fn unknown_function_errors() {
        let result = call("read_dir", &[], None);
        assert!(result.is_err());
    }

    #[test]
    fn resolve_path_absolute() {
        let p = resolve_path("/absolute/path.wav", Some(Path::new("/base")));
        assert_eq!(p, PathBuf::from("/absolute/path.wav"));
    }

    #[test]
    fn resolve_path_relative_with_base() {
        let p = resolve_path("samples/kick.wav", Some(Path::new("/project")));
        assert_eq!(p, PathBuf::from("/project/samples/kick.wav"));
    }

    #[test]
    fn resolve_path_relative_no_base() {
        let p = resolve_path("kick.wav", None);
        assert_eq!(p, PathBuf::from("kick.wav"));
    }

    #[test]
    fn names_contains_all() {
        let n = names();
        assert_eq!(n.len(), 2);
        assert!(n.contains(&"load"));
        assert!(n.contains(&"info"));
    }

    #[test]
    fn load_real_file_relative_to_base_dir() {
        let dir = tempfile::tempdir().unwrap();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(dir.path().join("a.wav"), spec).unwrap();
        writer.write_sample(0_i16).unwrap();
        writer.finalize().unwrap();

        let value = call(
            "load",
            &[Value::String("a.wav".to_string())],
            Some(dir.path()),
        )
        .unwrap();
        assert!(matches!(value, Value::Sound { ref name, .. } if name == "a.wav"));
    }

    #[test]
    fn load_produces_data_arc_matching_sample() {
        let dir = tempfile::tempdir().unwrap();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(dir.path().join("b.wav"), spec).unwrap();
        for i in 0..10 {
            writer.write_sample((i * 1000) as i16).unwrap();
        }
        writer.finalize().unwrap();

        let value = call(
            "load",
            &[Value::String("b.wav".to_string())],
            Some(dir.path()),
        )
        .unwrap();
        match &value {
            Value::Sound {
                data_arc, sample, ..
            } => {
                assert_eq!(data_arc.len(), sample.data.len());
                assert_eq!(data_arc.as_ref(), &sample.data);
            }
            _ => panic!("expected Sound"),
        }
    }

    #[test]
    fn bpm_label_formats_known_and_unknown() {
        assert_eq!(bpm_label(Some(120.04)), "120.0");
        assert_eq!(bpm_label(None), "unknown");
    }
}
