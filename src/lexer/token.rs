//! Token types and source location tracking for the Doni lexer.

/// A range in the source text, with line and column for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// Byte offset where this token starts in the source.
    pub start: usize,
    /// Byte offset just past the end of this token.
    pub end: usize,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column number.
    pub column: usize,
}

/// A single lexed token: its kind, the original source text, and where
/// it appeared in the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    /// The exact source text that produced this token.
    pub lexeme: String,
    pub span: Span,
}

/// Every kind of token the Doni lexer can produce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    // Metadata
    Arrow,        // ->
    MetadataText, // text after -> on first line

    // Keywords
    Use,
    Std,
    Constructor,
    Realtime,
    Actual,
    Static,
    Set,
    Sound,
    Skit,
    Return,
    Play,
    Load,
    Cout,
    Endl,
    Init,
    Music,
    Meta,
    Mut,
    For,
    Const,
    Auto,

    // Literals
    StringLiteral,
    IntLiteral,
    FloatLiteral,

    // Identifiers
    Identifier,

    // Operators
    DoubleColon,      // ::
    Colon,            // :
    ShiftLeft,        // <<
    LessThan,         // <
    GreaterThan,      // >
    Equals,           // =
    Dot,              // .
    Comma,            // ,
    Semicolon,        // ;
    QuestionQuestion, // ??
    Ampersand,        // &

    // Delimiters
    LeftParen,  // (
    RightParen, // )
    LeftBrace,  // {
    RightBrace, // }

    // Special
    Comment,
    Eof,

    // Arithmetic, comparison, logic and assignment operators
    Plus,         // +
    Minus,        // -
    Star,         // *
    Slash,        // /
    Percent,      // %
    EqualEqual,   // ==
    BangEqual,    // !=
    LessEqual,    // <=
    GreaterEqual, // >=
    AndAnd,       // &&
    OrOr,         // ||
    Bang,         // !
    PlusEqual,    // +=
    MinusEqual,   // -=
    StarEqual,    // *=
    SlashEqual,   // /=
    PlusPlus,     // ++
    MinusMinus,   // --
    LeftBracket,  // [
    RightBracket, // ]
    // Control flow keywords
    If,
    El,
    E,
    Switch,
    Case,
    Default,
    While,
}

impl TokenKind {
    /// Map a string to its keyword token kind, if it is a reserved word.
    /// Returns `None` for identifiers that are not keywords.
    pub fn keyword_from_str(s: &str) -> Option<Self> {
        match s {
            "use" => Some(Self::Use),
            "std" => Some(Self::Std),
            "constructor" => Some(Self::Constructor),
            "realtime" => Some(Self::Realtime),
            "actual" => Some(Self::Actual),
            "static" => Some(Self::Static),
            "set" => Some(Self::Set),
            "sound" => Some(Self::Sound),
            "skit" => Some(Self::Skit),
            "return" => Some(Self::Return),
            "play" => Some(Self::Play),
            "load" => Some(Self::Load),
            "cout" => Some(Self::Cout),
            "endl" => Some(Self::Endl),
            "init" => Some(Self::Init),
            "music" => Some(Self::Music),
            "meta" => Some(Self::Meta),
            "mut" => Some(Self::Mut),
            "for" => Some(Self::For),
            "const" => Some(Self::Const),
            "auto" => Some(Self::Auto),
            "if" => Some(Self::If),
            "el" => Some(Self::El),
            "e" => Some(Self::E),
            "switch" => Some(Self::Switch),
            "case" => Some(Self::Case),
            "default" => Some(Self::Default),
            "while" => Some(Self::While),
            _ => None,
        }
    }
}
