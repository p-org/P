#![forbid(unsafe_code)]
//! Zero-I/O, trivia-preserving lexer, error-recovering parser, and AST for P.

pub mod ast;
pub mod fmt;
pub mod lexer;
pub mod parser;
pub mod token;

pub use fmt::{FormatOptions, format_p, format_p_with_projects};
pub use lexer::{LexOutput, is_name, lex};
pub use p_diag::did_you_mean;
pub use parser::{ParseOutput, names_used, parse, parse_with_projects};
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

    #[test]
    fn syx1_while_unbraced_body_not_swallowed_by_done_with_or_decreasing() {
        let mut sm = SourceMap::new();
        let src = r#"
machine M {
  fun decreasing(i: int) {}
  start state S {
    entry {
      var i: int;
      var done_with: bool;
      while (i < 5)
        decreasing(i);
      i = 100;
      while (!done_with)
        done_with = true;
      while (i < 5)
        invariant i <= 5;
        done_with i >= 5;
        decreasing 5 - i;
      {
        i = i + 1;
      }
    }
  }
}
"#;
        let fid = sm.add_file("syx1.p", src);
        let out = parse(fid, src);
        assert!(out.errors.is_empty(), "unexpected errors: {:?}", out.errors);
        let ast::TopDecl::Machine(m) = &out.file.decls[0] else {
            panic!("expected machine");
        };
        let ast::StateItem::Entry(ast::HandlerRef::Anon(h), _) = &m.states[0].items[0] else {
            panic!("expected entry");
        };
        // Expect 4 statements: while(decreasing(i)), i = 100, while(done_with = true), while(with clauses)
        assert_eq!(h.body.stmts.len(), 4, "stmts: {:?}", h.body.stmts);
        match &h.body.stmts[0] {
            ast::Stmt::While {
                done_with,
                decreasing,
                body,
                ..
            } => {
                assert!(done_with.is_none());
                assert!(decreasing.is_none());
                assert!(matches!(body.as_ref(), ast::Stmt::FunCall { .. }));
            }
            other => panic!("expected first while, got {other:?}"),
        }
        assert!(matches!(h.body.stmts[1], ast::Stmt::Assign { .. }));
        match &h.body.stmts[2] {
            ast::Stmt::While {
                done_with,
                decreasing,
                body,
                ..
            } => {
                assert!(done_with.is_none());
                assert!(decreasing.is_none());
                assert!(matches!(body.as_ref(), ast::Stmt::Assign { .. }));
            }
            other => panic!("expected second while, got {other:?}"),
        }
        match &h.body.stmts[3] {
            ast::Stmt::While {
                invariants,
                done_with,
                decreasing,
                ..
            } => {
                assert_eq!(invariants.len(), 1);
                assert!(done_with.is_some());
                assert!(decreasing.is_some());
            }
            other => panic!("expected third while with clauses, got {other:?}"),
        }
    }

    #[test]
    fn syx2_test_assume_received_parses_and_formats_idempotently() {
        let src = r#"param received: bool;
machine M {
    start state S {}
}
test param (received in [true, false]) assume (received) tc [main = M]: { M };
test param (received in [true, false]) assume received tc2 [main = M]: { M };
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("syx2.p", src);
        let out = parse(fid, src);
        assert!(out.errors.is_empty(), "unexpected errors: {:?}", out.errors);
        let fmt1 = format_p(src, &FormatOptions::default()).expect("format_p pass 1");
        assert!(
            fmt1.contains("assume (received) tc"),
            "expected parens kept around assume (received), got:\n{fmt1}"
        );
        let reparsed = parse(fid, &fmt1);
        assert!(
            reparsed.errors.is_empty(),
            "reparse errors: {:?}\n{fmt1}",
            reparsed.errors
        );
        let fmt2 = format_p(&fmt1, &FormatOptions::default()).expect("format_p pass 2");
        assert_eq!(fmt1, fmt2, "formatter must be idempotent");
    }

    #[test]
    fn syx3_targets_binds_tighter_than_unary_not_and_looser_than_postfix() {
        let mut sm = SourceMap::new();
        let src = r#"
event eA;
machine N {}
invariant t1: forall (e: eA, n: N) :: !e targets n;
invariant t2: forall (e1: eA, e2: eA) :: e2 targets e1.acceptor;
invariant t3: forall (e: eA, m: seq[N]) :: !e targets m[0];
"#;
        let fid = sm.add_file("syx3.p", src);
        let out = parse(fid, src);
        assert!(out.errors.is_empty(), "unexpected errors: {:?}", out.errors);
        let ast::TopDecl::Invariant(inv1) = &out.file.decls[2] else {
            panic!("expected inv1");
        };
        let ast::Expr::Quant { body: body1, .. } = &inv1.body else {
            panic!("expected quant");
        };
        assert!(
            matches!(
                body1.as_ref(),
                ast::Expr::Unary {
                    op: ast::UnaryOp::Not,
                    expr,
                    ..
                } if matches!(expr.as_ref(), ast::Expr::Targets { .. })
            ),
            "expected !(e targets n), got {body1:?}"
        );
        let ast::TopDecl::Invariant(inv2) = &out.file.decls[3] else {
            panic!("expected inv2");
        };
        let ast::Expr::Quant { body: body2, .. } = &inv2.body else {
            panic!("expected quant");
        };
        assert!(
            matches!(
                body2.as_ref(),
                ast::Expr::Targets { target, .. } if matches!(target.as_ref(), ast::Expr::FieldAccess { .. })
            ),
            "expected e2 targets (e1.acceptor), got {body2:?}"
        );
        let fmt1 = format_p(src, &FormatOptions::default()).expect("format_p pass 1");
        let fmt2 = format_p(&fmt1, &FormatOptions::default()).expect("format_p pass 2");
        assert_eq!(fmt1, fmt2);
    }

    #[test]
    fn syx4_contextual_forall_exists_received_stateof_and_twise_assume() {
        let mut sm = SourceMap::new();
        let src = r#"
param x, y: bool;
machine M {
  fun exists(): bool { return true; }
  fun forall(a: int): int { return a; }
  fun received(a: int, b: int): int { return a + b; }
  fun stateOf(): int { return 0; }
  start state S {
    entry {
      var b: bool;
      var r: int;
      b = exists();
      r = forall(1);
      r = received(1, 2);
      r = stateOf();
    }
  }
}
invariant recv_field: forall (a: (f: event)) :: received (a).f;
test param (x in [true, false], y in [true, false]) assume x && y (2 wise) tc [main = M]: { M };
"#;
        let fid = sm.add_file("syx4.p", src);
        let out = parse(fid, src);
        assert!(out.errors.is_empty(), "unexpected errors: {:?}", out.errors);
        let ast::TopDecl::Invariant(inv) = &out.file.decls[2] else {
            panic!("expected invariant");
        };
        let ast::Expr::Quant { body, .. } = &inv.body else {
            panic!("expected quant");
        };
        assert!(
            matches!(
                body.as_ref(),
                ast::Expr::Received(inner, _) if matches!(inner.as_ref(), ast::Expr::FieldAccess { .. })
            ),
            "expected received((a).f), got {body:?}"
        );
        let ast::TopDecl::Test(td) = &out.file.decls[3] else {
            panic!("expected test decl");
        };
        assert_eq!(td.twise, Some(ast::TWise::Wise(2)));
        assert_eq!(td.name.as_str(), "tc");
    }

    #[test]
    fn syx5_contextual_ghost_paxiom_and_init_holds_subtraction() {
        let mut sm = SourceMap::new();
        let src = r#"
paxiom ax1: true;
init-holds true;
init-condition true;
ghost event eG;
machine M {
  var ghost: int;
  var paxiom: int;
  var init: int;
  var holds: int;
  var condition: int;
  start state S {
    entry {
      var x: int;
      ghost = 1;
      paxiom = 2;
      x = init-holds;
      x = init-condition;
      ghost send this, eG;
    }
  }
}
"#;
        let fid = sm.add_file("syx5.p", src);
        let out = parse(fid, src);
        assert!(out.errors.is_empty(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.file.decls.len(), 5);
        let fmt1 = format_p(src, &FormatOptions::default()).expect("format_p pass 1");
        let fmt2 = format_p(&fmt1, &FormatOptions::default()).expect("format_p pass 2");
        assert_eq!(fmt1, fmt2);
    }

    #[test]
    fn syx6_rparen_comment_preserved_inside_outer_paren() {
        let src = "machine M {\n    start state S {\n        entry {\n            if ((true) /* note */) {\n                return;\n            }\n        }\n    }\n}\n";
        let fmt1 = format_p(src, &FormatOptions::default()).expect("format_p pass 1");
        assert!(
            fmt1.contains("if (true /* note */) {"),
            "expected /* note */ inside outer ')', got:\n{fmt1}"
        );
        let fmt2 = format_p(&fmt1, &FormatOptions::default()).expect("format_p pass 2");
        assert_eq!(fmt1, fmt2);
    }

    #[test]
    fn syx7_rejects_overflowing_float_literals() {
        let mut sm = SourceMap::new();
        let huge = "9".repeat(400);
        let src =
            format!("machine M {{ start state S {{ entry {{ var f: float; f = {huge}.0; }} }} }}");
        let fid = sm.add_file("syx7.p", &src);
        let out = parse(fid, &src);
        assert!(
            out.errors
                .iter()
                .any(|e| e.message.contains("float literal") && e.message.contains("out of range")),
            "expected float overflow diagnostic, got: {:?}",
            out.errors
        );
    }
}
