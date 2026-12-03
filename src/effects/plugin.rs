use crate::error::{DoniError, ErrorKind};
use libloading::{Library, Symbol};
use std::ffi::{CString, OsStr};
use std::path::{Path, PathBuf};

type CreateFn = unsafe extern "C" fn() -> *mut std::ffi::c_void;
type DestroyFn = unsafe extern "C" fn(*mut std::ffi::c_void);
type ProcessFn = unsafe extern "C" fn(*mut std::ffi::c_void, *const f32, *mut f32, usize);
type SetParamFn = unsafe extern "C" fn(*mut std::ffi::c_void, *const std::ffi::c_char, f32);

pub struct EffectPlugin {
    #[allow(dead_code)]
    _library: Library,
    instance: *mut std::ffi::c_void,
    destroy_fn: DestroyFn,
    process_fn: ProcessFn,
    set_param_fn: SetParamFn,
}

impl std::fmt::Debug for EffectPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectPlugin")
            .field("instance", &self.instance)
            .finish_non_exhaustive()
    }
}

// Plugin instance is managed by C++ code with explicit lifecycle
unsafe impl Send for EffectPlugin {}

impl EffectPlugin {
    /// Process audio buffer through this effect.
    pub fn process(&self, input: &[f32], output: &mut [f32]) {
        assert_eq!(
            input.len(),
            output.len(),
            "input and output buffer size mismatch"
        );
        // SAFETY: instance was created by the plugin's create function,
        // process_fn is loaded from the same library, and buffer pointers
        // are valid for their stated lengths
        unsafe {
            (self.process_fn)(
                self.instance,
                input.as_ptr(),
                output.as_mut_ptr(),
                input.len(),
            );
        }
    }

    /// Set a named parameter on this effect.
    pub fn set_param(&self, name: &str, value: f32) -> Result<(), DoniError> {
        let c_name = CString::new(name).map_err(|_| {
            DoniError::new(ErrorKind::Plugin, format!("invalid parameter name: {name}"))
        })?;
        // SAFETY: instance is valid, c_name is null-terminated
        unsafe {
            (self.set_param_fn)(self.instance, c_name.as_ptr(), value);
        }
        Ok(())
    }
}

impl Drop for EffectPlugin {
    fn drop(&mut self) {
        // SAFETY: instance was created by the plugin and must be destroyed by it
        unsafe {
            (self.destroy_fn)(self.instance);
        }
    }
}

#[derive(Debug)]
pub struct PluginLoader;

impl PluginLoader {
    /// Load effect plugin from shared library path.
    pub fn load(path: &Path) -> Result<EffectPlugin, DoniError> {
        // SAFETY: loading a dynamic library — caller must ensure the .so/.dylib
        // is a valid doni effect plugin
        let library = unsafe { Library::new(path) }.map_err(|e| {
            DoniError::new(
                ErrorKind::Plugin,
                format!("failed to load plugin '{}': {e}", path.display()),
            )
        })?;

        // SAFETY: we load known symbol names with known signatures from doni plugins
        unsafe {
            let create: Symbol<'_, CreateFn> = library.get(b"doni_effect_create").map_err(|e| {
                DoniError::new(
                    ErrorKind::Plugin,
                    format!("missing doni_effect_create: {e}"),
                )
            })?;
            let destroy: Symbol<'_, DestroyFn> =
                library.get(b"doni_effect_destroy").map_err(|e| {
                    DoniError::new(
                        ErrorKind::Plugin,
                        format!("missing doni_effect_destroy: {e}"),
                    )
                })?;
            let process: Symbol<'_, ProcessFn> =
                library.get(b"doni_effect_process").map_err(|e| {
                    DoniError::new(
                        ErrorKind::Plugin,
                        format!("missing doni_effect_process: {e}"),
                    )
                })?;
            let set_param: Symbol<'_, SetParamFn> =
                library.get(b"doni_effect_set_param").map_err(|e| {
                    DoniError::new(
                        ErrorKind::Plugin,
                        format!("missing doni_effect_set_param: {e}"),
                    )
                })?;

            let destroy_fn = *destroy;
            let process_fn = *process;
            let set_param_fn = *set_param;

            let instance = create();
            if instance.is_null() {
                return Err(DoniError::new(
                    ErrorKind::Plugin,
                    "plugin create returned null",
                ));
            }

            Ok(EffectPlugin {
                _library: library,
                instance,
                destroy_fn,
                process_fn,
                set_param_fn,
            })
        }
    }

    /// Discover plugins from default paths and `DONI_PLUGIN_PATH` env var.
    pub fn discover() -> Vec<PathBuf> {
        let home = dirs_path();
        let plugin_path = std::env::var_os("DONI_PLUGIN_PATH");
        discover_in(home.as_deref(), plugin_path.as_deref())
    }
}

/// Plugins in `<home>/.doni/plugins` followed by each directory of
/// `plugin_path` (`:`-separated, `;` on Windows). Missing directories are
/// skipped.
fn discover_in(home: Option<&Path>, plugin_path: Option<&OsStr>) -> Vec<PathBuf> {
    let default_dir = home.map(|h| h.join(".doni").join("plugins"));
    let extra = plugin_path.into_iter().flat_map(std::env::split_paths);

    let mut paths = Vec::new();
    for dir in default_dir.into_iter().chain(extra) {
        collect_plugins(&dir, &mut paths);
    }
    paths
}

fn dirs_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn collect_plugins(dir: &Path, paths: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(ext) = path.extension()
            && (ext == "so" || ext == "dylib" || ext == "dll")
        {
            paths.push(path);
        }
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::print_stdout,
    clippy::semicolon_inside_block
)]
mod tests {
    use super::*;

    #[test]
    fn load_nonexistent_plugin_returns_error() {
        let result = PluginLoader::load(Path::new("/nonexistent/plugin.so"));
        assert!(result.is_err());
    }

    #[test]
    fn discover_returns_vec() {
        let plugins = PluginLoader::discover();
        // May be empty, but should not panic
        assert!(plugins.len() < 10000);
    }

    #[test]
    fn collect_plugins_from_empty_dir() {
        let dir = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        collect_plugins(dir.path(), &mut paths);
        assert_eq!(paths.len(), 0);
    }

    #[test]
    fn collect_plugins_finds_so_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("reverb.so"), b"fake").unwrap();
        std::fs::write(dir.path().join("delay.dylib"), b"fake").unwrap();
        std::fs::write(dir.path().join("readme.txt"), b"not a plugin").unwrap();

        let mut paths = Vec::new();
        collect_plugins(dir.path(), &mut paths);
        assert_eq!(paths.len(), 2);
    }

    #[test]
    fn collect_plugins_ignores_nonexistent_dir() {
        let mut paths = Vec::new();
        collect_plugins(Path::new("/nonexistent/dir"), &mut paths);
        assert_eq!(paths.len(), 0);
    }

    #[test]
    fn collect_plugins_finds_dll_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("effect.dll"), b"fake").unwrap();
        let mut paths = Vec::new();
        collect_plugins(dir.path(), &mut paths);
        assert_eq!(paths.len(), 1);
    }

    #[test]
    fn discover_with_plugin_path_env() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("test.so"), b"fake").unwrap();
        let old = std::env::var("DONI_PLUGIN_PATH").ok();
        unsafe { std::env::set_var("DONI_PLUGIN_PATH", dir.path().to_str().unwrap()) };
        let plugins = PluginLoader::discover();
        assert!(
            plugins
                .iter()
                .any(|p| p.extension().is_some_and(|e| e == "so"))
        );
        match old {
            Some(v) => unsafe { std::env::set_var("DONI_PLUGIN_PATH", v) },
            None => unsafe { std::env::remove_var("DONI_PLUGIN_PATH") },
        }
    }

    fn build_test_plugin() -> PathBuf {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let c_src = manifest_dir.join("tests/fixtures/test_effect.c");
        let out_dir = tempfile::tempdir().unwrap().keep();
        let so_path = out_dir.join("libtest_effect.so");

        let status = std::process::Command::new("cc")
            .args([
                "-shared",
                "-fPIC",
                "-o",
                so_path.to_str().unwrap(),
                c_src.to_str().unwrap(),
            ])
            .status()
            .expect("cc compiler needed for test");
        assert!(status.success(), "failed to compile test plugin");
        so_path
    }

    #[test]
    fn load_and_process_test_plugin() {
        let so_path = build_test_plugin();
        let plugin = PluginLoader::load(&so_path).expect("load test plugin");

        let input = [0.5_f32, -0.3, 1.0, 0.0];
        let mut output = [0.0_f32; 4];
        plugin.process(&input, &mut output);

        assert!((output[0] - 0.5).abs() < f32::EPSILON);
        assert!((output[1] - (-0.3)).abs() < f32::EPSILON);
    }

    #[test]
    fn plugin_set_param_and_process() {
        let so_path = build_test_plugin();
        let plugin = PluginLoader::load(&so_path).expect("load test plugin");

        plugin.set_param("gain", 0.5).expect("set gain");

        let input = [1.0_f32; 4];
        let mut output = [0.0_f32; 4];
        plugin.process(&input, &mut output);
        assert!((output[0] - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn plugin_set_param_nul_byte_error() {
        let so_path = build_test_plugin();
        let plugin = PluginLoader::load(&so_path).expect("load test plugin");
        let result = plugin.set_param("bad\0name", 1.0);
        assert!(result.is_err());
    }

    #[test]
    #[should_panic(expected = "input and output buffer size mismatch")]
    fn plugin_process_mismatched_buffers() {
        let so_path = build_test_plugin();
        let plugin = PluginLoader::load(&so_path).expect("load test plugin");
        let input = [1.0_f32; 4];
        let mut output = [0.0_f32; 2];
        plugin.process(&input, &mut output);
    }

    #[test]
    fn load_invalid_so_returns_error() {
        let dir = tempfile::tempdir().unwrap();
        let fake_so = dir.path().join("not_a_plugin.so");
        std::fs::write(&fake_so, b"not a real shared library").unwrap();
        let result = PluginLoader::load(&fake_so);
        assert!(result.is_err());
    }

    fn build_c_plugin(c_file: &str) -> PathBuf {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let c_src = manifest_dir.join(format!("tests/fixtures/{c_file}"));
        let out_dir = tempfile::tempdir().unwrap().keep();
        let so_path = out_dir.join(format!("lib{c_file}.so"));

        let status = std::process::Command::new("cc")
            .args([
                "-shared",
                "-fPIC",
                "-o",
                so_path.to_str().unwrap(),
                c_src.to_str().unwrap(),
            ])
            .status()
            .expect("cc compiler needed for test");
        assert!(status.success(), "failed to compile {c_file}");
        so_path
    }

    #[test]
    fn load_plugin_null_create_returns_error() {
        let so_path = build_c_plugin("test_effect_null.c");
        let result = PluginLoader::load(&so_path);
        assert!(result.is_err());
        let err_msg = format!("{}", result.unwrap_err());
        assert!(err_msg.contains("null"));
    }

    #[test]
    fn load_plugin_missing_create_symbol() {
        let so_path = build_c_plugin("test_effect_missing_create.c");
        let result = PluginLoader::load(&so_path);
        assert!(result.is_err());
        let err_msg = format!("{}", result.unwrap_err());
        assert!(err_msg.contains("doni_effect_create"));
    }

    #[test]
    fn load_plugin_missing_destroy_symbol() {
        let so_path = build_c_plugin("test_effect_missing_destroy.c");
        let result = PluginLoader::load(&so_path);
        assert!(result.is_err());
        let err_msg = format!("{}", result.unwrap_err());
        assert!(err_msg.contains("doni_effect_destroy"));
    }

    #[test]
    fn load_plugin_missing_process_symbol() {
        let so_path = build_c_plugin("test_effect_missing_process.c");
        let result = PluginLoader::load(&so_path);
        assert!(result.is_err());
        let err_msg = format!("{}", result.unwrap_err());
        assert!(err_msg.contains("doni_effect_process"));
    }

    #[test]
    fn load_plugin_missing_set_param_symbol() {
        let so_path = build_c_plugin("test_effect_missing_set_param.c");
        let result = PluginLoader::load(&so_path);
        assert!(result.is_err());
        let err_msg = format!("{}", result.unwrap_err());
        assert!(err_msg.contains("doni_effect_set_param"));
    }

    #[test]
    fn plugin_debug_format() {
        let so_path = build_test_plugin();
        let plugin = PluginLoader::load(&so_path).expect("load test plugin");
        let debug = format!("{plugin:?}");
        assert!(debug.contains("EffectPlugin"));
    }

    #[test]
    fn discover_default_plugin_dir() {
        let dir = tempfile::tempdir().unwrap();
        let plugin_dir = dir.path().join(".doni").join("plugins");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(plugin_dir.join("test.so"), b"fake").unwrap();

        let old_home = std::env::var("HOME").ok();
        unsafe { std::env::set_var("HOME", dir.path()) };
        let old_plugin = std::env::var("DONI_PLUGIN_PATH").ok();
        unsafe { std::env::remove_var("DONI_PLUGIN_PATH") };

        let plugins = PluginLoader::discover();
        assert!(
            plugins
                .iter()
                .any(|p| p.extension().is_some_and(|e| e == "so"))
        );

        match old_home {
            Some(v) => unsafe { std::env::set_var("HOME", v) },
            None => unsafe { std::env::remove_var("HOME") },
        }
        match old_plugin {
            Some(v) => unsafe { std::env::set_var("DONI_PLUGIN_PATH", v) },
            None => unsafe { std::env::remove_var("DONI_PLUGIN_PATH") },
        }
    }

    #[test]
    fn collect_plugins_from_multiple_dirs() {
        // Tests the core logic of scanning multiple dirs (what discover does
        // with DONI_PLUGIN_PATH entries) without touching env vars.
        let dir1 = tempfile::tempdir().unwrap();
        let dir2 = tempfile::tempdir().unwrap();
        std::fs::write(dir1.path().join("effect1.so"), b"fake").unwrap();
        std::fs::write(dir2.path().join("effect2.dylib"), b"fake").unwrap();

        let mut paths = Vec::new();
        collect_plugins(dir1.path(), &mut paths);
        collect_plugins(dir2.path(), &mut paths);
        assert_eq!(paths.len(), 2);
        assert!(
            paths
                .iter()
                .any(|p| p.file_name().is_some_and(|n| n == "effect1.so"))
        );
        assert!(
            paths
                .iter()
                .any(|p| p.file_name().is_some_and(|n| n == "effect2.dylib"))
        );
    }

    #[test]
    fn collect_plugins_mixed_valid_invalid_dirs() {
        // Nonexistent dir followed by valid dir — only valid yields results
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("good.so"), b"fake").unwrap();

        let mut paths = Vec::new();
        collect_plugins(Path::new("/nonexistent_plugin_dir"), &mut paths);
        collect_plugins(dir.path(), &mut paths);
        assert_eq!(paths.len(), 1);
        assert!(paths[0].file_name().is_some_and(|n| n == "good.so"));
    }

    #[test]
    fn dirs_path_returns_some_when_home_set() {
        // dirs_path reads HOME — if it's set (which it is in normal test
        // environments), it returns Some.
        if std::env::var_os("HOME").is_some() {
            assert!(dirs_path().is_some());
        }
    }

    #[test]
    fn collect_plugins_ignores_non_plugin_extensions() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("readme.md"), b"docs").unwrap();
        std::fs::write(dir.path().join("config.toml"), b"cfg").unwrap();
        std::fs::write(dir.path().join("lib.a"), b"static").unwrap();
        std::fs::write(dir.path().join("good.so"), b"fake").unwrap();

        let mut paths = Vec::new();
        collect_plugins(dir.path(), &mut paths);
        assert_eq!(paths.len(), 1);
    }

    #[test]
    fn plugin_loader_debug_format() {
        let loader = PluginLoader;
        let debug = format!("{loader:?}");
        assert!(debug.contains("PluginLoader"));
    }

    #[test]
    fn load_error_message_contains_path() {
        let result = PluginLoader::load(Path::new("/no/such/plugin.so"));
        let err = result.unwrap_err();
        assert_eq!(err.kind, ErrorKind::Plugin);
        assert!(err.message.contains("/no/such/plugin.so"));
    }

    #[test]
    fn discover_in_reads_home_and_extra_dirs() {
        let home = tempfile::tempdir().unwrap();
        let default_dir = home.path().join(".doni").join("plugins");
        std::fs::create_dir_all(&default_dir).unwrap();
        std::fs::write(default_dir.join("a.so"), b"").unwrap();

        let extra = tempfile::tempdir().unwrap();
        std::fs::write(extra.path().join("b.dylib"), b"").unwrap();
        std::fs::write(extra.path().join("notes.txt"), b"").unwrap();

        let plugin_path =
            std::env::join_paths([Path::new("/nonexistent/doni"), extra.path()]).unwrap();
        let found = discover_in(Some(home.path()), Some(&plugin_path));
        let names: Vec<_> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.so", "b.dylib"]);
    }

    #[test]
    fn discover_in_without_any_dirs_is_empty() {
        assert_eq!(discover_in(None, None), Vec::<PathBuf>::new());
    }
}
