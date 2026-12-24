//! Core evaluation logic for the Doni interpreter.
//!
//! The [`Interpreter`] walks the AST and evaluates it. Audio commands
//! (play, stop, volume) go through a [`CommandSink`] trait so the audio
//! subsystem can be swapped for a test double. Statement and expression
//! evaluation, function calls, control flow, and typed declarations are
//! split into sub-files for readability.

use crate::analysis;
use crate::audio::AudioCommand;
use crate::error::{DoniError, ErrorKind, SourceLocation};
use crate::interpreter::environment::Environment;
use crate::interpreter::fallible;
use crate::interpreter::ops;
use crate::interpreter::value::Value;
use crate::lexer::Span;
use crate::parser::ast::{AssignExpr, BinaryExpr, BinaryOp, IncDecExpr};
use crate::parser::ast::{
    Block, Expr, ForLoop, FunctionCall, MemberAccess, MethodCall, PrintLn, Program, Statement,
    TypeName, UseDecl, VarDecl,
};
use crate::stdlib;
use std::path::PathBuf;
use std::sync::Arc;

#[path = "call.rs"]
mod call;
#[path = "control.rs"]
mod control;
#[path = "typed.rs"]
mod typed;

/// Receiver for audio commands produced during interpretation.
///
/// Allows the interpreter to work without a live `AudioEngine` — commands
/// are collected and can be drained later or sent to an engine.
pub trait CommandSink: std::fmt::Debug {
    fn send(&mut self, command: AudioCommand) -> Result<(), DoniError>;
}

/// Collects audio commands in a `Vec` for testing or deferred playback.
#[derive(Debug, Default)]
pub struct VecSink {
    pub commands: Vec<AudioCommand>,
}

impl CommandSink for VecSink {
    fn send(&mut self, command: AudioCommand) -> Result<(), DoniError> {
        self.commands.push(command);
        Ok(())
    }
}

/// Standard library modules the program can `use`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum StdModule {
    Thread,
    Effect,
    Types,
    Os,
    Audio,
    Io,
    Effects,
}

/// Resolve a `use` path like `["std", "thread"]` to a known module.
fn resolve_use(path: &[String]) -> Result<StdModule, DoniError> {
    if path.len() < 2 {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            format!("invalid use path: {}", path.join("::")),
        ));
    }
    let first = path.first().map_or("", String::as_str);
    if first != "std" {
        return Err(DoniError::new(
            ErrorKind::Runtime,
            format!("unknown module root '{first}', expected 'std'"),
        ));
    }
    let second = path.get(1).map_or("", String::as_str);
    match second {
        "thread" => Ok(StdModule::Thread),
        "effect" => Ok(StdModule::Effect),
        "types" => Ok(StdModule::Types),
        "os" => Ok(StdModule::Os),
        "audio" => Ok(StdModule::Audio),
        "io" => Ok(StdModule::Io),
        "effects" => Ok(StdModule::Effects),
        other => Err(DoniError::new(
            ErrorKind::Runtime,
            format!("unknown standard module 'std::{other}'"),
        )),
    }
}

/// Captured output from `println`/`print` statements.
#[derive(Debug, Default, Clone)]
pub struct Output {
    pub lines: Vec<String>,
}

/// The Doni interpreter. Walks a parsed `Program` AST and executes it.
#[derive(Debug)]
pub struct Interpreter<S: CommandSink> {
    env: Environment,
    sink: S,
    output: Output,
    imports: Vec<StdModule>,
    functions: call::Functions,
    base_dir: Option<PathBuf>,
}

impl<S: CommandSink> Interpreter<S> {
    /// Create a new interpreter with the given command sink.
    pub fn new(sink: S) -> Self {
        Self {
            env: Environment::new(),
            sink,
            output: Output::default(),
            imports: Vec::new(),
            functions: call::Functions::default(),
            base_dir: None,
        }
    }

    /// Set the base directory for resolving relative paths in `load()`.
    pub fn set_base_dir(&mut self, dir: Option<PathBuf>) {
        self.base_dir = dir;
    }

    /// Run a full program.
    ///
    /// Returns the value of the last statement of the last block that ran.
    pub fn run(&mut self, program: &Program) -> Result<Value, DoniError> {
        let rt_errors = crate::checker::check_realtime(program);
        if let Some(first) = rt_errors.into_iter().next() {
            return Err(first);
        }
        let meta_errors = crate::checker::check_meta(program);
        if let Some(first) = meta_errors.into_iter().next() {
            return Err(first);
        }

        // Resolve use declarations
        for use_decl in &program.uses {
            self.eval_use(use_decl)?;
        }

        // Top-level code runs first, in source order
        let mut last = self.eval_top_level(&program.top_level)?;

        // Execute blocks in order: constructor, meta, realtime
        for block in [&program.constructor, &program.meta, &program.realtime]
            .into_iter()
            .flatten()
        {
            last = self.eval_block(block)?;
        }
        Ok(last)
    }

    /// Access collected output (from println/print statements).
    pub fn output(&self) -> &Output {
        &self.output
    }

    /// Dump all variables in the global scope as (name, display) pairs.
    pub fn dump_env(&self) -> Vec<(String, String)> {
        self.env.dump_global()
    }

    /// Forget every variable, import and output line. The sink stays, so
    /// an open audio device and the sounds it plays are kept.
    pub fn reset(&mut self) {
        self.env = Environment::new();
        self.output = Output::default();
        self.imports.clear();
        self.functions = call::Functions::default();
    }

    /// Consume the interpreter and return the command sink.
    pub fn into_sink(self) -> S {
        self.sink
    }

    fn eval_use(&mut self, decl: &UseDecl) -> Result<(), DoniError> {
        let module = resolve_use(&decl.path)?;
        if !self.imports.contains(&module) {
            self.imports.push(module);
        }
        Ok(())
    }

    fn eval_block(&mut self, block: &Block) -> Result<Value, DoniError> {
        self.run_until_return(&block.statements)
    }

    fn eval_statement(&mut self, stmt: &Statement) -> Result<Value, DoniError> {
        match stmt {
            Statement::VarDecl(decl) => self.eval_var_decl(decl),
            Statement::ExprStmt(expr) => self.eval_expr_stmt(expr),
            Statement::Return(span) => self.eval_return(None, span),
            Statement::PrintLn(println) => self.eval_println(println),
            Statement::ForLoop(for_loop) => self.eval_for_loop(for_loop),
            Statement::TypedDecl(decl) => self.eval_typed_decl(decl),
            Statement::If(stmt) => self.eval_if(stmt),
            Statement::Switch(stmt) => self.eval_switch(stmt),
            Statement::While(stmt) => self.eval_while(stmt),
            Statement::CFor(stmt) => self.eval_c_for(stmt),
            Statement::ReturnValue(expr, span) => self.eval_return(Some(expr), span),
            Statement::Function(decl) => Ok(self.declare_function(decl)),
        }
    }

    fn eval_var_decl(&mut self, decl: &VarDecl) -> Result<Value, DoniError> {
        let value = self.eval_expr(&decl.initializer)?;

        // Type-check the assignment
        match &decl.type_name {
            TypeName::Sound => {
                if !matches!(value, Value::Sound { .. }) {
                    return Err(runtime_error(
                        &decl.span,
                        format!(
                            "cannot assign {} to Sound variable '{}'",
                            value.type_name(),
                            decl.name
                        ),
                    ));
                }
            }
            TypeName::Skit => {
                // Skit accepts Sound or Skit values
                if !matches!(value, Value::Sound { .. } | Value::Skit { .. }) {
                    return Err(runtime_error(
                        &decl.span,
                        format!(
                            "cannot assign {} to Skit variable '{}'",
                            value.type_name(),
                            decl.name
                        ),
                    ));
                }
            }
            TypeName::Generic { .. } => {
                // Generic containers (vector<double> etc.) — accept any value for now
            }
        }

        self.env.define(decl.name.clone(), value);
        Ok(Value::Void)
    }

    fn eval_expr(&mut self, expr: &Expr) -> Result<Value, DoniError> {
        match expr {
            Expr::StringLiteral(s, _) => Ok(Value::String(s.clone())),
            Expr::IntLiteral(i, _) => Ok(Value::Int(*i)),
            Expr::FloatLiteral(f, _) => Ok(Value::Float(*f)),
            Expr::Identifier(name, span) => self
                .env
                .get(name)
                .cloned()
                .map_err(|e| e.with_location(span_to_location(span))),
            Expr::FunctionCall(call) => self.eval_function_call(call),
            Expr::MethodCall(call) => self.eval_method_call(call),
            Expr::MemberAccess(access) => self.eval_member_access(access),
            Expr::ErrorPropagate(inner, span) => self.eval_error_propagate(inner, span),
            Expr::Binary(binary) => self.eval_binary(binary),
            Expr::Unary(unary) => {
                let operand = self.eval_expr(&unary.operand)?;
                ops::unary(unary.op, &operand, &unary.span)
            }
            Expr::Assign(assign) => self.eval_assign(assign),
            Expr::Index(index) => {
                // Borrow a named vector instead of copying it on every access.
                if let Expr::Identifier(name, name_span) = index.object.as_ref() {
                    let position = self.eval_expr(&index.index)?;
                    let object = self
                        .env
                        .get(name)
                        .map_err(|e| e.with_location(span_to_location(name_span)))?;
                    return ops::index(object, &position, &index.span);
                }
                let object = self.eval_expr(&index.object)?;
                let position = self.eval_expr(&index.index)?;
                ops::index(&object, &position, &index.span)
            }
            Expr::IncDec(inc_dec) => self.eval_inc_dec(inc_dec),
            Expr::List(items, _) => {
                let items = items
                    .iter()
                    .map(|item| self.eval_expr(item))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Value::Set {
                    name: "list".to_string(),
                    items,
                })
            }
        }
    }

    // --- Operators ---

    fn eval_binary(&mut self, binary: &BinaryExpr) -> Result<Value, DoniError> {
        let left = self.eval_expr(&binary.left)?;
        if let Some(result) = ops::short_circuit(binary.op, &left, &binary.span)? {
            return Ok(result);
        }
        let right = self.eval_expr(&binary.right)?;
        ops::binary(binary.op, &left, &right, &binary.span)
    }

    fn eval_assign(&mut self, assign: &AssignExpr) -> Result<Value, DoniError> {
        let mut value = self.eval_expr(&assign.value)?;
        if let Some(op) = assign.op {
            let current = self.eval_expr(&assign.target)?;
            value = ops::binary(op, &current, &value, &assign.span)?;
        }
        self.store(&assign.target, value.clone(), &assign.span)?;
        Ok(value)
    }

    fn eval_inc_dec(&mut self, inc_dec: &IncDecExpr) -> Result<Value, DoniError> {
        let old = self.eval_expr(&inc_dec.target)?;
        let op = if inc_dec.increment {
            BinaryOp::Add
        } else {
            BinaryOp::Sub
        };
        let new = ops::binary(op, &old, &Value::Int(1), &inc_dec.span)?;
        self.store(&inc_dec.target, new, &inc_dec.span)?;
        Ok(old)
    }

    /// Write `value` into a variable or one element of it.
    fn store(&mut self, target: &Expr, value: Value, span: &Span) -> Result<(), DoniError> {
        match target {
            Expr::Identifier(name, name_span) => {
                let value = self.checked_store(name, name_span, span, value, false)?;
                let slot = self.env.get_mut(name)?;
                *slot = value;
                Ok(())
            }
            Expr::Index(index) => {
                let Expr::Identifier(name, name_span) = index.object.as_ref() else {
                    return Err(runtime_error(span, "cannot assign to this expression"));
                };
                let value = self.checked_store(name, name_span, span, value, true)?;
                let position = self.eval_expr(&index.index)?;
                let object = self.env.get_mut(name)?;
                ops::set_index(object, &position, value, &index.span)
            }
            _ => Err(runtime_error(span, "cannot assign to this expression")),
        }
    }

    fn eval_function_call(&mut self, call: &FunctionCall) -> Result<Value, DoniError> {
        match call.name.as_str() {
            "play" => self.eval_play_fn(call),
            name if stdlib::is_stdlib(name) => {
                let args = call
                    .args
                    .iter()
                    .map(|a| self.eval_expr(a))
                    .collect::<Result<Vec<_>, _>>()?;
                stdlib::call_stdlib(name, &args, self.base_dir.as_deref())
                    .map_err(|e| runtime_error(&call.span, e.message))
            }
            _ => self.call_user_function(call),
        }
    }

    fn eval_play_fn(&mut self, call: &FunctionCall) -> Result<Value, DoniError> {
        let arg = call
            .args
            .first()
            .ok_or_else(|| runtime_error(&call.span, "play() requires a sound argument"))?;
        let value = self.eval_expr(arg)?;
        match &value {
            Value::Sound {
                data_arc,
                id,
                sample,
                ..
            } => {
                self.sink.send(AudioCommand::Play {
                    sample_id: *id,
                    data: Arc::clone(data_arc),
                    sample_rate: sample.sample_rate,
                    channels: sample.channels,
                })?;
                Ok(Value::Void)
            }
            other => Err(runtime_error(
                &call.span,
                format!("play() expected Sound, got {}", other.type_name()),
            )),
        }
    }

    fn eval_method_call(&mut self, call: &MethodCall) -> Result<Value, DoniError> {
        if fallible::is_handler(&call.method) {
            let receiver = self.eval_expr(&call.object);
            let args = call
                .args
                .iter()
                .map(|a| self.eval_expr(a))
                .collect::<Result<Vec<_>, _>>()?;
            return fallible::handle(receiver, &args, call);
        }

        if let Some(result) = self.container_method(call) {
            return result;
        }
        let object = self.eval_expr(&call.object)?;

        match call.method.as_str() {
            // Audio control methods
            "play" => self.method_play(&object, call),
            "stop" => self.method_stop(&object, call),
            "gain" | "volume" => self.method_gain(&object, call),
            "reverb" => self.method_reverb(&object, call),
            "delay" => self.method_delay(&object, call),

            // Analysis methods
            "bpm" => self.method_bpm(&object, call),
            "key" => self.method_key(&object, call),
            "duration" => self.method_duration(&object, call),
            "sampleRate" => self.method_sample_rate(&object, call),
            "channels" => self.method_channels(&object, call),
            "numSamples" => self.method_num_samples(&object, call),
            "arraySamples" => self.method_array_samples(&object, call),
            "peak" => self.method_peak(&object, call),
            "rms" => self.method_rms(&object, call),

            // Loops
            "index" => self.method_index(call),
            "size" => Self::method_size(&object, call),

            other => Err(runtime_error(
                &call.span,
                format!("unknown method '{}' on {}", other, object.type_name()),
            )),
        }
    }

    // --- Audio control methods ---

    fn method_play(&mut self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        match object {
            Value::Sound {
                data_arc,
                id,
                sample,
                ..
            } => {
                self.sink.send(AudioCommand::Play {
                    sample_id: *id,
                    data: Arc::clone(data_arc),
                    sample_rate: sample.sample_rate,
                    channels: sample.channels,
                })?;
                Ok(object.clone())
            }
            other => Err(runtime_error(
                &call.span,
                format!("play() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    fn method_stop(&mut self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        match object {
            Value::Sound { id, .. } => {
                self.sink.send(AudioCommand::Stop { sample_id: *id })?;
                Ok(object.clone())
            }
            other => Err(runtime_error(
                &call.span,
                format!("stop() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    fn method_gain(&mut self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        let gain_val = self.extract_float_arg(call, 0, "gain")?;

        match object {
            Value::Sound { id, .. } => {
                #[allow(clippy::cast_possible_truncation)]
                self.sink.send(AudioCommand::SetVolume {
                    sample_id: *id,
                    volume: gain_val as f32,
                })?;
                Ok(object.clone())
            }
            other => Err(runtime_error(
                &call.span,
                format!("gain() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    fn method_reverb(&mut self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        // Validate args and return the object unchanged until live realtime is wired.
        if call.args.is_empty() {
            return Err(runtime_error(
                &call.span,
                "reverb() requires at least one argument (mix level)",
            ));
        }
        let _mix = self.extract_float_arg(call, 0, "reverb")?;

        match object {
            Value::Sound { .. } => Ok(object.clone()),
            other => Err(runtime_error(
                &call.span,
                format!("reverb() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    fn method_delay(&mut self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        // Validate args and return the object unchanged until live realtime is wired.
        if call.args.is_empty() {
            return Err(runtime_error(
                &call.span,
                "delay() requires at least one argument (time)",
            ));
        }
        let _time = self.extract_float_arg(call, 0, "delay")?;

        match object {
            Value::Sound { .. } => Ok(object.clone()),
            other => Err(runtime_error(
                &call.span,
                format!("delay() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    // --- Analysis methods ---
    // These read-only methods take &self for future state access (e.g. caching).
    #[allow(clippy::unused_self)]
    fn method_bpm(&self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        match object {
            Value::Sound { sample, .. } => {
                // Simple BPM estimation from sample duration.
                // Placeholder — real BPM detection is complex DSP.
                let sample_info = analysis::analyze(sample);
                let bpm = if sample_info.duration_secs > 0.0 {
                    // Rough heuristic: assume 4-bar loop
                    240.0 / sample_info.duration_secs
                } else {
                    0.0
                };
                Ok(Value::Float(bpm))
            }
            other => Err(runtime_error(
                &call.span,
                format!("bpm() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    #[allow(clippy::unused_self)]
    fn method_key(&self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        match object {
            Value::Sound { .. } => {
                // Key detection placeholder
                Ok(Value::String("C".to_string()))
            }
            other => Err(runtime_error(
                &call.span,
                format!("key() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    #[allow(clippy::unused_self)]
    fn method_duration(&self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        match object {
            Value::Sound { sample, .. } => Ok(Value::Float(sample.duration_secs)),
            other => Err(runtime_error(
                &call.span,
                format!("duration() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    #[allow(clippy::unused_self)]
    fn method_sample_rate(&self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        match object {
            Value::Sound { sample, .. } => Ok(Value::Int(i64::from(sample.sample_rate))),
            other => Err(runtime_error(
                &call.span,
                format!("sampleRate() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    #[allow(clippy::unused_self)]
    fn method_channels(&self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        match object {
            Value::Sound { sample, .. } => Ok(Value::Int(i64::from(sample.channels))),
            other => Err(runtime_error(
                &call.span,
                format!("channels() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    #[allow(clippy::unused_self, clippy::cast_possible_wrap)]
    fn method_num_samples(&self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        match object {
            Value::Sound { sample, .. } => Ok(Value::Int(sample.data.len() as i64)),
            other => Err(runtime_error(
                &call.span,
                format!("numSamples() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    #[allow(clippy::unused_self)]
    fn method_array_samples(&self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        const MAX_ARRAY_SAMPLES: usize = 10_000_000;
        match object {
            Value::Sound { sample, name, .. } => {
                let count = sample.data.len();
                if count > MAX_ARRAY_SAMPLES {
                    return Err(runtime_error(
                        &call.span,
                        format!(
                            "arraySamples(): sample has {count} values, limit is {MAX_ARRAY_SAMPLES}",
                        ),
                    ));
                }
                let items: Vec<Value> = sample
                    .data
                    .iter()
                    .map(|&s| Value::Float(f64::from(s)))
                    .collect();
                Ok(Value::Set {
                    name: format!("{name}::samples"),
                    items,
                })
            }
            other => Err(runtime_error(
                &call.span,
                format!("arraySamples() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    #[allow(clippy::unused_self)]
    fn method_peak(&self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        match object {
            Value::Sound { sample, .. } => {
                let sample_info = analysis::analyze(sample);
                Ok(Value::Float(f64::from(sample_info.peak_amplitude)))
            }
            other => Err(runtime_error(
                &call.span,
                format!("peak() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    #[allow(clippy::unused_self)]
    fn method_rms(&self, object: &Value, call: &MethodCall) -> Result<Value, DoniError> {
        match object {
            Value::Sound { sample, .. } => {
                let sample_info = analysis::analyze(sample);
                Ok(Value::Float(f64::from(sample_info.rms_level)))
            }
            other => Err(runtime_error(
                &call.span,
                format!("rms() requires Sound, got {}", other.type_name()),
            )),
        }
    }

    // --- Member access ---

    fn eval_member_access(&mut self, access: &MemberAccess) -> Result<Value, DoniError> {
        let object = self.eval_expr(&access.object)?;

        match &object {
            Value::Sound { name, .. } => match access.member.as_str() {
                "name" => Ok(Value::String(name.clone())),
                other => Err(runtime_error(
                    &access.span,
                    format!("Sound has no property '{other}'"),
                )),
            },
            Value::Set { items, .. } => {
                // Integer member access for tuple-like sets: set.0, set.1
                if let Ok(idx) = access.member.parse::<usize>() {
                    items.get(idx).cloned().ok_or_else(|| {
                        runtime_error(
                            &access.span,
                            format!("index {} out of bounds (length {})", idx, items.len()),
                        )
                    })
                } else {
                    Err(runtime_error(
                        &access.span,
                        format!("Set has no property '{}'", access.member),
                    ))
                }
            }
            other => Err(runtime_error(
                &access.span,
                format!(
                    "cannot access member '{}' on {}",
                    access.member,
                    other.type_name()
                ),
            )),
        }
    }

    // --- Error propagation ---

    fn eval_error_propagate(&mut self, inner: &Expr, span: &Span) -> Result<Value, DoniError> {
        // ?? in Doni: a good value goes through, an error is passed on to
        // the caller. Nothing catches it in constructor, so the program stops.
        self.eval_expr(inner)
            .map_err(|e| fallible::propagate(e, span))
    }

    // --- Print ---

    fn eval_println(&mut self, println: &PrintLn) -> Result<Value, DoniError> {
        let mut parts = Vec::new();
        for part in &println.parts {
            let value = self.eval_expr(part)?;
            parts.push(format!("{value}"));
        }
        let mut line = parts.join("");
        if println.keyword == "println" {
            line.push('\n');
        }
        self.output.lines.push(line);
        Ok(Value::Void)
    }

    // --- For loop ---

    fn eval_for_loop(&mut self, for_loop: &ForLoop) -> Result<Value, DoniError> {
        let iterable = self.eval_expr(&for_loop.iterable)?;
        let items = match &iterable {
            Value::Set { items, .. } => items.clone(),
            other => {
                return Err(runtime_error(
                    &for_loop.span,
                    format!(
                        "for loop requires iterable (Set), got {}",
                        other.type_name()
                    ),
                ));
            }
        };

        self.env.push_scope();
        for (index, item) in items.iter().enumerate() {
            self.env.define(for_loop.binding.name.clone(), item.clone());
            let position = Value::Int(i64::try_from(index).unwrap_or(i64::MAX));
            self.env
                .define(control::index_key(&for_loop.binding.name), position);
            self.run_body(&for_loop.body)?;
            if self.is_returning() {
                break;
            }
        }
        self.env.pop_scope()?;

        Ok(Value::Void)
    }

    // --- Helpers ---

    fn extract_float_arg(
        &mut self,
        call: &MethodCall,
        index: usize,
        method_name: &str,
    ) -> Result<f64, DoniError> {
        let arg = call.args.get(index).ok_or_else(|| {
            runtime_error(
                &call.span,
                format!("{method_name}() requires argument at index {index}"),
            )
        })?;
        let value = self.eval_expr(arg)?;
        value
            .as_float()
            .ok_or_else(|| {
                runtime_error(
                    &call.span,
                    format!(
                        "{method_name}() expected numeric argument, got {}",
                        value.type_name()
                    ),
                )
            })
            .and_then(|f| {
                if f.is_nan() || f.is_infinite() {
                    Err(runtime_error(
                        &call.span,
                        format!(
                            "{method_name}() received NaN or Inf — refusing to send to audio thread"
                        ),
                    ))
                } else {
                    Ok(f)
                }
            })
    }
}

fn span_to_location(span: &Span) -> SourceLocation {
    SourceLocation {
        line: span.line,
        column: span.column,
        file: None,
        source_line: None,
    }
}

fn runtime_error(span: &Span, message: impl Into<String>) -> DoniError {
    DoniError::new(ErrorKind::Runtime, message).with_location(span_to_location(span))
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
    use crate::lexer::Lexer;
    use crate::parser::parse::Parser;
    use crate::sample::Sample;

    fn dummy_span() -> Span {
        Span {
            start: 0,
            end: 0,
            line: 1,
            column: 1,
        }
    }

    fn run_source(source: &str) -> Result<(Value, VecSink, Output), DoniError> {
        let tokens = Lexer::new(source).tokenize().expect("lexer should succeed");
        let program = Parser::new(tokens).parse().expect("parser should succeed");
        let sink = VecSink::default();
        let mut interp = Interpreter::new(sink);
        let result = interp.run(&program)?;
        let output = interp.output().clone();
        let sink = interp.into_sink();
        Ok((result, sink, output))
    }

    // --- Use declarations ---

    #[test]
    fn use_std_audio() {
        let (_, _, _) = run_source("use std::audio").unwrap();
    }

    #[test]
    fn use_std_effects() {
        let (_, _, _) = run_source("use std::effects").unwrap();
    }

    #[test]
    fn use_std_io() {
        let (_, _, _) = run_source("use std::io").unwrap();
    }

    #[test]
    fn use_std_thread() {
        let (_, _, _) = run_source("use std::thread").unwrap();
    }

    #[test]
    fn use_std_os() {
        let (_, _, _) = run_source("use std::os").unwrap();
    }

    #[test]
    fn use_std_types() {
        let (_, _, _) = run_source("use std::types").unwrap();
    }

    #[test]
    fn use_std_effect() {
        let (_, _, _) = run_source("use std::effect").unwrap();
    }

    #[test]
    fn use_unknown_module_errors() {
        let result = run_source("use std::foobar");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("unknown"));
    }

    #[test]
    fn use_non_std_root_errors() {
        let result = run_source("use vendor::stuff");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("unknown module root"));
    }

    #[test]
    fn duplicate_use_is_ok() {
        let (_, _, _) = run_source("use std::audio\nuse std::audio").unwrap();
    }

    // --- Empty blocks ---

    #[test]
    fn empty_constructor() {
        let (val, _, _) = run_source("constructor {}").unwrap();
        assert!(matches!(val, Value::Void));
    }

    #[test]
    fn empty_meta() {
        let (val, _, _) = run_source("meta {}").unwrap();
        assert!(matches!(val, Value::Void));
    }

    #[test]
    fn empty_realtime() {
        let (val, _, _) = run_source("realtime {}").unwrap();
        assert!(matches!(val, Value::Void));
    }

    // --- Literals ---

    #[test]
    fn int_literal() {
        let (_, _, output) = run_source("meta { println << 42; }").unwrap();
        assert_eq!(output.lines[0], "42\n");
    }

    #[test]
    fn float_literal() {
        let (_, _, output) = run_source("meta { println << 3.14; }").unwrap();
        assert!(output.lines[0].starts_with("3.14"));
    }

    #[test]
    fn string_literal() {
        let (_, _, output) = run_source("meta { println << \"hello\"; }").unwrap();
        assert_eq!(output.lines[0], "hello\n");
    }

    // --- Variable declarations ---

    #[test]
    fn skit_var_decl() {
        // Skit accepts Sound values, but we can also test with a Skit-compatible path.
        // For now, we test that Skit type-check works by trying to assign an int (should fail).
        let result = run_source("constructor { skit s = 42; }");
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.message.contains("cannot assign"));
    }

    #[test]
    fn sound_type_check_rejects_int() {
        let result = run_source("constructor { sound s = 42; }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("cannot assign"));
    }

    // --- Println ---

    #[test]
    fn println_multiple_parts() {
        let (_, _, output) = run_source("meta { println << \"a\" << \"b\" << \"c\"; }").unwrap();
        assert_eq!(output.lines[0], "abc\n");
    }

    #[test]
    fn println_no_parts() {
        let (_, _, output) = run_source("meta { println; }").unwrap();
        assert_eq!(output.lines[0], "\n");
    }

    // --- Return ---

    #[test]
    fn return_statement_stops_block() {
        let (_, _, output) =
            run_source("meta { println << \"before\"; return; println << \"after\"; }").unwrap();
        assert_eq!(output.lines.len(), 1);
        assert_eq!(output.lines[0], "before\n");
    }

    // --- Unknown function ---

    #[test]
    fn unknown_function_errors() {
        let result = run_source("realtime { foobar(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("unknown function"));
    }

    // --- Unknown method ---

    #[test]
    fn unknown_method_errors() {
        // On a string literal (via println expression context)
        let result = run_source("meta { println << \"x\".nope(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("unknown method"));
    }

    // --- Undefined variable ---

    #[test]
    fn undefined_variable_errors() {
        let result = run_source("realtime { nope; }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("undefined"));
    }

    // --- Member access ---

    #[test]
    fn member_access_on_non_object_errors() {
        let result = run_source("meta { println << 42.nope; }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("cannot access member"));
    }

    // --- Error propagation ---

    #[test]
    fn error_propagate_on_literal() {
        // ?? on a good value is identity
        let (_, _, output) = run_source("meta { println << 42??; }").unwrap();
        assert_eq!(output.lines[0], "42\n");
    }

    // --- resolve_use edge cases ---

    #[test]
    fn resolve_use_short_path() {
        let result = resolve_use(&["std".to_string()]);
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("invalid use path"));
    }

    // --- VecSink ---

    #[test]
    fn vec_sink_collects_commands() {
        let mut sink = VecSink::default();
        sink.send(AudioCommand::StopAll).unwrap();
        sink.send(AudioCommand::Shutdown).unwrap();
        assert_eq!(sink.commands.len(), 2);
    }

    // --- span_to_location ---

    #[test]
    fn span_to_location_converts() {
        let span = Span {
            start: 0,
            end: 5,
            line: 3,
            column: 7,
        };
        let loc = span_to_location(&span);
        assert_eq!(loc.line, 3);
        assert_eq!(loc.column, 7);
    }

    // --- runtime_error ---

    #[test]
    fn runtime_error_has_location() {
        let span = Span {
            start: 0,
            end: 1,
            line: 2,
            column: 4,
        };
        let err = runtime_error(&span, "boom");
        assert_eq!(err.kind, ErrorKind::Runtime);
        assert!(err.location.is_some());
    }

    // --- Output ---

    #[test]
    fn reset_clears_state_and_keeps_sink() {
        let mut interp = Interpreter::new(VecSink::default());
        let program = Parser::new(
            Lexer::new("use std::io constructor { vector<int> x = 1; println << x; }")
                .tokenize()
                .unwrap(),
        )
        .parse()
        .unwrap();
        interp.run(&program).unwrap();
        interp.sink.commands.push(AudioCommand::StopAll);
        interp.reset();
        assert_eq!(interp.dump_env().len(), 0);
        assert_eq!(interp.output().lines.len(), 0);
        assert_eq!(interp.imports.len(), 0);
        assert_eq!(interp.into_sink().commands.len(), 1);
    }

    #[test]
    fn output_default() {
        let output = Output::default();
        assert_eq!(output.lines.len(), 0);
    }

    #[test]
    fn dump_env_returns_variables() {
        let mut interp = Interpreter::new(VecSink::default());
        let source = "constructor { vector<double> x = 42; }";
        let program = Parser::new(Lexer::new(source).tokenize().unwrap())
            .parse()
            .unwrap();
        interp.run(&program).unwrap();
        let env = interp.dump_env();
        assert_ne!(env.len(), 0);
        assert!(env.iter().any(|(name, _)| name == "x"));
    }

    // --- Full program ---

    #[test]
    fn full_program_uses_and_blocks() {
        let source = "
            use std::audio
            use std::io
            constructor {}
            meta {
                println << \"hello\";
            }
            realtime {}
        ";
        let result = run_source(source);
        assert!(result.is_ok());
    }

    #[test]
    fn method_expect_is_identity() {
        // .expect("msg") on a non-error value returns the value
        let (_, _, output) = run_source("meta { println << \"ok\".expect(\"fail\"); }").unwrap();
        assert_eq!(output.lines[0], "ok\n");
    }

    // --- For loop errors ---

    #[test]
    fn for_loop_on_non_iterable_errors() {
        let result = run_source("meta { for (item : 42) { println << item; } }");
        // 42 is not iterable
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("iterable"));
    }

    // --- Effects on non-Sound ---

    #[test]
    fn gain_on_non_sound_errors() {
        let result = run_source("constructor { println << \"x\".gain(1.0); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    #[test]
    fn reverb_no_args_errors() {
        let result = run_source("constructor { println << \"x\".reverb(); }");
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .message
                .contains("requires at least one argument")
        );
    }

    #[test]
    fn delay_no_args_errors() {
        let result = run_source("constructor { println << \"x\".delay(); }");
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .message
                .contains("requires at least one argument")
        );
    }

    // --- play() function without args ---

    #[test]
    fn play_fn_no_args_errors() {
        let result = run_source("realtime { play(); }");
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .message
                .contains("requires a sound argument")
        );
    }

    // --- load() function ---

    #[test]
    fn load_no_args_errors() {
        let result = run_source("constructor { sound s = load(); }");
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .message
                .contains("load() takes 1 argument")
        );
    }

    #[test]
    fn load_non_string_arg_errors() {
        let result = run_source("constructor { sound s = load(42); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("expected string path"));
    }

    #[test]
    fn load_nonexistent_file_errors() {
        let result = run_source("constructor { sound s = load(\"/nonexistent/file.wav\"); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("load("));
    }

    #[test]
    fn load_resolves_relative_to_base_dir() {
        let dir = tempfile::tempdir().unwrap();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(dir.path().join("rel.wav"), spec).unwrap();
        writer.write_sample(0_i16).unwrap();
        writer.finalize().unwrap();

        let source = "constructor { sound s = load(\"rel.wav\"); }";
        let tokens = Lexer::new(source).tokenize().unwrap();
        let program = Parser::new(tokens).parse().unwrap();
        let mut interp = Interpreter::new(VecSink::default());
        interp.set_base_dir(Some(dir.path().to_path_buf()));
        let result = interp.run(&program);
        assert!(result.is_ok(), "load with base_dir failed: {result:?}");
    }

    #[test]
    fn load_relative_without_base_dir_uses_cwd() {
        let result = run_source("constructor { sound s = load(\"nonexistent.wav\"); }");
        assert!(result.is_err());
    }

    // --- Sound analysis methods on non-Sound ---

    #[test]
    fn bpm_on_non_sound_errors() {
        let result = run_source("meta { println << \"x\".bpm(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    #[test]
    fn key_on_non_sound_errors() {
        let result = run_source("meta { println << \"x\".key(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    #[test]
    fn duration_on_non_sound_errors() {
        let result = run_source("meta { println << \"x\".duration(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    #[test]
    fn sample_rate_on_non_sound_errors() {
        let result = run_source("meta { println << \"x\".sampleRate(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    #[test]
    fn channels_on_non_sound_errors() {
        let result = run_source("meta { println << \"x\".channels(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    #[test]
    fn num_samples_on_non_sound_errors() {
        let result = run_source("meta { println << \"x\".numSamples(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    #[test]
    fn array_samples_on_non_sound_errors() {
        let result = run_source("meta { println << \"x\".arraySamples(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    #[test]
    fn array_samples_over_limit_errors() {
        let big_data = vec![0.0_f32; 10_000_001];
        let sample = Arc::new(Sample {
            data: big_data,
            sample_rate: 44100,
            channels: 1,
            duration_secs: 226.76,
        });
        let sound = Value::Sound {
            data_arc: Arc::new(sample.data.clone()),
            sample,
            id: 1,
            name: "big".into(),
        };
        let call = MethodCall {
            object: Box::new(Expr::Identifier("s".into(), dummy_span())),
            method: "arraySamples".into(),
            args: vec![],
            span: dummy_span(),
        };
        let interp = Interpreter::new(VecSink::default());
        let err = interp.method_array_samples(&sound, &call).unwrap_err();
        assert!(err.message.contains("10000001"), "{}", err.message);
        assert!(err.message.contains("limit is 10000000"), "{}", err.message);
    }

    #[test]
    fn array_samples_at_limit_succeeds() {
        let data = vec![0.5_f32; 10_000_000];
        let sample = Arc::new(Sample {
            data: data.clone(),
            sample_rate: 44100,
            channels: 1,
            duration_secs: 226.76,
        });
        let sound = Value::Sound {
            data_arc: Arc::new(data),
            sample,
            id: 1,
            name: "exact".into(),
        };
        let call = MethodCall {
            object: Box::new(Expr::Identifier("s".into(), dummy_span())),
            method: "arraySamples".into(),
            args: vec![],
            span: dummy_span(),
        };
        let interp = Interpreter::new(VecSink::default());
        let result = interp.method_array_samples(&sound, &call);
        assert!(result.is_ok());
    }

    #[test]
    fn array_samples_small_produces_correct_values() {
        let data = vec![0.25_f32, -0.5, 1.0];
        let sample = Arc::new(Sample {
            data: data.clone(),
            sample_rate: 8000,
            channels: 1,
            duration_secs: 0.000_375,
        });
        let sound = Value::Sound {
            data_arc: Arc::new(data),
            sample,
            id: 1,
            name: "tiny".into(),
        };
        let call = MethodCall {
            object: Box::new(Expr::Identifier("s".into(), dummy_span())),
            method: "arraySamples".into(),
            args: vec![],
            span: dummy_span(),
        };
        let interp = Interpreter::new(VecSink::default());
        let result = interp.method_array_samples(&sound, &call).unwrap();
        match result {
            Value::Set { name, items } => {
                assert_eq!(name, "tiny::samples");
                assert_eq!(items.len(), 3);
                assert!(matches!(items[0], Value::Float(v) if (v - 0.25).abs() < 1e-6));
                assert!(matches!(items[1], Value::Float(v) if (v + 0.5).abs() < 1e-6));
                assert!(matches!(items[2], Value::Float(v) if (v - 1.0).abs() < 1e-6));
            }
            other => panic!("expected Set, got {other:?}"),
        }
    }

    #[test]
    fn peak_on_non_sound_errors() {
        let result = run_source("meta { println << \"x\".peak(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    #[test]
    fn rms_on_non_sound_errors() {
        let result = run_source("meta { println << \"x\".rms(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    // --- play/stop method on non-Sound ---

    #[test]
    fn play_method_on_non_sound_errors() {
        let result = run_source("constructor { println << \"x\".play(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    #[test]
    fn stop_method_on_non_sound_errors() {
        let result = run_source("constructor { println << \"x\".stop(); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    // --- play() function with non-Sound ---

    #[test]
    fn play_fn_with_non_sound_errors() {
        let result = run_source("realtime { play(42); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("expected Sound"));
    }

    // --- Member access on Set ---

    #[test]
    fn set_member_access_bad_property_errors() {
        // We can't easily create a Set in Doni syntax directly yet,
        // so this tests the internal path.
        let result = run_source("meta { println << \"x\".nope; }");
        assert!(result.is_err());
    }

    // --- Generic var decl ---

    #[test]
    fn generic_var_decl_accepts_any_value() {
        // vector<double> should accept any value
        let (_, _, output) = run_source("meta { vector<double> x = 42; println << x; }").unwrap();
        assert_eq!(output.lines[0], "42\n");
    }

    // --- Gain/volume with non-numeric arg ---

    #[test]
    fn gain_non_numeric_arg_errors() {
        let result = run_source("meta { println << \"x\".gain(\"loud\"); }");
        assert!(result.is_err());
    }

    // --- Reverb/delay on non-Sound ---

    #[test]
    fn reverb_on_non_sound_errors() {
        let result = run_source("constructor { println << \"x\".reverb(0.5); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    #[test]
    fn delay_on_non_sound_errors() {
        let result = run_source("constructor { println << \"x\".delay(0.5); }");
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("requires Sound"));
    }

    // --- Real sounds ---

    /// Write a mono 8 kHz WAV with `frames` samples and return its directory
    /// (kept alive by the caller) and path.
    fn wav_fixture(frames: usize) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..frames {
            writer
                .write_sample(if i % 2 == 0 { 8000_i16 } else { -8000 })
                .unwrap();
        }
        writer.finalize().unwrap();
        (dir, path.display().to_string().replace('\\', "\\\\"))
    }

    fn run_with_sound(frames: usize, body: &str) -> Result<(VecSink, Output), DoniError> {
        let (_dir, path) = wav_fixture(frames);
        let source = format!("constructor {{\n    sound s = load(\"{path}\")\n{body}\n}}\n");
        run_source(&source).map(|(_, sink, output)| (sink, output))
    }

    #[test]
    fn sound_methods_on_real_sample() {
        let (sink, output) = run_with_sound(
            4,
            "s.play()\nplay(s)\ns.gain(0.5)\ns.stop()\ns.reverb(0.3)\ns.delay(0.2)\n\
             println << s.bpm() << s.key() << s.duration() << s.sampleRate()\n\
             println << s.channels() << s.numSamples() << s.peak() << s.rms() << s.name",
        )
        .unwrap();
        assert!(matches!(sink.commands[0], AudioCommand::Play { .. }));
        assert!(matches!(sink.commands[1], AudioCommand::Play { .. }));
        assert!(matches!(sink.commands[2], AudioCommand::SetVolume { .. }));
        assert!(matches!(sink.commands[3], AudioCommand::Stop { .. }));
        assert_eq!(output.lines.len(), 2);
        assert!(output.lines[1].starts_with("14"), "{:?}", output.lines);
    }

    #[test]
    fn play_clones_arc_not_data() {
        let (_dir, path) = wav_fixture(100);
        let source = format!(
            "constructor {{\n    sound s = load(\"{path}\")\n    s.play()\n    s.play()\n    play(s)\n}}\n"
        );
        let (_, sink, _) = run_source(&source).unwrap();
        let plays: Vec<_> = sink
            .commands
            .iter()
            .filter_map(|c| match c {
                AudioCommand::Play { data, .. } => Some(data),
                _ => None,
            })
            .collect();
        assert_eq!(plays.len(), 3);
        assert!(Arc::ptr_eq(plays[0], plays[1]));
        assert!(Arc::ptr_eq(plays[1], plays[2]));
    }

    #[test]
    fn data_arc_matches_sample_content() {
        let (_dir, path) = wav_fixture(4);
        let source = format!("constructor {{\n    sound s = load(\"{path}\")\n    s.play()\n}}\n");
        let (_, sink, _) = run_source(&source).unwrap();
        match &sink.commands[0] {
            AudioCommand::Play { data, .. } => {
                assert_eq!(data.len(), 4);
                assert!(data.iter().all(|s| s.abs() > 0.0));
            }
            other => panic!("expected Play, got {other:?}"),
        }
    }

    #[test]
    fn multiple_plays_no_extra_allocation() {
        let (_dir, path) = wav_fixture(1000);
        let source = format!(
            "constructor {{\n    sound s = load(\"{path}\")\n    s.play()\n    s.play()\n    s.play()\n    s.play()\n    s.play()\n}}\n"
        );
        let (_, sink, _) = run_source(&source).unwrap();
        let arcs: Vec<_> = sink
            .commands
            .iter()
            .filter_map(|c| match c {
                AudioCommand::Play { data, .. } => Some(Arc::as_ptr(data)),
                _ => None,
            })
            .collect();
        assert_eq!(arcs.len(), 5);
        assert!(arcs.windows(2).all(|w| w[0] == w[1]));
    }

    #[test]
    fn empty_sample_has_zero_bpm() {
        let (_, output) = run_with_sound(0, "println << s.bpm()").unwrap();
        assert_eq!(output.lines, ["0\n"]);
    }

    #[test]
    fn sample_array_supports_index_and_loop() {
        let (_, output) = run_with_sound(
            2,
            "vector<double> xs = s.arraySamples()\nprintln << xs.0\n\
             for (const auto& v : xs) {\n    println << v\n}",
        )
        .unwrap();
        assert_eq!(output.lines.len(), 3);
    }

    #[test]
    fn sample_array_bad_member_access() {
        let out_of_bounds =
            run_with_sound(2, "vector<double> xs = s.arraySamples()\nprintln << xs.9").unwrap_err();
        assert!(out_of_bounds.message.contains("out of bounds"));

        let unknown = run_with_sound(
            2,
            "vector<double> xs = s.arraySamples()\nprintln << xs.size",
        )
        .unwrap_err();
        assert!(unknown.message.contains("Set has no property"));
    }

    #[test]
    fn unknown_sound_property_is_an_error() {
        let err = run_with_sound(1, "println << s.volume").unwrap_err();
        assert!(err.message.contains("Sound has no property"));
    }

    #[test]
    fn method_missing_argument_is_an_error() {
        let err = run_with_sound(1, "s.gain()").unwrap_err();
        assert!(err.message.contains("requires argument"));
    }

    #[test]
    fn gain_rejects_negative_infinity() {
        let err = run_with_sound(1, "s.gain(linear_to_db(0.0))").unwrap_err();
        assert!(
            err.message.contains("NaN or Inf"),
            "expected NaN/Inf error, got: {}",
            err.message
        );
    }

    #[test]
    fn reverb_rejects_nan_inf() {
        let err = run_with_sound(1, "s.reverb(linear_to_db(0.0))").unwrap_err();
        assert!(
            err.message.contains("NaN or Inf"),
            "expected NaN/Inf error, got: {}",
            err.message
        );
    }

    #[test]
    fn delay_rejects_nan_inf() {
        let err = run_with_sound(1, "s.delay(linear_to_db(0.0))").unwrap_err();
        assert!(
            err.message.contains("NaN or Inf"),
            "expected NaN/Inf error, got: {}",
            err.message
        );
    }

    #[test]
    fn stdlib_function_call() {
        let (_, _, output) = run_source("meta {\n    println << abs(2.5)\n}").unwrap();
        assert_eq!(output.lines, ["2.5\n"]);
    }

    #[test]
    fn stdlib_function_error_is_reported() {
        let err = run_source("meta {\n    println << abs()\n}").unwrap_err();
        assert!(err.message.contains("takes 1 argument"));
    }

    #[test]
    fn skit_accepts_sound() {
        run_with_sound(1, "skit beat = s\nprintln << beat.name").unwrap();
    }

    #[test]
    fn stdlib_argument_error_is_reported() {
        let err = run_source("meta {\n    println << abs(nosuch())\n}").unwrap_err();
        assert!(err.message.contains("nosuch"));
    }
}
