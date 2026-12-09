use crate::audio::{CycleCommand, RealtimeProgram};
use crate::error::{DoniError, ErrorKind};
use crate::interpreter::Value;
use crate::parser::ast::{Block, Expr, MethodCall, Statement};
use std::collections::HashMap;
use std::sync::Arc;

/// Compile a realtime block into a `RealtimeProgram` for the audio thread.
///
/// Takes the environment snapshot from the interpreter (sample IDs and
/// constant values set in constructor) and walks the realtime block to
/// produce cycle commands.
#[allow(clippy::implicit_hasher)]
pub fn compile_realtime(
    block: &Block,
    env: &HashMap<String, Value>,
) -> Result<RealtimeProgram, DoniError> {
    let mut commands = Vec::new();
    for stmt in &block.statements {
        compile_statement(stmt, env, &mut commands)?;
    }
    Ok(RealtimeProgram::new(commands))
}

fn compile_statement(
    stmt: &Statement,
    env: &HashMap<String, Value>,
    commands: &mut Vec<CycleCommand>,
) -> Result<(), DoniError> {
    match stmt {
        Statement::ExprStmt(expr) => {
            compile_expr(expr, env, commands)?;
        }
        Statement::If(if_stmt) => {
            for branch in &if_stmt.branches {
                for s in &branch.body {
                    compile_statement(s, env, commands)?;
                }
            }
            for s in if_stmt.else_body.iter().flatten() {
                compile_statement(s, env, commands)?;
            }
        }
        Statement::CFor(cf) => {
            for s in &cf.body {
                compile_statement(s, env, commands)?;
            }
        }
        Statement::ForLoop(f) => {
            for s in &f.body {
                compile_statement(s, env, commands)?;
            }
        }
        Statement::Switch(sw) => {
            for arm in &sw.arms {
                for s in &arm.body {
                    compile_statement(s, env, commands)?;
                }
            }
        }
        Statement::VarDecl(_)
        | Statement::TypedDecl(_)
        | Statement::Return(_)
        | Statement::ReturnValue(_, _)
        | Statement::Function(_)
        | Statement::PrintLn(_)
        | Statement::While(_) => {}
    }
    Ok(())
}

fn compile_expr(
    expr: &Expr,
    env: &HashMap<String, Value>,
    commands: &mut Vec<CycleCommand>,
) -> Result<Option<u64>, DoniError> {
    match expr {
        Expr::MethodCall(call) => compile_method_call(call, env, commands),
        Expr::FunctionCall(_)
        | Expr::StringLiteral(..)
        | Expr::IntLiteral(..)
        | Expr::FloatLiteral(..)
        | Expr::Identifier(..)
        | Expr::MemberAccess(_)
        | Expr::ErrorPropagate(..)
        | Expr::Binary(_)
        | Expr::Unary(_)
        | Expr::Assign(_)
        | Expr::Index(_)
        | Expr::IncDec(_)
        | Expr::List(..) => Ok(None),
    }
}

struct ResolvedSound {
    id: u64,
    data: Arc<Vec<f32>>,
    sample_rate: u32,
    channels: u16,
}

fn compile_method_call(
    call: &MethodCall,
    env: &HashMap<String, Value>,
    commands: &mut Vec<CycleCommand>,
) -> Result<Option<u64>, DoniError> {
    let resolved = resolve_sound(&call.object, env)?;
    let Some(sound) = resolved else {
        return Ok(None);
    };

    match call.method.as_str() {
        "play" => {
            commands.push(CycleCommand::Play {
                sample_id: sound.id,
                data: sound.data,
                sample_rate: sound.sample_rate,
                channels: sound.channels,
            });
            Ok(Some(sound.id))
        }
        "gain" | "volume" => {
            if let Some(volume) = resolve_float(&call.args, env) {
                #[allow(clippy::cast_possible_truncation)]
                commands.push(CycleCommand::SetVolume {
                    sample_id: sound.id,
                    volume: volume as f32,
                });
            }
            Ok(Some(sound.id))
        }
        "stop" | "reverb" | "delay" | "eq" => Ok(Some(sound.id)),
        _ => Ok(None),
    }
}

fn resolve_sound(
    expr: &Expr,
    env: &HashMap<String, Value>,
) -> Result<Option<ResolvedSound>, DoniError> {
    match expr {
        Expr::Identifier(name, span) => match env.get(name.as_str()) {
            Some(Value::Sound { id, sample, .. }) => Ok(Some(ResolvedSound {
                id: *id,
                data: Arc::new(sample.data.clone()),
                sample_rate: sample.sample_rate,
                channels: sample.channels,
            })),
            Some(_) => Ok(None),
            None => Err(DoniError::new(
                ErrorKind::Runtime,
                format!("undefined variable '{name}' in realtime block"),
            )
            .with_location(crate::error::SourceLocation {
                line: span.line,
                column: span.column,
                file: None,
                source_line: None,
            })),
        },
        _ => Ok(None),
    }
}

fn resolve_float(args: &[Expr], env: &HashMap<String, Value>) -> Option<f64> {
    let first = args.first()?;
    match first {
        Expr::FloatLiteral(v, _) => Some(*v),
        Expr::IntLiteral(v, _) => Some(*v as f64),
        Expr::Identifier(name, _) => match env.get(name.as_str()) {
            Some(Value::Float(v)) => Some(*v),
            Some(Value::Int(v)) => Some(*v as f64),
            _ => None,
        },
        _ => None,
    }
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
    use crate::lexer::Lexer;
    use crate::parser::ast::Program;
    use crate::parser::parse::Parser;
    use crate::sample::Sample;
    use std::sync::Arc;

    fn parse_realtime(source: &str) -> Block {
        let tokens = Lexer::new(source).tokenize().unwrap();
        let program: Program = Parser::new(tokens).parse().unwrap();
        program.realtime.unwrap()
    }

    fn test_env() -> HashMap<String, Value> {
        let mut env = HashMap::new();
        let sample = Sample {
            data: vec![0.0; 100],
            sample_rate: 44100,
            channels: 1,
            duration_secs: 0.0,
        };
        env.insert(
            "drums".to_string(),
            Value::Sound {
                sample: Arc::new(sample.clone()),
                id: 1,
                name: "drums".to_string(),
            },
        );
        env.insert(
            "bass".to_string(),
            Value::Sound {
                sample: Arc::new(sample.clone()),
                id: 2,
                name: "bass".to_string(),
            },
        );
        env.insert(
            "pad".to_string(),
            Value::Sound {
                sample: Arc::new(sample),
                id: 3,
                name: "pad".to_string(),
            },
        );
        env.insert("masterGain".to_string(), Value::Float(0.8));
        env.insert("bpm".to_string(), Value::Int(128));
        env
    }

    #[test]
    fn empty_realtime_compiles() {
        let block = parse_realtime("realtime {}");
        let program = compile_realtime(&block, &HashMap::new()).unwrap();
        assert!(program.is_empty());
    }

    #[test]
    fn play_compiles_to_cycle_command() {
        let block = parse_realtime("realtime { drums.play(); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert_eq!(program.commands().len(), 1);
        assert!(matches!(
            program.commands()[0],
            CycleCommand::Play { sample_id: 1, .. }
        ));
    }

    #[test]
    fn gain_compiles_with_literal() {
        let block = parse_realtime("realtime { drums.gain(0.5); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert_eq!(program.commands().len(), 1);
        assert!(matches!(
            program.commands()[0],
            CycleCommand::SetVolume { sample_id: 1, volume } if (volume - 0.5).abs() < f32::EPSILON
        ));
    }

    #[test]
    fn gain_compiles_with_variable() {
        let block = parse_realtime("realtime { drums.gain(masterGain); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert_eq!(program.commands().len(), 1);
        assert!(matches!(
            program.commands()[0],
            CycleCommand::SetVolume { sample_id: 1, volume } if (volume - 0.8).abs() < f32::EPSILON
        ));
    }

    #[test]
    fn gain_with_int_literal() {
        let block = parse_realtime("realtime { drums.gain(1); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert!(matches!(
            program.commands()[0],
            CycleCommand::SetVolume { sample_id: 1, volume } if (volume - 1.0).abs() < f32::EPSILON
        ));
    }

    #[test]
    fn gain_with_int_variable() {
        let block = parse_realtime("realtime { drums.gain(bpm); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert!(matches!(
            program.commands()[0],
            CycleCommand::SetVolume { sample_id: 1, volume } if (volume - 128.0).abs() < f32::EPSILON
        ));
    }

    #[test]
    fn multiple_commands() {
        let block = parse_realtime(
            "realtime {\n    drums.play();\n    bass.play();\n    drums.gain(0.6);\n}",
        );
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert_eq!(program.commands().len(), 3);
    }

    #[test]
    fn reverb_compiles_to_nothing() {
        let block = parse_realtime("realtime { drums.reverb(0.3, 0.1); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert!(program.is_empty());
    }

    #[test]
    fn delay_compiles_to_nothing() {
        let block = parse_realtime("realtime { drums.delay(0.5, 0.3); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert!(program.is_empty());
    }

    #[test]
    fn undefined_variable_errors() {
        let block = parse_realtime("realtime { unknown.play(); }");
        let env = test_env();
        let result = compile_realtime(&block, &env);
        assert!(result.is_err());
        assert!(result.unwrap_err().message.contains("undefined"));
    }

    #[test]
    fn non_sound_variable_skipped() {
        let block = parse_realtime("realtime { masterGain.play(); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert!(program.is_empty());
    }

    #[test]
    fn if_body_compiled() {
        let block = parse_realtime(
            "realtime {\n    if (true) {\n        drums.play();\n    } e {\n        bass.play();\n    }\n}",
        );
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert_eq!(program.commands().len(), 2);
    }

    #[test]
    fn for_body_compiled() {
        let block = parse_realtime(
            "realtime {\n    for (int i = 0; i < 8; i++) {\n        drums.play();\n    }\n}",
        );
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert_eq!(program.commands().len(), 1);
    }

    #[test]
    fn for_each_body_compiled() {
        let block = parse_realtime(
            "realtime {\n    for (auto& s : tracks) {\n        drums.play();\n    }\n}",
        );
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert_eq!(program.commands().len(), 1);
    }

    #[test]
    fn switch_body_compiled() {
        let block = parse_realtime(
            "realtime {\n    switch (mode) {\n        case 1:\n            drums.play();\n        default:\n            bass.play();\n    }\n}",
        );
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert_eq!(program.commands().len(), 2);
    }

    #[test]
    fn var_decl_ignored() {
        let block = parse_realtime("realtime { int x = 42; }");
        let program = compile_realtime(&block, &HashMap::new()).unwrap();
        assert!(program.is_empty());
    }

    #[test]
    fn typed_decl_ignored() {
        let block = parse_realtime("realtime { float g = 0.5; }");
        let program = compile_realtime(&block, &HashMap::new()).unwrap();
        assert!(program.is_empty());
    }

    #[test]
    fn thread_example_compiles() {
        let source = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/thread.doni"),
        )
        .unwrap();
        let tokens = Lexer::new(&source).tokenize().unwrap();
        let program: Program = Parser::new(tokens).parse().unwrap();
        let block = program.realtime.unwrap();
        let env = test_env();
        let compiled = compile_realtime(&block, &env).unwrap();
        assert!(!compiled.is_empty());
    }

    #[test]
    fn gain_with_unresolvable_expr_skipped() {
        let block = parse_realtime("realtime { drums.gain(1 + 2); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert!(program.is_empty());
    }

    #[test]
    fn volume_alias_works() {
        let block = parse_realtime("realtime { drums.volume(0.7); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert_eq!(program.commands().len(), 1);
        assert!(matches!(
            program.commands()[0],
            CycleCommand::SetVolume { sample_id: 1, .. }
        ));
    }

    #[test]
    fn unknown_method_skipped() {
        let block = parse_realtime("realtime { drums.wobble(); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert!(program.is_empty());
    }

    #[test]
    fn stop_method_skipped() {
        let block = parse_realtime("realtime { drums.stop(); }");
        let env = test_env();
        let program = compile_realtime(&block, &env).unwrap();
        assert!(program.is_empty());
    }

    #[test]
    fn non_identifier_receiver_skipped() {
        use crate::lexer::Span;
        use crate::parser::ast::{Block, BlockKind};
        let span = Span {
            start: 0,
            end: 1,
            line: 1,
            column: 1,
        };
        let call = Expr::MethodCall(MethodCall {
            object: Box::new(Expr::IntLiteral(42, span.clone())),
            method: "play".to_string(),
            args: vec![],
            span: span.clone(),
        });
        let block = Block {
            kind: BlockKind::Realtime,
            statements: vec![Statement::ExprStmt(call)],
            span,
        };
        let program = compile_realtime(&block, &HashMap::new()).unwrap();
        assert!(program.is_empty());
    }

    #[test]
    fn gain_with_string_variable_no_volume() {
        let mut env = test_env();
        env.insert("label".to_string(), Value::String("hi".to_string()));
        let block = parse_realtime("realtime { drums.gain(label); }");
        let program = compile_realtime(&block, &env).unwrap();
        assert!(program.is_empty());
    }

    #[test]
    fn list_expr_as_statement_skipped() {
        use crate::lexer::Span;
        use crate::parser::ast::{Block, BlockKind};
        let span = Span {
            start: 0,
            end: 1,
            line: 1,
            column: 1,
        };
        let list = Expr::List(vec![Expr::IntLiteral(1, span.clone())], span.clone());
        let block = Block {
            kind: BlockKind::Realtime,
            statements: vec![Statement::ExprStmt(list)],
            span,
        };
        let program = compile_realtime(&block, &HashMap::new()).unwrap();
        assert!(program.is_empty());
    }
}
