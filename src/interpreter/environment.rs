//! Variable environment with lexical scoping.
//!
//! The interpreter uses this to store and look up variable bindings.
//! Scopes are pushed and popped as blocks are entered and exited.
//! Function calls introduce a "floor" that hides the caller's local
//! scopes, so a called function only sees the global scope and its own
//! locals.

use crate::error::{DoniError, ErrorKind};
use crate::interpreter::value::Value;
use crate::parser::ast::DeclType;
use std::collections::HashMap;

/// Scoped variable environment for the interpreter.
///
/// Supports nested scopes via a stack of hash maps. Variable lookup
/// walks from the innermost scope outward.
#[derive(Debug)]
pub struct Environment {
    scopes: Vec<HashMap<String, Value>>,
    info: Vec<HashMap<String, Info>>,
    /// First scope of each active function call. Scopes between the
    /// global one and the innermost floor belong to callers and are hidden.
    floors: Vec<usize>,
}

/// Values of one scope, by name.
type Scope = HashMap<String, Value>;

/// What a typed declaration adds to a name: its type, `const`, or an alias.
#[derive(Debug, Clone)]
enum Info {
    Typed {
        ty: Option<DeclType>,
        is_const: bool,
    },
    Alias {
        scope: usize,
        name: String,
        readonly: bool,
    },
}

/// Where a name is stored, after following references.
struct Slot {
    scope: usize,
    name: String,
    ty: Option<DeclType>,
    writable: bool,
}

impl Environment {
    /// Create a new environment with a single global scope.
    pub fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
            info: vec![HashMap::new()],
            floors: Vec::new(),
        }
    }

    /// Push a new scope (entering a block/for-loop).
    pub fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.info.push(HashMap::new());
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
        self.info.pop();
        Ok(())
    }

    /// Define a variable in the current (innermost) scope.
    pub fn define(&mut self, name: String, value: Value) {
        if let Some(info) = self.info.last_mut() {
            info.remove(&name);
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, value);
        }
    }

    /// Look up a variable by name, searching from innermost scope outward.
    pub fn get(&self, name: &str) -> Result<&Value, DoniError> {
        if let Some(slot) = self.locate(name)
            && let Some(value) = self.scopes.get(slot.scope).and_then(|s| s.get(&slot.name))
        {
            return Ok(value);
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
    /// References are followed to their target.
    pub fn get_mut(&mut self, name: &str) -> Result<&mut Value, DoniError> {
        let slot = self.locate(name);
        slot.and_then(|slot| {
            self.scopes
                .get_mut(slot.scope)
                .and_then(|scope| scope.get_mut(&slot.name))
        })
        .ok_or_else(|| DoniError::new(ErrorKind::Runtime, format!("undefined variable '{name}'")))
    }

    /// Define a typed variable in the current scope.
    pub fn define_typed(
        &mut self,
        name: String,
        value: Value,
        ty: Option<DeclType>,
        is_const: bool,
    ) {
        self.define(name.clone(), value);
        if let Some(info) = self.info.last_mut() {
            info.insert(name, Info::Typed { ty, is_const });
        }
    }

    /// Values and declaration info of the innermost scope.
    fn top(&mut self) -> Option<(&mut Scope, &mut HashMap<String, Info>)> {
        self.scopes.last_mut().zip(self.info.last_mut())
    }

    /// Make `name` a reference to the variable `target` in the current scope.
    pub fn define_alias(&mut self, name: String, target: &str, readonly: bool) {
        let (Some(slot), Some((scope, info))) = (self.locate(target), self.top()) else {
            return;
        };
        scope.remove(&name);
        let alias = Info::Alias {
            scope: slot.scope,
            name: slot.name,
            readonly: readonly || !slot.writable,
        };
        info.insert(name, alias);
    }

    /// Declared type of a variable and whether it can be written,
    /// after following references.
    pub fn binding(&self, name: &str) -> Option<(Option<DeclType>, bool)> {
        self.locate(name).map(|slot| (slot.ty, slot.writable))
    }

    /// Find where `name` is stored, following a reference to its target.
    fn locate(&self, name: &str) -> Option<Slot> {
        let floor = self.floors.last().copied().unwrap_or(0);
        for (idx, scope) in self.scopes.iter().enumerate().rev() {
            if idx > 0 && idx < floor {
                continue;
            }
            let info = self.info.get(idx).and_then(|i| i.get(name));
            if let Some(Info::Alias {
                scope,
                name,
                readonly,
            }) = info
            {
                let target = self.locate_in(*scope, name)?;
                return Some(Slot {
                    writable: target.writable && !readonly,
                    ..target
                });
            }
            if scope.contains_key(name) {
                return self.locate_in(idx, name);
            }
        }
        None
    }

    fn locate_in(&self, scope: usize, name: &str) -> Option<Slot> {
        let (ty, is_const) = match self.info.get(scope)?.get(name) {
            Some(Info::Typed { ty, is_const }) => (ty.clone(), *is_const),
            _ => (None, false),
        };
        Some(Slot {
            scope,
            name: name.to_string(),
            ty,
            writable: !is_const,
        })
    }

    /// Start a function call: open the scope for its parameters. Callers'
    /// scopes stay visible until `seal_call`, so a reference parameter can
    /// bind to a caller's variable.
    pub fn enter_call(&mut self) {
        self.push_scope();
    }

    /// Hide the callers' scopes: from now on the call sees its own scopes
    /// and the global one.
    pub fn seal_call(&mut self) {
        self.floors.push(self.scopes.len().saturating_sub(1));
    }

    /// End a function call: drop its locals and show the callers' scopes again.
    pub fn exit_call(&mut self) {
        if let Some(floor) = self.floors.pop() {
            self.scopes.truncate(floor);
            self.info.truncate(floor);
        }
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
        let mut env = Environment {
            scopes: Vec::new(),
            info: Vec::new(),
            floors: Vec::new(),
        };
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

    #[test]
    fn binding_reports_type_and_const() {
        let mut env = Environment::new();
        env.define_typed(
            "f".to_string(),
            Value::Float(0.0),
            Some(DeclType::Float),
            false,
        );
        assert_eq!(env.binding("f"), Some((Some(DeclType::Float), true)));
        env.define_typed("c".to_string(), Value::Int(1), None, true);
        assert_eq!(env.binding("c"), Some((None, false)));
        env.define("u".to_string(), Value::Int(1));
        assert_eq!(env.binding("u"), Some((None, true)));
        assert_eq!(env.binding("nope"), None);
    }

    #[test]
    fn alias_reads_and_writes_target() {
        let mut env = Environment::new();
        env.define_typed(
            "v".to_string(),
            Value::Float(0.5),
            Some(DeclType::Float),
            false,
        );
        env.push_scope();
        env.define_alias("r".to_string(), "v", false);
        env.define_alias("rr".to_string(), "r", false);
        *env.get_mut("rr").unwrap() = Value::Int(2);
        assert!(matches!(env.get("v").unwrap(), Value::Int(2)));
        assert_eq!(env.binding("r"), Some((Some(DeclType::Float), true)));
        env.define_alias("ro".to_string(), "v", true);
        assert_eq!(env.binding("ro"), Some((Some(DeclType::Float), false)));
        // A plain definition replaces the alias.
        env.define("r".to_string(), Value::Int(7));
        assert!(matches!(env.get("r").unwrap(), Value::Int(7)));
        env.pop_scope().unwrap();
        assert!(env.get("r").is_err());
    }

    #[test]
    fn alias_to_missing_target() {
        let mut env = Environment::new();
        env.define_alias("r".to_string(), "missing", false);
        assert!(env.get("r").is_err());
        env.define("x".to_string(), Value::Int(1));
        env.define_alias("x".to_string(), "x", false);
        assert!(env.get("x").is_err());
        assert!(env.get_mut("x").is_err());
    }

    #[test]
    fn alias_and_typed_without_scope_are_ignored() {
        let mut env = Environment {
            scopes: Vec::new(),
            info: Vec::new(),
            floors: Vec::new(),
        };
        env.define_typed("x".to_string(), Value::Int(1), None, false);
        env.define_alias("y".to_string(), "x", false);
        assert!(env.get("x").is_err());
    }

    #[test]
    fn sealed_call_hides_caller_scopes() {
        let mut env = Environment::new();
        env.define("global".to_string(), Value::Int(1));
        env.push_scope();
        env.define("caller".to_string(), Value::Int(2));
        env.enter_call();
        env.define_alias("param".to_string(), "caller", false);
        env.seal_call();
        assert!(env.get("caller").is_err());
        assert!(env.get("global").is_ok());
        assert!(matches!(env.get("param"), Ok(Value::Int(2))));
        env.exit_call();
        assert!(env.get("caller").is_ok());
        assert!(env.get("param").is_err());
        env.exit_call();
        assert_eq!(env.depth(), 2);
    }
}
