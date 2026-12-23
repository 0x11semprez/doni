//! Abstract syntax tree types for Doni programs.
//!
//! A Doni program has three optional top-level blocks (constructor, meta,
//! realtime) plus free-standing statements and function declarations.
//! The AST mirrors this structure. Every node carries a [`Span`] so error
//! messages can point back to the original source location.

use crate::lexer::Span;

/// Root of the AST. Represents one complete Doni source file.
#[derive(Debug, Clone)]
pub struct Program {
    /// `use` import declarations at the top of the file.
    pub uses: Vec<UseDecl>,
    /// The `constructor` block: runs once at startup to load samples
    /// and set up sound sets.
    pub constructor: Option<Block>,
    /// The `meta` block: static metadata and analysis declarations.
    pub meta: Option<Block>,
    /// The `realtime` block: runs in a loop for live audio processing.
    pub realtime: Option<Block>,
    pub span: Span,
    /// Statements and function declarations written outside any block,
    /// in source order. They run once, before `constructor`.
    pub top_level: Vec<Statement>,
}

/// A `use std::thread::{ constructor, realtime }` import.
#[derive(Debug, Clone)]
pub struct UseDecl {
    /// Path segments, e.g. `["std", "thread", "constructor"]`.
    pub path: Vec<String>,
    pub span: Span,
}

/// A named top-level block (constructor, meta, or realtime).
#[derive(Debug, Clone)]
pub struct Block {
    pub kind: BlockKind,
    pub statements: Vec<Statement>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Constructor,
    Meta,
    Realtime,
}

/// A single statement in Doni: variable declaration, expression, control
/// flow, function declaration, or return.
#[derive(Debug, Clone)]
pub enum Statement {
    VarDecl(VarDecl),
    ExprStmt(Expr),
    Return(Span),
    PrintLn(PrintLn),
    ForLoop(ForLoop),
    TypedDecl(TypedDecl),
    If(IfStmt),
    Switch(SwitchStmt),
    While(WhileLoop),
    CFor(Box<CForLoop>),
    /// `return expr;` with a value.
    ReturnValue(Expr, Span),
    /// A function declared at the top of the file.
    Function(FunctionDecl),
}

#[derive(Debug, Clone)]
pub struct VarDecl {
    pub type_name: TypeName,
    pub name: String,
    pub initializer: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TypeName {
    Sound,
    Skit,
    Generic { name: String, type_param: String },
}

#[derive(Debug, Clone)]
pub struct PrintLn {
    pub keyword: String,
    pub parts: Vec<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ForLoop {
    pub binding: ForBinding,
    pub iterable: Expr,
    pub body: Vec<Statement>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ForBinding {
    pub is_const: bool,
    pub is_auto: bool,
    pub is_ref: bool,
    pub name: String,
}

/// An expression: anything that produces a value.
#[derive(Debug, Clone)]
pub enum Expr {
    StringLiteral(String, Span),
    IntLiteral(i64, Span),
    FloatLiteral(f64, Span),
    Identifier(String, Span),
    FunctionCall(FunctionCall),
    MethodCall(MethodCall),
    MemberAccess(MemberAccess),
    ErrorPropagate(Box<Self>, Span),
    Binary(BinaryExpr),
    Unary(UnaryExpr),
    Assign(AssignExpr),
    Index(IndexExpr),
    IncDec(IncDecExpr),
    List(Vec<Self>, Span),
}

#[derive(Debug, Clone)]
pub struct FunctionCall {
    pub name: String,
    pub namespace: Option<String>,
    pub args: Vec<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct MethodCall {
    pub object: Box<Expr>,
    pub method: String,
    pub args: Vec<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct MemberAccess {
    pub object: Box<Expr>,
    pub member: String,
    pub span: Span,
}

/// Binary operator: arithmetic, comparison or logic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    And,
    Or,
}

/// Prefix operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

/// `left op right`. The span points at the operator.
#[derive(Debug, Clone)]
pub struct BinaryExpr {
    pub op: BinaryOp,
    pub left: Box<Expr>,
    pub right: Box<Expr>,
    pub span: Span,
}

/// `op operand`. The span points at the operator.
#[derive(Debug, Clone)]
pub struct UnaryExpr {
    pub op: UnaryOp,
    pub operand: Box<Expr>,
    pub span: Span,
}

/// `target = value` or `target op= value`. `op` is `None` for plain `=`.
#[derive(Debug, Clone)]
pub struct AssignExpr {
    pub target: Box<Expr>,
    pub op: Option<BinaryOp>,
    pub value: Box<Expr>,
    pub span: Span,
}

/// `object[index]`. The span points at `[`.
#[derive(Debug, Clone)]
pub struct IndexExpr {
    pub object: Box<Expr>,
    pub index: Box<Expr>,
    pub span: Span,
}

/// `target++` or `target--`. Evaluates to the old value.
#[derive(Debug, Clone)]
pub struct IncDecExpr {
    pub target: Box<Expr>,
    pub increment: bool,
    pub span: Span,
}

/// Declaration with a primitive or container type, `auto`, `const` or `&`.
#[derive(Debug, Clone)]
pub struct TypedDecl {
    pub ty: DeclType,
    pub is_const: bool,
    pub is_ref: bool,
    pub name: String,
    pub initializer: Option<Expr>,
    pub span: Span,
}

/// Declared type of a typed variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclType {
    Auto,
    Int,
    Float,
    Double,
    LLInt,
    LLFloat,
    String,
    StringView,
    Vector(Box<Self>),
    RingBuffer(Box<Self>, usize),
    Buffer(Box<Self>, usize),
}

/// `if (c) { } el (c) { } e { }`. The first branch is the `if`, the
/// others are `el` branches, tried in order.
#[derive(Debug, Clone)]
pub struct IfStmt {
    pub branches: Vec<CondBranch>,
    pub else_body: Option<Vec<Statement>>,
    pub span: Span,
}

/// A condition and the body that runs when it holds.
#[derive(Debug, Clone)]
pub struct CondBranch {
    pub condition: Expr,
    pub body: Vec<Statement>,
}

/// `switch (subject) { case v: ... default: ... }`, with no fallthrough.
#[derive(Debug, Clone)]
pub struct SwitchStmt {
    pub subject: Expr,
    pub arms: Vec<SwitchArm>,
    pub span: Span,
}

/// One body of a `switch` and every label stacked in front of it.
#[derive(Debug, Clone)]
pub struct SwitchArm {
    pub values: Vec<Expr>,
    pub is_default: bool,
    pub body: Vec<Statement>,
}

/// `while (condition) { }`.
#[derive(Debug, Clone)]
pub struct WhileLoop {
    pub condition: Expr,
    pub body: Vec<Statement>,
    pub span: Span,
}

/// `for (init; condition; step) { }`. A missing step after a declared
/// loop variable is filled in by the parser as `i++`.
#[derive(Debug, Clone)]
pub struct CForLoop {
    pub init: Option<Box<Statement>>,
    pub condition: Option<Expr>,
    pub step: Option<Expr>,
    pub body: Vec<Statement>,
    pub span: Span,
}

/// A parameter or return type: `const vector<double>&`, `void`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeRef {
    pub kind: SigType,
    pub is_const: bool,
    pub is_ref: bool,
}

/// Type named in a function signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SigType {
    Void,
    Sound,
    Skit,
    Decl(DeclType),
}

/// One function parameter: `float input`.
#[derive(Debug, Clone)]
pub struct Param {
    pub type_ref: TypeRef,
    pub name: String,
    pub span: Span,
}

/// `[specifier] type name(params) [specifier] { body }`.
#[derive(Debug, Clone)]
pub struct FunctionDecl {
    pub name: String,
    pub return_type: TypeRef,
    pub params: Vec<Param>,
    pub body: Vec<Statement>,
    pub nodiscard: bool,
    pub noexcept: bool,
    pub span: Span,
}
