//! Token and trivia definitions for the P modeling language.

use p_span::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriviaKind {
    LineComment,
    BlockComment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trivia {
    pub kind: TriviaKind,
    pub span: Span,
}

/// Lossless side-table of comments indexed in ascending byte-offset order.
/// Used by `p fmt` and `p-lsp` without complicating the AST or parser hot path.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TriviaMap {
    items: Vec<Trivia>,
}

impl TriviaMap {
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    pub fn push(&mut self, trivia: Trivia) {
        self.items.push(trivia);
    }

    pub fn items(&self) -> &[Trivia] {
        &self.items
    }

    /// Returns all comments whose start offset lies in `[start, end)`.
    pub fn in_range(&self, start: u32, end: u32) -> &[Trivia] {
        let lo = self.items.partition_point(|t| t.span.start < start);
        let hi = self.items.partition_point(|t| t.span.start < end);
        &self.items[lo..hi]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    // Type keywords
    Any,
    Bool,
    Enum,
    Event,
    EventSet,
    Float,
    Int,
    Machine,
    Interface,
    Map,
    Set,
    StringKw,
    Seq,
    Data,

    // Core keywords
    Announce,
    As,
    Assert,
    Assume,
    Break,
    Case,
    Choose,
    Cold,
    Continue,
    Creates,
    Default,
    Defer,
    Do,
    Else,
    Entry,
    Exit,
    Foreach,
    Format,
    Fun,
    Goto,
    Halt,
    Hot,
    If,
    Ignore,
    In,
    Keys,
    New,
    Observes,
    On,
    Param,
    Pairwise,
    Print,
    Raise,
    Receive,
    Receives,
    Return,
    Scenario,
    Send,
    Sends,
    Sizeof,
    Spec,
    Start,
    State,
    This,
    To,
    Type,
    Values,
    Var,
    While,
    Wise,
    With,

    // Verification / PLean keywords
    Invariant,
    Axiom,
    Ghost,
    Is,
    Inflight,
    Targets,
    Sent,
    Proof,
    Prove,
    Using,
    Lemma,
    Theorem,
    Except,
    Requires,
    Ensures,
    Forall,
    Exists,
    InitCondition,
    Pure,

    // Module-system keywords
    Module,
    Implementation,
    Test,
    ParamTest,
    Refines,
    Compose,
    Union,
    HideE,
    HideI,
    Rename,
    Safe,
    Main,

    // Literals
    True,
    False,
    Null,
    IntLit,
    StringLit,
    FStringLit,    // f"a"
    FStringOpen,   // f"a {
    FStringMiddle, // } b {
    FStringClose,  // } c"

    // Identifier
    Ident,

    // Operators & punctuation
    FairNondet, // $$
    Nondet,     // $
    Bang,       // !
    AndAnd,     // &&
    OrOr,       // ||
    Implies,    // ==>
    Iff,        // <==>
    FatArrow,   // =>
    Precedes,   // ≺ or <~
    EqEq,       // ==
    NotEq,      // !=
    Le,         // <=
    Ge,         // >=
    Lt,         // <
    Gt,         // >
    RArrow,     // ->
    Eq,         // =
    PlusEq,     // +=
    MinusEq,    // -=
    StarEq,     // *=
    SlashEq,    // /=
    PercentEq,  // %=
    Plus,       // +
    Minus,      // -
    Star,       // *
    Slash,      // /
    Percent,    // %
    LBrace,     // {
    RBrace,     // }
    LBrack,     // [
    RBrack,     // ]
    LParen,     // (
    RParen,     // )
    Semi,       // ;
    Comma,      // ,
    Dot,        // .
    DotDot,     // .. (only to report it)
    Question,   // ? (only to report it)
    DotDotLt,   // ..<
    Colon,      // :

    Eof,
}

impl TokenKind {
    /// `=`, `+=` and the like.
    pub fn is_assignment(self) -> bool {
        use TokenKind::*;
        matches!(self, Eq | PlusEq | MinusEq | StarEq | SlashEq | PercentEq)
    }

    pub fn keyword(word: &str) -> Option<TokenKind> {
        use TokenKind::*;
        Some(match word {
            // Types
            "any" => Any,
            "bool" => Bool,
            "enum" => Enum,
            "event" => Event,
            "eventset" => EventSet,
            "float" => Float,
            "int" => Int,
            "machine" => Machine,
            "interface" => Interface,
            "map" => Map,
            "set" => Set,
            "string" => StringKw,
            "seq" => Seq,
            "data" => Data,

            // Core
            "announce" => Announce,
            "as" => As,
            "assert" => Assert,
            "assume" => Assume,
            "break" => Break,
            "case" => Case,
            "choose" => Choose,
            "cold" => Cold,
            "continue" => Continue,
            "creates" => Creates,
            "default" => Default,
            "defer" => Defer,
            "do" => Do,
            "else" => Else,
            "entry" => Entry,
            "exit" => Exit,
            "foreach" => Foreach,
            "format" => Format,
            "fun" => Fun,
            "goto" => Goto,
            "halt" => Halt,
            "hot" => Hot,
            "if" => If,
            "ignore" => Ignore,
            "in" => In,
            "keys" => Keys,
            "new" => New,
            "observes" => Observes,
            "on" => On,
            "param" => Param,
            "pairwise" => Pairwise,
            "print" => Print,
            "raise" => Raise,
            "receive" => Receive,
            "receives" => Receives,
            "return" => Return,
            "scenario" => Scenario,
            "send" => Send,
            "sends" => Sends,
            "sizeof" => Sizeof,
            "spec" => Spec,
            "start" => Start,
            "state" => State,
            "this" => This,
            "to" => To,
            "type" => Type,
            "values" => Values,
            "var" => Var,
            "while" => While,
            "wise" => Wise,
            "with" => With,

            // Verification / PLean
            "invariant" => Invariant,
            "axiom" => Axiom,
            "is" => Is,
            "inflight" => Inflight,
            "targets" => Targets,
            "sent" => Sent,
            "Proof" => Proof,
            "prove" => Prove,
            "using" => Using,
            "Lemma" => Lemma,
            "Theorem" => Theorem,
            "except" => Except,
            "requires" => Requires,
            "ensures" => Ensures,
            "forall" => Forall,
            "exists" => Exists,
            "pure" => Pure,

            // Module system
            "module" => Module,
            "implementation" => Implementation,
            "test" => Test,
            "paramtest" => ParamTest,
            "refines" => Refines,
            "compose" => Compose,
            "union" => Union,
            "hidee" => HideE,
            "hidei" => HideI,
            "rename" => Rename,
            "safe" => Safe,
            "main" => Main,

            // Literals
            "true" => True,
            "false" => False,
            "null" => Null,
            _ => return None,
        })
    }

    pub fn is_keyword(self) -> bool {
        use TokenKind::*;
        !matches!(
            self,
            IntLit
                | StringLit
                | FStringLit
                | FStringOpen
                | FStringMiddle
                | FStringClose
                | Ident
                | FairNondet
                | Nondet
                | Bang
                | AndAnd
                | OrOr
                | Implies
                | Iff
                | FatArrow
                | Precedes
                | EqEq
                | NotEq
                | Le
                | Ge
                | Lt
                | Gt
                | RArrow
                | Eq
                | PlusEq
                | MinusEq
                | StarEq
                | SlashEq
                | PercentEq
                | Plus
                | Minus
                | Star
                | Slash
                | Percent
                | LBrace
                | RBrace
                | LBrack
                | RBrack
                | LParen
                | RParen
                | Semi
                | Comma
                | Dot
                | DotDot
                | Question
                | DotDotLt
                | Colon
                | Eof
        )
    }

    pub fn describe(self) -> &'static str {
        use TokenKind::*;
        match self {
            Any => "'any'",
            Bool => "'bool'",
            Enum => "'enum'",
            Event => "'event'",
            EventSet => "'eventset'",
            Float => "'float'",
            Int => "'int'",
            Machine => "'machine'",
            Interface => "'interface'",
            Map => "'map'",
            Set => "'set'",
            StringKw => "'string'",
            Seq => "'seq'",
            Data => "'data'",
            Announce => "'announce'",
            As => "'as'",
            Assert => "'assert'",
            Assume => "'assume'",
            Break => "'break'",
            Case => "'case'",
            Choose => "'choose'",
            Cold => "'cold'",
            Continue => "'continue'",
            Creates => "'creates'",
            Default => "'default'",
            Defer => "'defer'",
            Do => "'do'",
            Else => "'else'",
            Entry => "'entry'",
            Exit => "'exit'",
            Foreach => "'foreach'",
            Format => "'format'",
            Fun => "'fun'",
            Goto => "'goto'",
            Halt => "'halt'",
            Hot => "'hot'",
            If => "'if'",
            Ignore => "'ignore'",
            In => "'in'",
            Keys => "'keys'",
            New => "'new'",
            Observes => "'observes'",
            On => "'on'",
            Param => "'param'",
            Pairwise => "'pairwise'",
            Print => "'print'",
            Raise => "'raise'",
            Receive => "'receive'",
            Receives => "'receives'",
            Return => "'return'",
            Scenario => "'scenario'",
            Send => "'send'",
            Sends => "'sends'",
            Sizeof => "'sizeof'",
            Spec => "'spec'",
            Start => "'start'",
            State => "'state'",
            This => "'this'",
            To => "'to'",
            Type => "'type'",
            Values => "'values'",
            Var => "'var'",
            While => "'while'",
            Wise => "'wise'",
            With => "'with'",
            Invariant => "'invariant'",
            Axiom => "'axiom'",
            Ghost => "'ghost'",
            Is => "'is'",
            Inflight => "'inflight'",
            Targets => "'targets'",
            Sent => "'sent'",
            Proof => "'Proof'",
            Prove => "'prove'",
            Using => "'using'",
            Lemma => "'Lemma'",
            Theorem => "'Theorem'",
            Except => "'except'",
            Requires => "'requires'",
            Ensures => "'ensures'",
            Forall => "'forall'",
            Exists => "'exists'",
            InitCondition => "'init-condition'",
            Pure => "'pure'",
            Module => "'module'",
            Implementation => "'implementation'",
            Test => "'test'",
            ParamTest => "'paramtest'",
            Refines => "'refines'",
            Compose => "'compose'",
            Union => "'union'",
            HideE => "'hidee'",
            HideI => "'hidei'",
            Rename => "'rename'",
            Safe => "'safe'",
            Main => "'main'",
            True => "'true'",
            False => "'false'",
            Null => "'null'",
            IntLit => "integer literal",
            StringLit | FStringLit | FStringOpen => "string literal",
            FStringMiddle | FStringClose => "'}'",
            Ident => "identifier",
            FairNondet => "'$$'",
            Nondet => "'$'",
            Bang => "'!'",
            AndAnd => "'&&'",
            OrOr => "'||'",
            Implies => "'==>'",
            Iff => "'<==>'",
            FatArrow => "'=>'",
            Precedes => "'≺'",
            EqEq => "'=='",
            NotEq => "'!='",
            Le => "'<='",
            Ge => "'>='",
            Lt => "'<'",
            Gt => "'>'",
            RArrow => "'->'",
            Eq => "'='",
            PlusEq => "'+='",
            MinusEq => "'-='",
            StarEq => "'*='",
            SlashEq => "'/='",
            PercentEq => "'%='",
            Plus => "'+'",
            Minus => "'-'",
            Star => "'*'",
            Slash => "'/'",
            Percent => "'%'",
            LBrace => "'{'",
            RBrace => "'}'",
            LBrack => "'['",
            RBrack => "']'",
            LParen => "'('",
            RParen => "')'",
            Semi => "';'",
            Comma => "','",
            Dot => "'.'",
            DotDot => "'..'",
            Question => "'?'",
            DotDotLt => "'..<'",
            Colon => "':'",
            Eof => "end of file",
        }
    }
}
