//! Restored pinned acceptance tests from `master:Tst/UnitTests/TypeChecker/MultiErrorAcceptanceTest.cs`.
//!
//! Each `.p` fixture under `Tst/RegressionTests/Feature3Exprs/StaticError/` exercises a specific
//! P 3.0+ multi-error cascade-suppression or recovery rule, pinning both `--strict-errors` count
//! and default collecting-mode count.

use std::path::{Path, PathBuf};

struct PinnedCase {
    name: &'static str,
    rel_path: &'static str,
    expected_strict: usize,
    expected_collecting: usize,
}

const PINNED_CASES: &[PinnedCase] = &[
    PinnedCase {
        name: "MultipleErrors (4 sibling stmts)",
        rel_path: "Tst/RegressionTests/Feature3Exprs/StaticError/MultipleErrors/MultipleErrors.p",
        expected_strict: 1,
        expected_collecting: 4,
    },
    PinnedCase {
        name: "NestedExprErrors (combiner rule)",
        rel_path: "Tst/RegressionTests/Feature3Exprs/StaticError/NestedExprErrors/NestedExprErrors.p",
        expected_strict: 1,
        expected_collecting: 2,
    },
    PinnedCase {
        name: "ForeachBodyErrors (body visit)",
        rel_path: "Tst/RegressionTests/Feature3Exprs/StaticError/ForeachBodyErrors/ForeachBodyErrors.p",
        expected_strict: 1,
        expected_collecting: 2,
    },
    PinnedCase {
        name: "MultiMachineErrors (per-machine pass-3)",
        rel_path: "Tst/RegressionTests/Feature3Exprs/StaticError/MultiMachineErrors/MultiMachineErrors.p",
        expected_strict: 1,
        expected_collecting: 3,
    },
    PinnedCase {
        name: "MultiFunctionPerMachine (per-fn pass-3)",
        rel_path: "Tst/RegressionTests/Feature3Exprs/StaticError/MultiFunctionPerMachine/MultiFunctionPerMachine.p",
        expected_strict: 1,
        expected_collecting: 3,
    },
    PinnedCase {
        name: "CtorArgErrors (args before lookup)",
        rel_path: "Tst/RegressionTests/Feature3Exprs/StaticError/CtorArgErrors/CtorArgErrors.p",
        expected_strict: 1,
        expected_collecting: 3,
    },
    PinnedCase {
        name: "FunCallArgErrors (Function branch)",
        rel_path: "Tst/RegressionTests/Feature3Exprs/StaticError/FunCallArgErrors/FunCallArgErrors.p",
        expected_strict: 1,
        expected_collecting: 4,
    },
    PinnedCase {
        name: "GotoRecoveryErrors (rvalue visit)",
        rel_path: "Tst/RegressionTests/Feature3Exprs/StaticError/GotoRecoveryErrors/GotoRecoveryErrors.p",
        expected_strict: 1,
        expected_collecting: 4,
    },
    PinnedCase {
        name: "SpecReceiveBodyError (spec recovery)",
        rel_path: "Tst/RegressionTests/Feature3Exprs/StaticError/SpecReceiveBodyError/SpecReceiveBodyError.p",
        expected_strict: 1,
        expected_collecting: 3,
    },
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

#[test]
fn all_pinned_multi_error_fixtures_exist() {
    let root = repo_root();
    for case in PINNED_CASES {
        let p = root.join(case.rel_path);
        assert!(
            p.is_file(),
            "missing pinned multi-error fixture '{}' at {}",
            case.name,
            p.display()
        );
    }
}

#[test]
fn pinned_strict_and_collecting_error_counts() {
    let root = repo_root();
    for case in PINNED_CASES {
        let path = root.join(case.rel_path);
        let src = std::fs::read_to_string(&path).expect("read fixture");
        let mut sm = p_span::SourceMap::new();
        let fid = sm.add_file(case.rel_path, src.clone());
        let parsed = p_syntax::parse(fid, &src);
        assert!(
            parsed.errors.is_empty(),
            "unexpected parse errors in '{}': {:?}",
            case.name,
            parsed.errors
        );

        let (_, strict_diag) = p_sema::analyze(&sm, std::slice::from_ref(&parsed.file), false);
        assert_eq!(
            strict_diag.error_count(),
            case.expected_strict,
            "strict error count mismatch for '{}': {:?}",
            case.name,
            strict_diag.diagnostics
        );

        let (_, collect_diag) = p_sema::analyze(&sm, std::slice::from_ref(&parsed.file), true);
        assert_eq!(
            collect_diag.error_count(),
            case.expected_collecting,
            "collecting error count mismatch for '{}': {:?}",
            case.name,
            collect_diag.diagnostics
        );
    }
}
