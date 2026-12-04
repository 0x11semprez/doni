use crate::error::{DoniError, ErrorKind};
use crate::interpreter::value::Value;
use std::collections::HashMap;

/// Scoped variable environment for the interpreter.
///
/// Supports nested scopes via a stack of hash maps. Variable lookup
/// walks from the innermost scope outward.
#[derive(Debug)]
pub struct Environment {
    scopes: Vec<HashMap<String, Value>>,
}

impl Environment {
    /// Create a new environment with a single global scope.
    pub fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
        }
    }

    /// Push a new scope (entering a block/for-loop).
    pub fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    /// Pop the innermost scope. Returns error if only the global scope remains.
    pub fn pop_scope(&mut self) -> Result<(), DoniError> {
        if self.scopes.len() <= 1 {
            return Err(DoniError::new(
                ErrorKind::Runtime,
                "cannot pop global scope",
            ));
        }
        self.scopes.pop();
        Ok(())
    }

    /// Define a variable in the current (innermost) scope.
    pub fn define(&mut self, name: String, value: Value) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, value);
        }
    }

    /// Look up a variable by name, searching from innermost scope outward.
    pub fn get(&self, name: &str) -> Result<&Value, DoniError> {
        for scope in self.scopes.iter().rev() {
            if let Some(value) = scope.get(name) {
                return Ok(value);
            }
        }
        Err(DoniError::new(
            ErrorKind::Runtime,
            format!("undefined variable '{name}'"),
        ))
    }

    /// Dump all variables in the global (outermost) scope as sorted (name, display) pairs.
    pub fn dump_global(&self) -> Vec<(String, String)> {
        self.scopes.first().map_or_else(Vec::new, |scope| {
            let mut entries: Vec<(String, String)> = scope
                .iter()
                .map(|(k, v)| (k.clone(), format!("{v}")))
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            entries
        })
    }

    /// Mutable access to an existing variable, searching from innermost scope outward.
    pub fn get_mut(&mut self, name: &str) -> Result<&mut Value, DoniError> {
        self.scopes
            .iter_mut()
            .rev()
            .find_map(|scope| scope.get_mut(name))
            .ok_or_else(|| {
                DoniError::new(ErrorKind::Runtime, format!("undefined variable '{name}'"))
            })
    }

    /// Number of active scopes (including global).
    #[cfg(test)]
    pub fn depth(&self) -> usize {
        self.scopes.len()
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
    fn new_environment_has_global_scope() {
        let env = Environment::new();
        assert_eq!(env.depth(), 1);
    }

    #[test]
    fn define_and_get() {
        let mut env = Environment::new();
        env.define("x".to_string(), Value::Int(42));
        let val = env.get("x").unwrap();
        assert!(matches!(val, Value::Int(42)));
    }

    #[test]
    fn get_undefined_returns_error() {
        let env = Environment::new();
        let result = env.get("nope");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("undefined"));
    }

    #[test]
    fn scope_push_and_pop() {
        let mut env = Environment::new();
        env.push_scope();
        assert_eq!(env.depth(), 2);
        env.pop_scope().unwrap();
        assert_eq!(env.depth(), 1);
    }

    #[test]
    fn inner_scope_shadows_outer() {
        let mut env = Environment::new();
        env.define("x".to_string(), Value::Int(1));
        env.push_scope();
        env.define("x".to_string(), Value::Int(2));
        let val = env.get("x").unwrap();
        assert!(matches!(val, Value::Int(2)));
    }

    #[test]
    fn outer_scope_visible_after_inner_pop() {
        let mut env = Environment::new();
        env.define("x".to_string(), Value::Int(1));
        env.push_scope();
        env.define("x".to_string(), Value::Int(2));
        env.pop_scope().unwrap();
        let val = env.get("x").unwrap();
        assert!(matches!(val, Value::Int(1)));
    }

    #[test]
    fn inner_scope_reads_outer() {
        let mut env = Environment::new();
        env.define("x".to_string(), Value::Int(10));
        env.push_scope();
        let val = env.get("x").unwrap();
        assert!(matches!(val, Value::Int(10)));
    }

    #[test]
    fn pop_global_scope_errors() {
        let mut env = Environment::new();
        let result = env.pop_scope();
        assert!(result.is_err());
    }

    #[test]
    fn multiple_variables_same_scope() {
        let mut env = Environment::new();
        env.define("a".to_string(), Value::Int(1));
        env.define("b".to_string(), Value::String("hi".to_string()));
        assert!(matches!(env.get("a").unwrap(), Value::Int(1)));
        assert!(matches!(env.get("b").unwrap(), Value::String(..)));
    }

    #[test]
    fn inner_variable_not_visible_after_pop() {
        let mut env = Environment::new();
        env.push_scope();
        env.define("local".to_string(), Value::Int(99));
        env.pop_scope().unwrap();
        assert!(env.get("local").is_err());
    }

    #[test]
    fn redefine_in_same_scope_overwrites() {
        let mut env = Environment::new();
        env.define("x".to_string(), Value::Int(1));
        env.define("x".to_string(), Value::Int(2));
        let val = env.get("x").unwrap();
        assert!(matches!(val, Value::Int(2)));
    }

    #[test]
    fn deeply_nested_scopes() {
        let mut env = Environment::new();
        env.define("root".to_string(), Value::Int(0));
        for i in 1..=5 {
            env.push_scope();
            env.define(format!("level_{i}"), Value::Int(i));
        }
        assert_eq!(env.depth(), 6);
        // Can see root from depth 6
        assert!(matches!(env.get("root").unwrap(), Value::Int(0)));
        // Can see level_3
        assert!(matches!(env.get("level_3").unwrap(), Value::Int(3)));
    }

    #[test]
    fn dump_global_empty() {
        let env = Environment::new();
        assert_eq!(env.dump_global().len(), 0);
    }

    #[test]
    fn dump_global_sorted() {
        let mut env = Environment::new();
        env.define("zebra".to_string(), Value::Int(1));
        env.define("alpha".to_string(), Value::Int(2));
        let entries = env.dump_global();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].0, "alpha");
        assert_eq!(entries[1].0, "zebra");
    }

    #[test]
    fn dump_global_ignores_inner_scopes() {
        let mut env = Environment::new();
        env.define("global".to_string(), Value::Int(1));
        env.push_scope();
        env.define("local".to_string(), Value::Int(2));
        let entries = env.dump_global();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "global");
    }

    #[test]
    fn define_without_scope_is_ignored() {
        let mut env = Environment { scopes: Vec::new() };
        env.define("x".to_string(), Value::Int(1));
        assert!(env.scopes.is_empty());
    }

    #[test]
    fn get_mut_updates_nearest_scope() {
        let mut env = Environment::new();
        env.define("x".to_string(), Value::Int(1));
        env.push_scope();
        *env.get_mut("x").unwrap() = Value::Int(2);
        env.pop_scope().unwrap();
        assert!(matches!(env.get("x").unwrap(), Value::Int(2)));
        assert!(env.get_mut("missing").is_err());
    }
}
