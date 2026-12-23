//! Runtime values for the Doni interpreter.
//!
//! Every variable binding and expression result is a [`Value`]. Values
//! are cheaply cloneable: audio samples are `Arc`-shared so cloning a
//! Sound does not duplicate the PCM data.

use crate::sample::Sample;
use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;

/// Runtime value in the Doni interpreter.
#[derive(Debug, Clone)]
pub enum Value {
    /// Loaded audio sample with a unique ID for the audio engine.
    Sound {
        sample: Arc<Sample>,
        data_arc: Arc<Vec<f32>>,
        id: u64,
        name: String,
    },
    /// Skit (composition of sounds) — placeholder for future expansion.
    Skit { name: String },
    /// Set (collection) — placeholder for future expansion.
    Set { name: String, items: Vec<Self> },
    /// Integer value.
    Int(i64),
    /// Floating-point value.
    Float(f64),
    /// String value.
    String(String),
    /// Unit/void — returned from statements with no value.
    Void,
    /// Boolean, produced by comparisons and logic operators.
    Bool(bool),
    /// Fixed-size circular buffer: a write when full drops the oldest element.
    RingBuffer {
        items: VecDeque<Self>,
        capacity: usize,
    },
    /// Fixed-size block: a write past the end is an error.
    Buffer { items: Vec<Self>, capacity: usize },
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Sound { .. } => "Sound",
            Self::Skit { .. } => "Skit",
            Self::Set { .. } => "Set",
            Self::Int(_) => "Int",
            Self::Float(_) => "Float",
            Self::String(_) => "String",
            Self::Void => "Void",
            Self::Bool(_) => "Bool",
            Self::RingBuffer { .. } => "RingBuffer",
            Self::Buffer { .. } => "Buffer",
        }
    }

    /// Extract float value, coercing from int if needed.
    pub fn as_float(&self) -> Option<f64> {
        match self {
            Self::Float(f) => Some(*f),
            Self::Int(i) => Some(*i as f64),
            _ => None,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sound { name, id, .. } => write!(f, "Sound({name}, id={id})"),
            Self::Skit { name } => write!(f, "Skit({name})"),
            Self::Set { name, items } => write!(f, "Set({name}, len={})", items.len()),
            Self::Int(v) => write!(f, "{v}"),
            Self::Float(v) => write!(f, "{v}"),
            Self::String(s) => write!(f, "{s}"),
            Self::Void => write!(f, "void"),
            Self::Bool(b) => write!(f, "{b}"),
            Self::RingBuffer { items, .. } => write_items(f, items.iter()),
            Self::Buffer { items, .. } => write_items(f, items.iter()),
        }
    }
}

fn write_items<'a>(
    f: &mut fmt::Formatter<'_>,
    items: impl Iterator<Item = &'a Value>,
) -> fmt::Result {
    write!(f, "[")?;
    for (i, item) in items.enumerate() {
        if i > 0 {
            write!(f, ", ")?;
        }
        write!(f, "{item}")?;
    }
    write!(f, "]")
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
    fn value_type_names() {
        assert_eq!(Value::Int(0).type_name(), "Int");
        assert_eq!(Value::Float(0.0).type_name(), "Float");
        assert_eq!(Value::String(String::new()).type_name(), "String");
        assert_eq!(Value::Void.type_name(), "Void");
        assert_eq!(
            Value::Skit {
                name: "s".to_string()
            }
            .type_name(),
            "Skit"
        );
        assert_eq!(
            Value::Set {
                name: "s".to_string(),
                items: vec![]
            }
            .type_name(),
            "Set"
        );
    }

    #[test]
    fn value_display() {
        assert_eq!(format!("{}", Value::Int(42)), "42");
        assert_eq!(format!("{}", Value::Float(2.72)), "2.72");
        assert_eq!(format!("{}", Value::String("hi".to_string())), "hi");
        assert_eq!(format!("{}", Value::Void), "void");
    }

    #[test]
    fn value_as_float() {
        assert!((Value::Float(1.5).as_float().unwrap() - 1.5).abs() < f64::EPSILON);
        assert!((Value::Int(3).as_float().unwrap() - 3.0).abs() < f64::EPSILON);
        assert!(Value::String("x".to_string()).as_float().is_none());
        assert!(Value::Void.as_float().is_none());
    }

    #[test]
    fn sound_display() {
        let sample = Arc::new(Sample {
            data: vec![],
            sample_rate: 44100,
            channels: 2,
            duration_secs: 0.0,
        });
        let val = Value::Sound {
            data_arc: Arc::new(sample.data.clone()),
            sample,
            id: 7,
            name: "drums".to_string(),
        };
        let s = format!("{val}");
        assert!(s.contains("drums"));
        assert!(s.contains('7'));
    }

    #[test]
    fn set_display() {
        let val = Value::Set {
            name: "my_set".to_string(),
            items: vec![Value::Int(1), Value::Int(2)],
        };
        let s = format!("{val}");
        assert!(s.contains("my_set"));
        assert!(s.contains("len=2"));
    }

    #[test]
    fn value_clone() {
        let v = Value::Int(42);
        #[allow(clippy::redundant_clone)]
        let v2 = v.clone();
        assert!(matches!(v2, Value::Int(42)));
    }

    #[test]
    fn sound_type_name() {
        let sample = Arc::new(Sample {
            data: vec![],
            sample_rate: 44100,
            channels: 1,
            duration_secs: 0.0,
        });
        let val = Value::Sound {
            data_arc: Arc::new(sample.data.clone()),
            sample,
            id: 1,
            name: "x".to_string(),
        };
        assert_eq!(val.type_name(), "Sound");
    }

    #[test]
    fn sound_clone_shares_data_arc() {
        let data = vec![1.0_f32, 2.0, 3.0];
        let data_arc = Arc::new(data.clone());
        let sample = Arc::new(Sample {
            data,
            sample_rate: 44100,
            channels: 1,
            duration_secs: 0.0,
        });
        let original = Value::Sound {
            data_arc: Arc::clone(&data_arc),
            sample: Arc::clone(&sample),
            id: 1,
            name: "test".to_string(),
        };
        #[allow(clippy::redundant_clone)]
        let cloned = original.clone();
        match (&original, &cloned) {
            (
                Value::Sound {
                    data_arc: a1,
                    sample: s1,
                    ..
                },
                Value::Sound {
                    data_arc: a2,
                    sample: s2,
                    ..
                },
            ) => {
                assert!(Arc::ptr_eq(a1, a2), "data_arc must share same allocation");
                assert!(Arc::ptr_eq(s1, s2), "sample Arc must share same allocation");
            }
            _ => panic!("both must be Sound"),
        }
    }

    #[test]
    fn sound_data_arc_matches_sample_data() {
        let data = vec![0.5_f32, -0.5, 0.25];
        let data_arc = Arc::new(data.clone());
        let sample = Arc::new(Sample {
            data,
            sample_rate: 48000,
            channels: 2,
            duration_secs: 1.0,
        });
        let val = Value::Sound {
            data_arc: Arc::clone(&data_arc),
            sample,
            id: 1,
            name: "t".to_string(),
        };
        match &val {
            Value::Sound {
                data_arc, sample, ..
            } => {
                assert_eq!(data_arc.as_ref(), &sample.data);
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn sound_data_arc_strong_count_on_clone() {
        let data_arc = Arc::new(vec![1.0_f32]);
        let sample = Arc::new(Sample {
            data: vec![1.0],
            sample_rate: 44100,
            channels: 1,
            duration_secs: 0.0,
        });
        let v1 = Value::Sound {
            data_arc: Arc::clone(&data_arc),
            sample,
            id: 1,
            name: "s".to_string(),
        };
        assert_eq!(Arc::strong_count(&data_arc), 2);
        #[allow(clippy::redundant_clone)]
        let _v2 = v1.clone();
        assert_eq!(Arc::strong_count(&data_arc), 3);
    }

    #[test]
    fn bool_value() {
        assert_eq!(Value::Bool(true).type_name(), "Bool");
        assert_eq!(Value::Bool(false).to_string(), "false");
    }

    #[test]
    fn skit_display() {
        let skit = Value::Skit {
            name: "beat".to_string(),
        };
        assert_eq!(skit.to_string(), "Skit(beat)");
    }

    #[test]
    fn container_type_names_and_display() {
        let rb = Value::RingBuffer {
            items: VecDeque::from(vec![Value::Int(1), Value::Int(2)]),
            capacity: 4,
        };
        assert_eq!(rb.type_name(), "RingBuffer");
        assert_eq!(rb.to_string(), "[1, 2]");
        let buf = Value::Buffer {
            items: vec![],
            capacity: 4,
        };
        assert_eq!(buf.type_name(), "Buffer");
        assert_eq!(buf.to_string(), "[]");
    }
}
