use crate::analysis;
use crate::effects::PluginLoader;
use crate::error::{DoniError, ErrorKind};
use crate::interpreter::Value;
use crate::sample::SampleLoader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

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
        "plugin_list" => eval_plugin_list(args),
        "plugin_path" => eval_plugin_path(args),
        _ => Err(DoniError::new(
            ErrorKind::Runtime,
            format!("unknown io function '{name}'"),
        )),
    }
}

/// All I/O function names for registration.
pub fn names() -> &'static [&'static str] {
    &["load", "info", "plugin_list", "plugin_path"]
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
    if args.len() != 1 {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            format!("load() takes 1 argument, got {}", args.len()),
        ));
    }
    let path_str = match args.first() {
        Some(Value::String(s)) => s.clone(),
        Some(other) => {
            return Err(DoniError::new(
                ErrorKind::Runtime,
                format!("load() expected string path, got {}", other.type_name()),
            ));
        }
        None => {
            return Err(DoniError::new(
                ErrorKind::Runtime,
                "load() requires a path argument",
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
    Ok(Value::Sound {
        sample: Arc::new(sample),
        id,
        name: path_str,
    })
}

fn eval_info(args: &[Value]) -> Result<Value, DoniError> {
    if args.len() != 1 {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            format!("info() takes 1 argument, got {}", args.len()),
        ));
    }
    match args.first() {
        Some(Value::Sound { sample, .. }) => {
            let info = analysis::analyze(sample);
            let key_str = info
                .key
                .as_ref()
                .map_or_else(|| "unknown".to_string(), ToString::to_string);
            let bpm_str = info
                .bpm
                .map_or_else(|| "unknown".to_string(), |b| format!("{b:.1}"));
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
        Some(other) => Err(DoniError::new(
            ErrorKind::Runtime,
            format!("info() expected Sound, got {}", other.type_name()),
        )),
        None => Err(DoniError::new(
            ErrorKind::Runtime,
            "info() requires a sound argument",
        )),
    }
}

fn eval_plugin_list(args: &[Value]) -> Result<Value, DoniError> {
    if !args.is_empty() {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            format!("plugin_list() takes 0 arguments, got {}", args.len()),
        ));
    }
    let paths = PluginLoader::discover();
    let names: Vec<String> = paths
        .iter()
        .filter_map(|p| {
            p.file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.strip_prefix("lib").unwrap_or(s).to_string())
        })
        .collect();
    Ok(Value::String(names.join(", ")))
}

fn eval_plugin_path(args: &[Value]) -> Result<Value, DoniError> {
    if args.len() != 1 {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            format!("plugin_path() takes 1 argument (name), got {}", args.len()),
        ));
    }
    let name = match args.first() {
        Some(Value::String(s)) => s,
        Some(other) => {
            return Err(DoniError::new(
                ErrorKind::Runtime,
                format!("plugin_path() expected string, got {}", other.type_name()),
            ));
        }
        None => {
            return Err(DoniError::new(
                ErrorKind::Runtime,
                "plugin_path() requires a name argument",
            ));
        }
    };

    let paths = PluginLoader::discover();
    let found = paths.iter().find(|p| {
        p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| {
            let stem = s.strip_prefix("lib").unwrap_or(s);
            stem == name.as_str()
        })
    });

    match found {
        Some(path) => Ok(Value::String(path.display().to_string())),
        None => Err(DoniError::new(
            ErrorKind::Plugin,
            format!("plugin '{name}' not found in search paths"),
        )),
    }
}

#[cfg(test)]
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
    fn plugin_list_returns_string() {
        let result = call("plugin_list", &[], None).unwrap();
        assert!(matches!(result, Value::String(_)));
    }

    #[test]
    fn plugin_list_wrong_args_errors() {
        let result = call("plugin_list", &[Value::Int(1)], None);
        assert!(result.is_err());
    }

    #[test]
    fn plugin_path_missing_plugin_errors() {
        let result = call(
            "plugin_path",
            &[Value::String("nonexistent_plugin_xyz".to_string())],
            None,
        );
        assert!(result.is_err());
    }

    #[test]
    fn plugin_path_wrong_type_errors() {
        let result = call("plugin_path", &[Value::Int(1)], None);
        assert!(result.is_err());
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
        assert_eq!(n.len(), 4);
        assert!(n.contains(&"load"));
        assert!(n.contains(&"info"));
        assert!(n.contains(&"plugin_list"));
        assert!(n.contains(&"plugin_path"));
    }
}
