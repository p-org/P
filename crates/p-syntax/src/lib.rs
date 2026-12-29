#![forbid(unsafe_code)]
//! Zero-I/O, trivia-preserving lexer, error-recovering parser, AST, and typo suggestions for P.

pub mod ast;
pub mod fmt;
pub mod lexer;
pub mod parser;
pub mod suggest;
pub mod token;

pub use fmt::{FormatOptions, format_p};
pub use lexer::{LexOutput, lex};
pub use parser::{ParseOutput, parse};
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
    fn parses_plean_verification_and_ghost_constructs() {
        let mut sm = SourceMap::new();
        let src = r#"
ghost event eGhost: option[int];
paxiom quorum_nonempty: true;
init-holds forall (n: Node) :: stateOf(n) == 0;
machine Node {
  ghost var log: seq[int];
  start state Idle {
    entry {
      var i: int;
      while (i < 5)
        invariant bound: i <= 5;
        done_with i >= 5;
        decreasing 5 - i;
      {
        ghost send this, eGhost, i;
        i = i + 1;
      }
    }
  }
}
Theorem safety {
  invariant causal: forall (p: ePing, q: ePong) :: received(q) ==> p ≺ q && p <~ q;
}
"#;
        let fid = sm.add_file("plean_ext.p", src);
        let out = parse(fid, src);
        assert!(out.errors.is_empty(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.file.decls.len(), 5);
    }

    #[test]
    fn rejects_retired_refines_and_float_ctor_with_e0090() {
        let mut sm = SourceMap::new();
        let src = r#"
machine M {
  start state S {
    entry {
      var x: float;
      x = float(1, 2);
    }
  }
}
test t1 [main=M]: {M} refines {M};
"#;
        let fid = sm.add_file("retired.p", src);
        let out = parse(fid, src);
        assert_eq!(out.errors.len(), 2);
        assert!(out.errors.iter().all(|e| e.code == Some("E0090")));
    }

    #[test]
    fn damerau_levenshtein_handles_case_and_transposition() {
        let cands = ["eWrite", "eRead", "Client", "Server"];
        assert_eq!(did_you_mean("eWirte", cands), Some("eWrite"));
        assert_eq!(did_you_mean("ewrite", cands), Some("eWrite"));
        assert_eq!(did_you_mean("Serevr", cands), Some("Server"));
        assert_eq!(did_you_mean("completelyDifferent", cands), None);
    }

    #[test]
    fn enforces_max_nesting_depth_without_stack_overflow() {
        let mut sm = SourceMap::new();
        let open = "(".repeat(160);
        let close = ")".repeat(160);
        let src = format!(
            "machine M {{ start state S {{ entry {{ var x: int; x = {open}1{close}; }} }} }}"
        );
        let fid = sm.add_file("deep.p", &src);
        let out = parse(fid, &src);
        assert!(
            out.errors
                .iter()
                .any(|e| e.message.contains("nesting is too deep")),
            "expected nesting depth diagnostic, got: {:?}",
            out.errors
        );
    }

    #[test]
    fn recovers_to_parse_sibling_decls_after_syntax_error() {
        let mut sm = SourceMap::new();
        let src = r#"
event eGood1;
event ;
event eGood2: int;
machine M {
  start state S {
    entry {
      var x: int;
      x = ;
      x = 42;
    }
  }
}
"#;
        let fid = sm.add_file("recover.p", src);
        let out = parse(fid, src);
        assert!(
            out.errors.len() >= 2,
            "expected >= 2 syntax errors, got: {:?}",
            out.errors
        );
        // Should still have parsed eGood1, Error, eGood2, and machine M.
        assert_eq!(out.file.decls.len(), 4);
    }

    #[test]
    fn allows_moderate_nesting_depth_up_to_128() {
        let mut sm = SourceMap::new();
        let open = "(".repeat(80);
        let close = ")".repeat(80);
        let src = format!(
            "machine M {{ start state S {{ entry {{ var x: int; x = {open}1{close}; }} }} }}"
        );
        let fid = sm.add_file("moderate_depth.p", &src);
        let out = parse(fid, &src);
        assert!(out.errors.is_empty(), "unexpected errors: {:?}", out.errors);
    }

    #[test]
    fn parses_contextual_prefix_received_and_ident_positions() {
        let mut sm = SourceMap::new();
        let src = r#"
event ePing;
event ePong;
machine M {
  var received: bool;
  fun exists() {}
  start state S {
    entry exists;
    on ePing do exists;
    on ePong goto S with exists;
    exit exists;
  }
}
module forall = { M };
paxiom forall: true;
Theorem safety {
  invariant causal: forall (p: ePing, q: ePong) :: received q && received(p) ==> p ≺ q;
}
Proof exists {
  prove safety;
}
"#;
        let fid = sm.add_file("ctx_received.p", src);
        let out = parse(fid, src);
        assert!(out.errors.is_empty(), "unexpected errors: {:?}", out.errors);
        // Ensure a plain variable named `received` still works in expressions.
        let var_src = r#"
machine V {
  var received: bool;
  start state S {
    entry {
      received = true;
      if (received && !received) {}
    }
  }
}
"#;
        let fid2 = sm.add_file("var_received.p", var_src);
        let out2 = parse(fid2, var_src);
        assert!(
            out2.errors.is_empty(),
            "unexpected errors: {:?}",
            out2.errors
        );
    }
}
