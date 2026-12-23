//! Standard library functions available to every Doni program.
//!
//! Split into two namespaces: `math` (abs, sqrt, sin, cos, etc.) and
//! `io` (load, save, info). The dispatcher tries math first, then I/O.

pub mod io;
pub mod math;

use crate::error::{DoniError, ErrorKind};
use crate::interpreter::Value;
use std::path::Path;

/// Dispatch a stdlib function call.
/// Checks math functions first, then I/O functions.
pub fn call_stdlib(
    name: &str,
    args: &[Value],
    base_dir: Option<&Path>,
) -> Result<Value, DoniError> {
    if math::names().contains(&name) {
        return math::call(name, args);
    }
    if io::names().contains(&name) {
        return io::call(name, args, base_dir);
    }
    Err(DoniError::new(
        ErrorKind::Runtime,
        format!("unknown stdlib function '{name}'"),
    ))
}

/// All stdlib function names (math + I/O).
pub fn all_names() -> Vec<&'static str> {
    let mut names = Vec::with_capacity(math::names().len() + io::names().len());
    names.extend_from_slice(math::names());
    names.extend_from_slice(io::names());
    names
}

/// Check if a function name is a known stdlib function.
pub fn is_stdlib(name: &str) -> bool {
    math::names().contains(&name) || io::names().contains(&name)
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

    #[test]
    fn dispatch_math_function() {
        let result = call_stdlib("abs", &[Value::Float(-3.0)], None).unwrap();
        assert!(matches!(result, Value::Float(f) if (f - 3.0).abs() < f64::EPSILON));
    }

    #[test]
    fn dispatch_io_function_error() {
        let result = call_stdlib("load", &[Value::String("/no/file".to_string())], None);
        assert!(result.is_err());
    }

    #[test]
    fn unknown_stdlib_errors() {
        let result = call_stdlib("foobar", &[], None);
        assert!(result.is_err());
    }

    #[test]
    fn is_stdlib_known() {
        assert!(is_stdlib("abs"));
        assert!(is_stdlib("load"));
        assert!(!is_stdlib("unknown_fn"));
    }

    #[test]
    fn all_names_complete() {
        let names = all_names();
        assert_eq!(names.len(), math::names().len() + io::names().len());
        for n in math::names() {
            assert!(names.contains(n));
        }
        for n in io::names() {
            assert!(names.contains(n));
        }
    }
}
