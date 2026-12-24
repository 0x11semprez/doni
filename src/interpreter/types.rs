//! Declared types: default values, checked conversions and container writes.

use crate::interpreter::value::Value;
use crate::parser::ast::DeclType;
use std::collections::VecDeque;

/// Name of a declared type as written in Doni source.
pub fn label(ty: &DeclType) -> String {
    match ty {
        DeclType::Auto => "auto".to_string(),
        DeclType::Int => "int".to_string(),
        DeclType::Float => "float".to_string(),
        DeclType::Double => "double".to_string(),
        DeclType::LLInt => "llint".to_string(),
        DeclType::LLFloat => "llfloat".to_string(),
        DeclType::String => "string".to_string(),
        DeclType::StringView => "string_view".to_string(),
        DeclType::Vector(elem) => format!("vector<{}>", label(elem)),
        DeclType::RingBuffer(elem, size) => format!("ring_buffer<{}, {size}>", label(elem)),
        DeclType::Buffer(elem, size) => format!("buffer<{}, {size}>", label(elem)),
    }
}

/// Value of a variable declared without initializer: empty or zero.
pub fn default_value(ty: &DeclType) -> Value {
    match ty {
        DeclType::Auto => Value::Void,
        DeclType::Int | DeclType::LLInt => Value::Int(0),
        DeclType::Float | DeclType::Double | DeclType::LLFloat => Value::Float(0.0),
        DeclType::String | DeclType::StringView => Value::String(String::new()),
        DeclType::Vector(_) => Value::Set {
            name: "vector".to_string(),
            items: Vec::new(),
        },
        DeclType::RingBuffer(_, capacity) => Value::RingBuffer {
            items: VecDeque::new(),
            capacity: *capacity,
        },
        DeclType::Buffer(_, capacity) => Value::Buffer {
            items: Vec::new(),
            capacity: *capacity,
        },
    }
}

/// Type that `auto` deduces from a value, if it has a primitive type.
pub fn deduce(value: &Value) -> Option<DeclType> {
    match value {
        Value::Int(i) if i32::try_from(*i).is_ok() => Some(DeclType::Int),
        Value::Int(_) => Some(DeclType::LLInt),
        Value::Float(_) => Some(DeclType::Float),
        Value::String(_) => Some(DeclType::String),
        _ => None,
    }
}

/// Convert `value` to the declared type `ty`, or explain why it cannot.
///
/// An int widens to a floating type, a `float` keeps f32 precision and
/// an integer out of range is an error, never a wrap-around.
pub fn convert(ty: &DeclType, value: Value) -> Result<Value, String> {
    let mismatch = |value: &Value| format!("cannot store {} in {}", value.type_name(), label(ty));
    match (ty, value) {
        (DeclType::Auto, value) => Ok(value),
        (DeclType::Int, Value::Int(i)) => i32::try_from(i)
            .map(|_| Value::Int(i))
            .map_err(|_| format!("{i} overflows int (32 bits)")),
        (DeclType::LLInt, Value::Int(i)) => Ok(Value::Int(i)),
        (DeclType::Float, Value::Int(i)) => Ok(Value::Float(f64::from(i as f32))),
        (DeclType::Float, Value::Float(f)) => {
            let narrow = f as f32;
            if narrow.is_infinite() && f.is_finite() {
                Err(format!("{f} overflows float (32 bits)"))
            } else {
                Ok(Value::Float(f64::from(narrow)))
            }
        }
        (DeclType::Double | DeclType::LLFloat, Value::Int(i)) => Ok(Value::Float(i as f64)),
        (DeclType::Double | DeclType::LLFloat, Value::Float(f)) => Ok(Value::Float(f)),
        (DeclType::String | DeclType::StringView, Value::String(s)) => Ok(Value::String(s)),
        (DeclType::Vector(elem), value) => {
            let items = convert_items(elem, items_of(&value).ok_or_else(|| mismatch(&value))?)?;
            Ok(Value::Set {
                name: "vector".to_string(),
                items,
            })
        }
        (DeclType::RingBuffer(elem, _), value) => {
            let items = convert_items(elem, items_of(&value).ok_or_else(|| mismatch(&value))?)?;
            let mut ring = default_value(ty);
            for item in items {
                push(&mut ring, item)?;
            }
            Ok(ring)
        }
        (DeclType::Buffer(elem, capacity), value) => {
            let items = convert_items(elem, items_of(&value).ok_or_else(|| mismatch(&value))?)?;
            if items.len() > *capacity {
                return Err(format!(
                    "{} elements do not fit in {}",
                    items.len(),
                    label(ty)
                ));
            }
            Ok(Value::Buffer {
                items,
                capacity: *capacity,
            })
        }
        (_, value) => Err(mismatch(&value)),
    }
}

/// Whether a value already has the shape of `ty`, without conversion.
pub fn matches(ty: &DeclType, value: &Value) -> bool {
    match ty {
        DeclType::Auto => true,
        DeclType::Int => matches!(value, Value::Int(i) if i32::try_from(*i).is_ok()),
        DeclType::LLInt => matches!(value, Value::Int(_)),
        DeclType::Float | DeclType::Double | DeclType::LLFloat => matches!(value, Value::Float(_)),
        DeclType::String | DeclType::StringView => matches!(value, Value::String(_)),
        DeclType::Vector(_) => matches!(value, Value::Set { .. }),
        DeclType::RingBuffer(..) => matches!(value, Value::RingBuffer { .. }),
        DeclType::Buffer(..) => matches!(value, Value::Buffer { .. }),
    }
}

/// Element type of a declared container type.
pub fn element(ty: &DeclType) -> Option<&DeclType> {
    match ty {
        DeclType::Vector(elem) | DeclType::RingBuffer(elem, _) | DeclType::Buffer(elem, _) => {
            Some(elem)
        }
        _ => None,
    }
}

/// Append `item` to a container.
///
/// A full `ring_buffer` drops its oldest element, a full `buffer` refuses.
pub fn push(container: &mut Value, item: Value) -> Result<(), String> {
    match container {
        Value::Set { items, .. } => {
            items.push(item);
            Ok(())
        }
        Value::RingBuffer { items, capacity } => {
            if items.len() >= *capacity {
                items.pop_front();
            }
            items.push_back(item);
            Ok(())
        }
        Value::Buffer { items, capacity } => {
            if items.len() >= *capacity {
                return Err(format!("buffer is full ({capacity} elements)"));
            }
            items.push(item);
            Ok(())
        }
        other => Err(format!("cannot push to {}", other.type_name())),
    }
}

fn items_of(value: &Value) -> Option<Vec<Value>> {
    match value {
        Value::Set { items, .. } | Value::Buffer { items, .. } => Some(items.clone()),
        Value::RingBuffer { items, .. } => Some(items.iter().cloned().collect()),
        _ => None,
    }
}

fn convert_items(elem: &DeclType, items: Vec<Value>) -> Result<Vec<Value>, String> {
    items.into_iter().map(|item| convert(elem, item)).collect()
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::float_cmp
)]
mod tests {
    use super::*;

    fn vector(elem: DeclType) -> DeclType {
        DeclType::Vector(Box::new(elem))
    }

    fn set(items: Vec<Value>) -> Value {
        Value::Set {
            name: "s".to_string(),
            items,
        }
    }

    fn float(v: &Value) -> f64 {
        v.as_float().unwrap()
    }

    #[test]
    fn labels() {
        assert_eq!(label(&DeclType::Auto), "auto");
        assert_eq!(label(&DeclType::LLFloat), "llfloat");
        assert_eq!(label(&DeclType::StringView), "string_view");
        assert_eq!(label(&vector(DeclType::Int)), "vector<int>");
        assert_eq!(
            label(&DeclType::RingBuffer(Box::new(DeclType::Float), 8)),
            "ring_buffer<float, 8>"
        );
        assert_eq!(
            label(&DeclType::Buffer(Box::new(DeclType::Double), 2)),
            "buffer<double, 2>"
        );
    }

    #[test]
    fn default_values() {
        assert!(matches!(default_value(&DeclType::Auto), Value::Void));
        assert!(matches!(default_value(&DeclType::Int), Value::Int(0)));
        assert!(matches!(default_value(&DeclType::LLInt), Value::Int(0)));
        for ty in [DeclType::Float, DeclType::Double, DeclType::LLFloat] {
            assert_eq!(float(&default_value(&ty)), 0.0);
        }
        for ty in [DeclType::String, DeclType::StringView] {
            assert_eq!(default_value(&ty).to_string(), "");
        }
        assert!(
            matches!(default_value(&vector(DeclType::Int)), Value::Set { items, .. } if items.is_empty())
        );
        assert!(matches!(
            default_value(&DeclType::RingBuffer(Box::new(DeclType::Int), 1024)),
            Value::RingBuffer { capacity: 1024, .. }
        ));
        assert!(matches!(
            default_value(&DeclType::Buffer(Box::new(DeclType::Int), 16)),
            Value::Buffer { capacity: 16, .. }
        ));
    }

    #[test]
    fn deduction() {
        assert_eq!(deduce(&Value::Int(42)), Some(DeclType::Int));
        assert_eq!(deduce(&Value::Int(i64::MAX)), Some(DeclType::LLInt));
        assert_eq!(deduce(&Value::Float(0.75)), Some(DeclType::Float));
        assert_eq!(
            deduce(&Value::String(String::new())),
            Some(DeclType::String)
        );
        assert_eq!(deduce(&Value::Void), None);
    }

    #[test]
    fn int_range_is_checked() {
        let max = i64::from(i32::MAX);
        assert!(matches!(convert(&DeclType::Int, Value::Int(max)), Ok(Value::Int(v)) if v == max));
        let err = convert(&DeclType::Int, Value::Int(max + 1)).unwrap_err();
        assert!(err.contains("overflows int"));
        assert!(convert(&DeclType::Int, Value::Int(i64::from(i32::MIN) - 1)).is_err());
        assert!(matches!(
            convert(&DeclType::LLInt, Value::Int(i64::MAX)),
            Ok(Value::Int(i64::MAX))
        ));
    }

    #[test]
    fn float_keeps_f32_precision_double_keeps_f64() {
        let f = convert(&DeclType::Float, Value::Float(0.1)).unwrap();
        assert_eq!(float(&f), f64::from(0.1_f32));
        assert_eq!(f.to_string(), "0.10000000149011612");
        let d = convert(&DeclType::Double, Value::Float(0.1)).unwrap();
        assert_eq!(d.to_string(), "0.1");
        let l = convert(&DeclType::LLFloat, Value::Float(0.1)).unwrap();
        assert_eq!(float(&l), 0.1);
        let err = convert(&DeclType::Float, Value::Float(1e300)).unwrap_err();
        assert!(err.contains("overflows float"));
        assert!(
            float(&convert(&DeclType::Float, Value::Float(f64::INFINITY)).unwrap()).is_infinite()
        );
    }

    #[test]
    fn int_widens_to_floating_types() {
        assert_eq!(
            float(&convert(&DeclType::Float, Value::Int(3)).unwrap()),
            3.0
        );
        assert_eq!(
            float(&convert(&DeclType::Double, Value::Int(3)).unwrap()),
            3.0
        );
        assert!(matches!(
            convert(&DeclType::Double, Value::Int(3)),
            Ok(Value::Float(_))
        ));
    }

    #[test]
    fn rejected_initializers() {
        let s = || Value::String("x".to_string());
        assert_eq!(
            convert(&DeclType::Int, s()).unwrap_err(),
            "cannot store String in int"
        );
        assert!(convert(&DeclType::Int, Value::Float(1.5)).is_err());
        assert!(convert(&DeclType::LLInt, Value::Float(1.5)).is_err());
        assert!(convert(&DeclType::Double, s()).is_err());
        assert!(convert(&DeclType::String, Value::Int(1)).is_err());
        assert!(convert(&vector(DeclType::Int), Value::Int(1)).is_err());
        assert!(
            convert(
                &DeclType::RingBuffer(Box::new(DeclType::Int), 2),
                Value::Int(1)
            )
            .is_err()
        );
        assert!(convert(&DeclType::Buffer(Box::new(DeclType::Int), 2), Value::Int(1)).is_err());
        assert!(convert(&vector(DeclType::Int), set(vec![s()])).is_err());
    }

    #[test]
    fn accepted_initializers() {
        assert!(matches!(
            convert(&DeclType::Auto, Value::Void),
            Ok(Value::Void)
        ));
        assert_eq!(
            convert(&DeclType::StringView, Value::String("x".to_string()))
                .unwrap()
                .to_string(),
            "x"
        );
        let v = convert(&vector(DeclType::Double), set(vec![Value::Int(1)])).unwrap();
        assert!(matches!(&v, Value::Set { items, .. } if matches!(items[0], Value::Float(_))));
    }

    #[test]
    fn containers_convert_between_each_other() {
        let rb_ty = DeclType::RingBuffer(Box::new(DeclType::Int), 2);
        let rb = convert(
            &rb_ty,
            set(vec![Value::Int(1), Value::Int(2), Value::Int(3)]),
        )
        .unwrap();
        assert_eq!(rb.to_string(), "[2, 3]");
        let buf_ty = DeclType::Buffer(Box::new(DeclType::Int), 2);
        let buf = convert(&buf_ty, rb).unwrap();
        assert_eq!(buf.to_string(), "[2, 3]");
        let v = convert(&vector(DeclType::Int), buf).unwrap();
        assert!(matches!(v, Value::Set { .. }));
        let err = convert(
            &buf_ty,
            set(vec![Value::Int(1), Value::Int(2), Value::Int(3)]),
        )
        .unwrap_err();
        assert!(err.contains("3 elements do not fit in buffer<int, 2>"));
    }

    #[test]
    fn shape_matching() {
        assert!(matches(&DeclType::Auto, &Value::Void));
        assert!(matches(&DeclType::Int, &Value::Int(1)));
        assert!(!matches(&DeclType::Int, &Value::Float(1.0)));
        assert!(matches(&DeclType::Double, &Value::Float(1.0)));
        assert!(matches(&DeclType::String, &Value::String(String::new())));
        assert!(matches(&vector(DeclType::Int), &set(vec![])));
        let rb = DeclType::RingBuffer(Box::new(DeclType::Int), 2);
        assert!(matches(&rb, &default_value(&rb)));
        let buf = DeclType::Buffer(Box::new(DeclType::Int), 2);
        assert!(matches(&buf, &default_value(&buf)));
        assert!(!matches(&buf, &Value::Int(1)));
    }

    #[test]
    fn matches_int_validates_i32_range() {
        assert!(matches(&DeclType::Int, &Value::Int(i64::from(i32::MAX))));
        assert!(matches(&DeclType::Int, &Value::Int(i64::from(i32::MIN))));
        assert!(!matches(
            &DeclType::Int,
            &Value::Int(i64::from(i32::MAX) + 1)
        ));
        assert!(!matches(
            &DeclType::Int,
            &Value::Int(i64::from(i32::MIN) - 1)
        ));
        assert!(!matches(&DeclType::Int, &Value::Int(i64::MAX)));
        assert!(!matches(&DeclType::Int, &Value::Int(i64::MIN)));
    }

    #[test]
    fn matches_llint_accepts_full_range() {
        assert!(matches(&DeclType::LLInt, &Value::Int(i64::MAX)));
        assert!(matches(&DeclType::LLInt, &Value::Int(i64::MIN)));
        assert!(matches(&DeclType::LLInt, &Value::Int(0)));
    }

    #[test]
    fn ring_buffer_overwrites_oldest() {
        let ty = DeclType::RingBuffer(Box::new(DeclType::Int), 3);
        let mut rb = default_value(&ty);
        for i in 1..=5 {
            push(&mut rb, Value::Int(i)).unwrap();
        }
        assert_eq!(rb.to_string(), "[3, 4, 5]");
    }

    #[test]
    fn buffer_refuses_writes_past_the_end() {
        let ty = DeclType::Buffer(Box::new(DeclType::Int), 2);
        let mut buf = default_value(&ty);
        push(&mut buf, Value::Int(1)).unwrap();
        push(&mut buf, Value::Int(2)).unwrap();
        let err = push(&mut buf, Value::Int(3)).unwrap_err();
        assert_eq!(err, "buffer is full (2 elements)");
    }

    #[test]
    fn vector_grows_and_push_converts() {
        let ty = vector(DeclType::Float);
        let mut v = default_value(&ty);
        for _ in 0..2000 {
            push(&mut v, Value::Int(1)).unwrap();
        }
        assert!(matches!(&v, Value::Set { items, .. } if items.len() == 2000));
        push(&mut v, Value::String("x".to_string())).unwrap();
    }

    #[test]
    fn push_on_scalar_errors() {
        let mut v = Value::Int(1);
        assert_eq!(
            push(&mut v, Value::Int(2)).unwrap_err(),
            "cannot push to Int"
        );
        assert!(element(&DeclType::Int).is_none());
    }
}
