//! Math stdlib: abs, floor, ceil, round, min, max, clamp, trig functions,
//! and dB/linear conversions.
//!
//! All functions are pure (no side effects) and operate on floats.
//! Integer arguments are promoted to float automatically.

use crate::error::{DoniError, ErrorKind};
use crate::interpreter::Value;

/// Evaluate a stdlib math function call by name.
pub fn call(name: &str, args: &[Value]) -> Result<Value, DoniError> {
    match name {
        "abs" => unary_float(name, args, f64::abs),
        "floor" => unary_float(name, args, f64::floor),
        "ceil" => unary_float(name, args, f64::ceil),
        "round" => unary_float(name, args, f64::round),
        "min" => binary_float(name, args, f64::min),
        "max" => binary_float(name, args, f64::max),
        "clamp" => eval_clamp(args),
        "db_to_linear" => unary_float(name, args, db_to_linear),
        "linear_to_db" => unary_float(name, args, linear_to_db),
        "bpm_to_ms" => eval_bpm_to_ms(args),
        _ => Err(DoniError::new(
            ErrorKind::Runtime,
            format!("unknown math function '{name}'"),
        )),
    }
}

/// All math function names for registration.
pub fn names() -> &'static [&'static str] {
    &[
        "abs",
        "floor",
        "ceil",
        "round",
        "min",
        "max",
        "clamp",
        "db_to_linear",
        "linear_to_db",
        "bpm_to_ms",
    ]
}

fn extract_float(name: &str, args: &[Value], index: usize) -> Result<f64, DoniError> {
    // Callers check the argument count first, so `index` is always in range.
    args.get(index).and_then(Value::as_float).ok_or_else(|| {
        DoniError::new(
            ErrorKind::Runtime,
            format!(
                "{name}() expected numeric argument at position {index}, got {}",
                args.get(index).map_or("nothing", Value::type_name)
            ),
        )
    })
}

fn unary_float(name: &str, args: &[Value], f: fn(f64) -> f64) -> Result<Value, DoniError> {
    if args.len() != 1 {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            format!("{name}() takes 1 argument, got {}", args.len()),
        ));
    }
    let x = extract_float(name, args, 0)?;
    Ok(Value::Float(f(x)))
}

fn binary_float(name: &str, args: &[Value], f: fn(f64, f64) -> f64) -> Result<Value, DoniError> {
    if args.len() != 2 {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            format!("{name}() takes 2 arguments, got {}", args.len()),
        ));
    }
    let a = extract_float(name, args, 0)?;
    let b = extract_float(name, args, 1)?;
    Ok(Value::Float(f(a, b)))
}

fn eval_clamp(args: &[Value]) -> Result<Value, DoniError> {
    if args.len() != 3 {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            format!(
                "clamp() takes 3 arguments (value, min, max), got {}",
                args.len()
            ),
        ));
    }
    let val = extract_float("clamp", args, 0)?;
    let lo = extract_float("clamp", args, 1)?;
    let hi = extract_float("clamp", args, 2)?;
    // `f64::clamp` panics on an inverted or NaN range.
    if lo.is_nan() || hi.is_nan() || lo > hi {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            format!("clamp() needs min <= max, got min {lo} and max {hi}"),
        ));
    }
    Ok(Value::Float(val.clamp(lo, hi)))
}

fn db_to_linear(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

fn linear_to_db(linear: f64) -> f64 {
    if linear <= 0.0 {
        return f64::NEG_INFINITY;
    }
    linear.log10() * 20.0
}

fn eval_bpm_to_ms(args: &[Value]) -> Result<Value, DoniError> {
    if args.len() != 2 {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            format!(
                "bpm_to_ms() takes 2 arguments (bpm, beats), got {}",
                args.len()
            ),
        ));
    }
    let bpm = extract_float("bpm_to_ms", args, 0)?;
    let beats = extract_float("bpm_to_ms", args, 1)?;
    if bpm <= 0.0 {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            "bpm_to_ms() requires positive BPM",
        ));
    }
    let ms_per_beat = 60_000.0 / bpm;
    Ok(Value::Float(ms_per_beat * beats))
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

    fn float_val(v: f64) -> Value {
        Value::Float(v)
    }

    fn assert_float_eq(result: &Value, expected: f64) {
        match result {
            Value::Float(f) => assert!((f - expected).abs() < 1e-6, "expected {expected}, got {f}"),
            other => panic!("expected Float, got {}", other.type_name()),
        }
    }

    #[test]
    fn abs_positive() {
        let result = call("abs", &[float_val(-3.5)]).unwrap();
        assert_float_eq(&result, 3.5);
    }

    #[test]
    fn abs_zero() {
        let result = call("abs", &[float_val(0.0)]).unwrap();
        assert_float_eq(&result, 0.0);
    }

    #[test]
    fn floor_rounds_down() {
        let result = call("floor", &[float_val(3.7)]).unwrap();
        assert_float_eq(&result, 3.0);
    }

    #[test]
    fn ceil_rounds_up() {
        let result = call("ceil", &[float_val(3.2)]).unwrap();
        assert_float_eq(&result, 4.0);
    }

    #[test]
    fn round_half() {
        let result = call("round", &[float_val(2.5)]).unwrap();
        assert_float_eq(&result, 3.0);
    }

    #[test]
    fn min_two_values() {
        let result = call("min", &[float_val(5.0), float_val(3.0)]).unwrap();
        assert_float_eq(&result, 3.0);
    }

    #[test]
    fn max_two_values() {
        let result = call("max", &[float_val(5.0), float_val(3.0)]).unwrap();
        assert_float_eq(&result, 5.0);
    }

    #[test]
    fn clamp_within_range() {
        let result = call("clamp", &[float_val(5.0), float_val(0.0), float_val(10.0)]).unwrap();
        assert_float_eq(&result, 5.0);
    }

    #[test]
    fn clamp_below_min() {
        let result = call("clamp", &[float_val(-1.0), float_val(0.0), float_val(10.0)]).unwrap();
        assert_float_eq(&result, 0.0);
    }

    #[test]
    fn clamp_above_max() {
        let result = call("clamp", &[float_val(15.0), float_val(0.0), float_val(10.0)]).unwrap();
        assert_float_eq(&result, 10.0);
    }

    #[test]
    fn db_to_linear_zero_db() {
        let result = call("db_to_linear", &[float_val(0.0)]).unwrap();
        assert_float_eq(&result, 1.0);
    }

    #[test]
    fn db_to_linear_minus_6() {
        let result = call("db_to_linear", &[float_val(-6.0)]).unwrap();
        // -6 dB ≈ 0.5012
        if let Value::Float(f) = result {
            assert!((f - 0.5012).abs() < 0.001, "expected ~0.5012, got {f}");
        }
    }

    #[test]
    fn linear_to_db_unity() {
        let result = call("linear_to_db", &[float_val(1.0)]).unwrap();
        assert_float_eq(&result, 0.0);
    }

    #[test]
    fn linear_to_db_zero() {
        let result = call("linear_to_db", &[float_val(0.0)]).unwrap();
        if let Value::Float(f) = result {
            assert!(f.is_infinite() && f.is_sign_negative());
        }
    }

    #[test]
    fn bpm_to_ms_quarter_note() {
        // 120 BPM, 1 beat = 500ms
        let result = call("bpm_to_ms", &[float_val(120.0), float_val(1.0)]).unwrap();
        assert_float_eq(&result, 500.0);
    }

    #[test]
    fn bpm_to_ms_half_note() {
        // 120 BPM, 2 beats = 1000ms
        let result = call("bpm_to_ms", &[float_val(120.0), float_val(2.0)]).unwrap();
        assert_float_eq(&result, 1000.0);
    }

    #[test]
    fn bpm_to_ms_zero_bpm_errors() {
        let result = call("bpm_to_ms", &[float_val(0.0), float_val(1.0)]);
        assert!(result.is_err());
    }

    #[test]
    fn wrong_arg_count_errors() {
        assert!(call("abs", &[]).is_err());
        assert!(call("abs", &[float_val(1.0), float_val(2.0)]).is_err());
        assert!(call("min", &[float_val(1.0)]).is_err());
        assert!(call("clamp", &[float_val(1.0), float_val(2.0)]).is_err());
    }

    #[test]
    fn non_numeric_arg_errors() {
        let result = call("abs", &[Value::String("x".to_string())]);
        assert!(result.is_err());
    }

    #[test]
    fn unknown_function_errors() {
        let result = call("sqrt", &[float_val(4.0)]);
        assert!(result.is_err());
    }

    #[test]
    fn int_coercion() {
        let result = call("abs", &[Value::Int(-5)]).unwrap();
        assert_float_eq(&result, 5.0);
    }

    #[test]
    fn names_contains_all() {
        let n = names();
        assert_eq!(n.len(), 10);
        assert!(n.contains(&"abs"));
        assert!(n.contains(&"bpm_to_ms"));
        assert!(n.contains(&"db_to_linear"));
    }

    #[test]
    fn clamp_with_inverted_range_is_an_error() {
        let err = call(
            "clamp",
            &[Value::Float(1.0), Value::Float(5.0), Value::Float(2.0)],
        )
        .unwrap_err();
        assert!(err.message.contains("min <= max"));
        assert!(
            call(
                "clamp",
                &[Value::Float(1.0), Value::Float(f64::NAN), Value::Float(2.0)]
            )
            .is_err()
        );
        assert!(
            call(
                "clamp",
                &[Value::Float(1.0), Value::Float(0.0), Value::Float(f64::NAN)]
            )
            .is_err()
        );
    }

    #[test]
    fn bpm_to_ms_with_wrong_arity_is_an_error() {
        let err = call("bpm_to_ms", &[Value::Float(120.0)]).unwrap_err();
        assert!(err.message.contains("takes 2 arguments"));
    }

    #[test]
    fn extract_float_reports_missing_argument() {
        let err = extract_float("f", &[], 0).unwrap_err();
        assert!(err.message.contains("got nothing"));
    }
}
