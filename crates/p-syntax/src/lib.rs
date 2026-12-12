#![forbid(unsafe_code)]
//! Zero-I/O, trivia-preserving lexer, AST, and typo suggestions for the P modeling language.

pub mod ast;
pub mod lexer;
pub mod suggest;
pub mod token;

pub use lexer::{LexOutput, lex};
pub use suggest::did_you_mean;
pub use token::{Token, TokenKind, Trivia, TriviaKind, TriviaMap};

#[cfg(test)]
mod tests {
    use super::*;
    use p_span::SourceMap;

    #[test]
    fn lexes_comments_into_lossless_trivia_map() {
        let mut sm = SourceMap::new();
        let src =
            "// header comment\nevent ePing; /* inline block */\n/* multi\nline */ machine M {}\n";
        let fid = sm.add_file("test.p", src);
        let out = lex(fid, src);
        assert!(out.errors.is_empty(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.trivia.items().len(), 3);
        assert_eq!(out.trivia.items()[0].kind, TriviaKind::LineComment);
        assert_eq!(
            sm.file(fid).slice(out.trivia.items()[0].span),
            "// header comment"
        );
        assert_eq!(out.trivia.items()[1].kind, TriviaKind::BlockComment);
        assert_eq!(
            sm.file(fid).slice(out.trivia.items()[1].span),
            "/* inline block */"
        );
        assert_eq!(out.trivia.items()[2].kind, TriviaKind::BlockComment);
        assert_eq!(
            sm.file(fid).slice(out.trivia.items()[2].span),
            "/* multi\nline */"
        );
    }

    #[test]
    fn lexes_multiline_strings_matching_upstream_grammar() {
        let mut sm = SourceMap::new();
        let src = "print \"line one\nline two \\\"quoted\\\"\";";
        let fid = sm.add_file("ml.p", src);
        let out = lex(fid, src);
        assert!(out.errors.is_empty(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.tokens[0].kind, TokenKind::Print);
        assert_eq!(out.tokens[1].kind, TokenKind::StringLit);
        assert_eq!(out.tokens[2].kind, TokenKind::Semi);
    }

    #[test]
    fn lexes_verification_and_ghost_keywords() {
        let mut sm = SourceMap::new();
        let src = "ghost event eG; init-condition true; init-holds true; paxiom true; Theorem T {}";
        let fid = sm.add_file("verif.p", src);
        let out = lex(fid, src);
        assert!(out.errors.is_empty());
        let kinds: Vec<TokenKind> = out.tokens.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Ghost,
                TokenKind::Event,
                TokenKind::Ident,
                TokenKind::Semi,
                TokenKind::InitCondition,
                TokenKind::True,
                TokenKind::Semi,
                TokenKind::InitCondition,
                TokenKind::True,
                TokenKind::Semi,
                TokenKind::Axiom,
                TokenKind::True,
                TokenKind::Semi,
                TokenKind::Theorem,
                TokenKind::Ident,
                TokenKind::LBrace,
                TokenKind::RBrace,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn damerau_levenshtein_handles_case_and_transposition() {
        let cands = ["eWrite", "eRead", "Client", "Server"];
        assert_eq!(did_you_mean("eWirte", cands), Some("eWrite"));
        assert_eq!(did_you_mean("ewrite", cands), Some("eWrite"));
        assert_eq!(did_you_mean("Serevr", cands), Some("Server"));
        assert_eq!(did_you_mean("completelyDifferent", cands), None);
    }
}
