use crate::lexer::Span;

#[derive(Debug, Clone)]
pub struct Program {
    pub uses: Vec<UseDecl>,
    pub constructor: Option<Block>,
    pub meta: Option<Block>,
    pub realtime: Option<Block>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UseDecl {
    pub path: Vec<String>,
    pub span: Span,
}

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

#[derive(Debug, Clone)]
pub enum Statement {
    VarDecl(VarDecl),
    ExprStmt(Expr),
    Return(Span),
    PrintLn(PrintLn),
    ForLoop(ForLoop),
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
