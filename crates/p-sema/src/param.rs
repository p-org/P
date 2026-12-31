//! Pass 3B: Parametric testing (`param`, `assume`, `pairwise` / `twise`) constant expression
//! evaluator (`SimpleExprEval`) and combinatorial test-assignment generator (`ParamAssignment`).

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_syntax::ast::{BinOp, Expr, ParamVal, ProgramFile, TWise, TopDecl, UnaryOp};
use rustc_hash::FxHashSet;
use smol_str::SmolStr;

use crate::constants::simple_constants;
use crate::definitions::check_everything_is_defined;
use crate::effects::params_read;
use crate::env::AstIndex;
use crate::hir::{ConstVal, Program, TestId, VarId};
use crate::index::SymbolRef;
use crate::ty::PType;

fn defined_later(constant: &str) -> String {
    format!("a test gives '{constant}' its value after it has chosen its parameters")
}

/// Evaluates a simple constant expression over a `param` assignment store.
pub fn eval_simple_expr(
    store: &BTreeMap<SmolStr, ConstVal>,
    expr: &Expr,
) -> Result<ConstVal, String> {
    match expr {
        Expr::Bool(b, _) => Ok(ConstVal::Bool(*b)),
        Expr::Int(i, _) => Ok(ConstVal::Int(*i)),
        Expr::Ident(id) => store
            .get(&id.name)
            .cloned()
            .ok_or_else(|| format!("undefined param '{}' in assume expression", id.as_str())),
        Expr::Unary { op, expr, .. } => {
            let v = eval_simple_expr(store, expr)?;
            match (op, v) {
                (UnaryOp::Neg, ConstVal::Int(i)) => i
                    .checked_neg()
                    .map(ConstVal::Int)
                    .ok_or_else(|| "integer overflow in assume expression".to_string()),
                (UnaryOp::Not, ConstVal::Bool(b)) => Ok(ConstVal::Bool(!b)),
                _ => Err("type mismatch in unary assume expression".to_string()),
            }
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            let l = eval_simple_expr(store, lhs)?;
            let r = eval_simple_expr(store, rhs)?;
            match (op, l, r) {
                (BinOp::Add, ConstVal::Int(a), ConstVal::Int(b)) => a
                    .checked_add(b)
                    .map(ConstVal::Int)
                    .ok_or_else(|| "integer overflow in assume expression".to_string()),
                (BinOp::Sub, ConstVal::Int(a), ConstVal::Int(b)) => a
                    .checked_sub(b)
                    .map(ConstVal::Int)
                    .ok_or_else(|| "integer overflow in assume expression".to_string()),
                (BinOp::Mul, ConstVal::Int(a), ConstVal::Int(b)) => a
                    .checked_mul(b)
                    .map(ConstVal::Int)
                    .ok_or_else(|| "integer overflow in assume expression".to_string()),
                (BinOp::Div, ConstVal::Int(a), ConstVal::Int(b)) => {
                    if b == 0 {
                        Err("division by zero in assume expression".to_string())
                    } else {
                        a.checked_div(b)
                            .map(ConstVal::Int)
                            .ok_or_else(|| "integer overflow in assume expression".to_string())
                    }
                }
                (BinOp::Mod, ConstVal::Int(a), ConstVal::Int(b)) => {
                    if b == 0 {
                        Err("modulo by zero in assume expression".to_string())
                    } else {
                        a.checked_rem(b)
                            .map(ConstVal::Int)
                            .ok_or_else(|| "integer overflow in assume expression".to_string())
                    }
                }
                (BinOp::Lt, ConstVal::Int(a), ConstVal::Int(b)) => Ok(ConstVal::Bool(a < b)),
                (BinOp::Le, ConstVal::Int(a), ConstVal::Int(b)) => Ok(ConstVal::Bool(a <= b)),
                (BinOp::Gt, ConstVal::Int(a), ConstVal::Int(b)) => Ok(ConstVal::Bool(a > b)),
                (BinOp::Ge, ConstVal::Int(a), ConstVal::Int(b)) => Ok(ConstVal::Bool(a >= b)),
                (BinOp::Eq, ConstVal::Int(a), ConstVal::Int(b)) => Ok(ConstVal::Bool(a == b)),
                (BinOp::Eq, ConstVal::Bool(a), ConstVal::Bool(b)) => Ok(ConstVal::Bool(a == b)),
                (BinOp::Ne, ConstVal::Int(a), ConstVal::Int(b)) => Ok(ConstVal::Bool(a != b)),
                (BinOp::Ne, ConstVal::Bool(a), ConstVal::Bool(b)) => Ok(ConstVal::Bool(a != b)),
                (BinOp::And, ConstVal::Bool(a), ConstVal::Bool(b)) => Ok(ConstVal::Bool(a && b)),
                (BinOp::Or, ConstVal::Bool(a), ConstVal::Bool(b)) => Ok(ConstVal::Bool(a || b)),
                (BinOp::Implies, ConstVal::Bool(a), ConstVal::Bool(b)) => {
                    Ok(ConstVal::Bool(!a || b))
                }
                (BinOp::Iff, ConstVal::Bool(a), ConstVal::Bool(b)) => Ok(ConstVal::Bool(a == b)),
                _ => Err("type mismatch in binary assume expression".to_string()),
            }
        }
        _ => Err("unsupported expression in test assume clause".to_string()),
    }
}

/// Computes all `k`-element combinations of `items` (preserving order).
pub fn combinations<T: Clone>(items: &[T], k: usize) -> Vec<Vec<T>> {
    if k == 0 {
        return vec![Vec::new()];
    }
    if k > items.len() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = Vec::with_capacity(k);
    fn rec<T: Clone>(items: &[T], start: usize, k: usize, cur: &mut Vec<T>, out: &mut Vec<Vec<T>>) {
        if cur.len() == k {
            out.push(cur.clone());
            return;
        }
        let need = k - cur.len();
        for i in start..=(items.len() - need) {
            cur.push(items[i].clone());
            rec(items, i + 1, k, cur, out);
            cur.pop();
        }
    }
    rec(items, 0, k, &mut cur, &mut out);
    out
}

/// Generates parametric test assignments with optional `twise` greedy covering-array reduction
/// and `assume` filtering, matching P's `ParamAssignment.IterateAssignments`.
pub fn generate_assignments(
    params: &[(SmolStr, Vec<ConstVal>)],
    twise: Option<usize>,
    assume: Option<&Expr>,
    constants: &BTreeMap<SmolStr, ConstVal>,
) -> Result<Vec<BTreeMap<SmolStr, ConstVal>>, String> {
    if params.is_empty() {
        return Ok(Vec::new());
    }
    let all = cartesian_product(params, assume, constants)?;
    let Some(t) = twise else {
        return Ok(all);
    };
    if t == 0 || t >= params.len() {
        return Ok(all);
    }

    // Build all t-wise obligations across valid assignments.
    let indices: Vec<usize> = (0..params.len()).collect();
    let tuples = combinations(&indices, t);
    let mut uncovered: BTreeSet<(usize, Vec<ConstVal>)> = BTreeSet::new();
    for a in &all {
        for (ti, cols) in tuples.iter().enumerate() {
            let vals: Vec<ConstVal> = cols.iter().map(|&c| a[&params[c].0].clone()).collect();
            uncovered.insert((ti, vals));
        }
    }

    let mut chosen = Vec::new();
    while !uncovered.is_empty() {
        let mut best_idx = None;
        let mut best_gain = 0usize;
        for (idx, cand) in all.iter().enumerate() {
            let mut gain = 0usize;
            for (ti, cols) in tuples.iter().enumerate() {
                let vals: Vec<ConstVal> =
                    cols.iter().map(|&c| cand[&params[c].0].clone()).collect();
                if uncovered.contains(&(ti, vals)) {
                    gain += 1;
                }
            }
            if gain > best_gain {
                best_gain = gain;
                best_idx = Some(idx);
            }
        }
        let Some(bi) = best_idx else {
            break;
        };
        let picked = all[bi].clone();
        for (ti, cols) in tuples.iter().enumerate() {
            let vals: Vec<ConstVal> = cols.iter().map(|&c| picked[&params[c].0].clone()).collect();
            uncovered.remove(&(ti, vals));
        }
        chosen.push(picked);
    }
    Ok(chosen)
}

fn cartesian_product(
    params: &[(SmolStr, Vec<ConstVal>)],
    assume: Option<&Expr>,
    constants: &BTreeMap<SmolStr, ConstVal>,
) -> Result<Vec<BTreeMap<SmolStr, ConstVal>>, String> {
    let mut out = Vec::new();
    // The condition can also use constants.
    let mut cur = constants.clone();
    fn rec(
        params: &[(SmolStr, Vec<ConstVal>)],
        idx: usize,
        cur: &mut BTreeMap<SmolStr, ConstVal>,
        assume: Option<&Expr>,
        out: &mut Vec<BTreeMap<SmolStr, ConstVal>>,
    ) -> Result<(), String> {
        if idx == params.len() {
            if let Some(expr) = assume {
                match eval_simple_expr(cur, expr)? {
                    ConstVal::Bool(true) => out.push(cur.clone()),
                    ConstVal::Bool(false) => {}
                    _ => return Err("test assume clause must evaluate to bool".to_string()),
                }
            } else {
                out.push(cur.clone());
            }
            return Ok(());
        }
        let (name, vals) = &params[idx];
        for v in vals {
            cur.insert(name.clone(), v.clone());
            rec(params, idx + 1, cur, assume, out)?;
        }
        cur.remove(name);
        Ok(())
    }
    rec(params, 0, &mut cur, assume, &mut out)?;
    Ok(out)
}

/// The condition of a test with the full names of the constants and `param`s in it. The parameters
/// that the test declares itself (`own`) keep their names.
fn with_full_names(cond: &Expr, own: &BTreeMap<SmolStr, VarId>, prog: &Program) -> Expr {
    let mut cond = cond.clone();
    let mut parts = vec![&mut cond];
    while let Some(part) = parts.pop() {
        match part {
            Expr::Ident(name) if !own.contains_key(&name.name) => {
                let full = prog.full_name(name);
                // Without one, the message is about the name as it is written.
                if !full.is_empty() {
                    name.name = full;
                }
            }
            Expr::Unary { expr, .. } => parts.push(expr),
            Expr::Binary { lhs, rhs, .. } => parts.extend([&mut **lhs, &mut **rhs]),
            _ => {}
        }
    }
    cond
}

/// Validates and expands parametric tests (`[param ...]`, `assume`, `pairwise`/`twise`).
pub fn check_parametric_tests(
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let constants = simple_constants(prog);
    let mut misplaced = FxHashSet::default();
    for idx in 0..prog.tests.len() {
        let tid = TestId(idx as u32);
        let Some(&(file_idx, decl_idx)) = ast_index.test_ast.get(&tid) else {
            continue;
        };
        let TopDecl::Test(test_ast) = &files[file_idx].decls[decl_idx] else {
            continue;
        };
        let errors_before = diag.error_count();
        let is_block = test_ast.block.is_some();
        let open_constants: Vec<SmolStr> = prog.open_const_by_name.keys().cloned().collect();
        let wording = |message: String| {
            let unknown = |name: &&SmolStr| message.contains(&format!("undefined param '{name}'"));
            if let Some(name) = open_constants.iter().find(unknown) {
                return defined_later(name);
            }
            match is_block {
                true => (message.replace("assume expression", "`where` condition"))
                    .replace("test assume clause", "`where` condition"),
                false => message,
            }
        };

        let mut seen_params: BTreeSet<SmolStr> = BTreeSet::new();
        let mut param_domains: Vec<(SmolStr, Vec<ConstVal>)> = Vec::new();
        let mut param_var_ids: BTreeMap<SmolStr, VarId> = BTreeMap::new();

        for binding in &test_ast.params {
            // With a type, the test declares its own parameter.
            let full_name = match binding.ty {
                Some(_) => binding.name.name.clone(),
                None => prog.full_name(&binding.name),
            };
            if !seen_params.insert(full_name.clone()) {
                diag.report(
                    Diagnostic::error(
                        binding.name.span,
                        format!("duplicate param '{}' in test", binding.name.as_str()),
                    )
                    .with_code(codes::E_PARAM_ERROR),
                )?;
                continue;
            }
            let known = if binding.ty.is_some() {
                // Without a variable, `test_block.rs` has reported something about it.
                let mut own = prog.tests[idx].params.iter();
                let Some(&vid) = own.find(|v| prog.vars[v.0 as usize].name == binding.name.name)
                else {
                    continue;
                };
                Some(vid)
            } else {
                prog.global_param_by_name.get(&full_name).copied()
            };
            let Some(vid) = known else {
                diag.report(crate::with_did_you_mean(
                    Diagnostic::error(
                        binding.name.span,
                        format!("undefined global param '{}'", binding.name.as_str()),
                    )
                    .with_code(codes::E_PARAM_ERROR),
                    binding.name.as_str(),
                    prog.global_param_by_name.keys().map(SmolStr::as_str),
                ))?;
                continue;
            };
            if binding.ty.is_none() {
                prog.index
                    .record_ref(SymbolRef::Var(vid), binding.name.span);
            }
            param_var_ids.insert(full_name.clone(), vid);

            let expected_ty = prog.vars[vid.0 as usize].ty.clone();
            let mut vals = Vec::with_capacity(binding.values.len());
            let mut seen_vals: BTreeSet<ConstVal> = BTreeSet::new();
            for pv in &binding.values {
                let named;
                let pv = match pv {
                    ParamVal::Const(name) => {
                        if let Some(&id) = prog.const_by_name.get(&prog.full_name(name)) {
                            prog.index.record_ref(SymbolRef::Const(id), name.span);
                        }
                        named = match constants.get(&prog.full_name(name)) {
                            Some(ConstVal::Int(n)) => ParamVal::Int(*n, name.span),
                            Some(ConstVal::Bool(b)) => ParamVal::Bool(*b, name.span),
                            None => {
                                let is_open =
                                    prog.open_const_by_name.contains_key(&prog.full_name(name));
                                let text = match is_open {
                                    true => defined_later(name.as_str()),
                                    false => format!(
                                        "'{}' is not a constant of type 'int' or 'bool'",
                                        name.as_str()
                                    ),
                                };
                                diag.report(
                                    Diagnostic::error(name.span, text)
                                        .with_code(codes::E_PARAM_ERROR),
                                )?;
                                continue;
                            }
                        };
                        &named
                    }
                    other => other,
                };
                match (pv, &expected_ty) {
                    (ParamVal::Int(i, sp), PType::Int) => {
                        let cv = ConstVal::Int(*i);
                        if !seen_vals.insert(cv.clone()) {
                            diag.report(
                                Diagnostic::error(
                                    *sp,
                                    format!(
                                        "duplicate value '{i}' in param '{}'",
                                        binding.name.as_str()
                                    ),
                                )
                                .with_code(codes::E_PARAM_ERROR),
                            )?;
                        } else {
                            vals.push(cv);
                        }
                    }
                    (ParamVal::Bool(b, sp), PType::Bool) => {
                        let cv = ConstVal::Bool(*b);
                        if !seen_vals.insert(cv.clone()) {
                            diag.report(
                                Diagnostic::error(
                                    *sp,
                                    format!(
                                        "duplicate value '{b}' in param '{}'",
                                        binding.name.as_str()
                                    ),
                                )
                                .with_code(codes::E_PARAM_ERROR),
                            )?;
                        } else {
                            vals.push(cv);
                        }
                    }
                    (ParamVal::Int(_, sp) | ParamVal::Bool(_, sp), _) => {
                        diag.report(
                            Diagnostic::error(
                                *sp,
                                format!(
                                    "param value does not match declared type of '{}'",
                                    binding.name.as_str()
                                ),
                            )
                            .with_code(codes::E_PARAM_ERROR),
                        )?;
                    }
                    (ParamVal::Const(_), _) => unreachable!("replaced by its value"),
                }
            }
            param_domains.push((full_name, vals));
        }

        // Validate `twise` value (use declared count when all params resolved to avoid cascade).
        let effective_param_count = if param_domains.len() == test_ast.params.len() {
            param_domains.len()
        } else {
            test_ast.params.len()
        };
        let twise_k = match test_ast.twise {
            None => None,
            Some(TWise::Pairwise) => {
                if effective_param_count < 2 {
                    diag.report(
                        Diagnostic::error(
                            test_ast.span,
                            format!(
                                "pairwise testing requires at least 2 parameters, found {effective_param_count}"
                            ),
                        )
                        .with_code(codes::E_TWISE_ERROR),
                    )?;
                    None
                } else {
                    Some(2usize)
                }
            }
            Some(TWise::Wise(k)) => {
                let ku = k as usize;
                if ku == 0 || ku > effective_param_count {
                    diag.report(
                        Diagnostic::error(
                            test_ast.span,
                            if is_block && test_ast.params.is_empty() {
                                "`cover` is for tests with parameters".to_string()
                            } else if is_block {
                                format!(
                                    "`cover {k}` needs a number from 1 to {effective_param_count}, \
                                     the number of parameters"
                                )
                            } else {
                                format!(
                                    "invalid twise value {k} for {effective_param_count} parameter(s)"
                                )
                            },
                        )
                        .with_code(codes::E_TWISE_ERROR),
                    )?;
                    None
                } else {
                    Some(ku)
                }
            }
        };

        // An empty list of assignments must not look like a test without parameters: that one runs.
        let mut assume_excludes_all = false;
        let assume =
            (test_ast.assume.as_ref()).map(|cond| with_full_names(cond, &param_var_ids, prog));
        if !param_domains.is_empty() {
            match generate_assignments(&param_domains, twise_k, assume.as_ref(), &constants) {
                Ok(assigns) => {
                    assume_excludes_all = assigns.is_empty();
                    let mapped: Vec<BTreeMap<VarId, ConstVal>> = assigns
                        .into_iter()
                        .map(|m| {
                            m.into_iter()
                                .filter_map(|(k, v)| param_var_ids.get(&k).map(|&vid| (vid, v)))
                                .collect()
                        })
                        .collect();
                    prog.tests[idx].param_assignments = mapped;
                }
                Err(msg) => {
                    let cond = test_ast.assume.as_ref().filter(|_| is_block);
                    let span = cond.map_or(test_ast.span, |cond| cond.span());
                    diag.report(
                        Diagnostic::error(span, wording(msg)).with_code(codes::E_PARAM_ERROR),
                    )?;
                }
            }
        } else if let Some(assume_expr) = &assume {
            match eval_simple_expr(&constants, assume_expr) {
                Ok(ConstVal::Bool(holds)) => assume_excludes_all = !holds,
                Ok(_) => {
                    diag.report(
                        Diagnostic::error(
                            assume_expr.span(),
                            "test assume clause must evaluate to bool",
                        )
                        .with_code(codes::E_PARAM_ERROR),
                    )?;
                }
                Err(msg) => {
                    diag.report(
                        Diagnostic::error(assume_expr.span(), wording(msg))
                            .with_code(codes::E_PARAM_ERROR),
                    )?;
                }
            }
        }

        // An error above can leave a parameter without a value, so do not report that as well.
        if diag.error_count() > errors_before {
            continue;
        }
        if let Some(assume_expr) = &test_ast.assume
            && assume_excludes_all
        {
            diag.report(
                Diagnostic::error(
                    assume_expr.span(),
                    format!(
                        "test '{}' never runs: its {} excludes every combination of values",
                        test_ast.name.as_str(),
                        if is_block { "condition" } else { "assume" }
                    ),
                )
                .with_code(codes::E_PARAM_ERROR),
            )?;
        }
        check_params_have_values(TestId(idx as u32), &param_var_ids, is_block, prog, diag)?;
        if is_block {
            check_everything_is_defined(&prog.tests[idx], &mut misplaced, prog, diag)?;
        }
    }
    Ok(())
}

/// Reports every global `param` that the test's machines or monitors read and the test leaves
/// without a value.
fn check_params_have_values(
    tid: TestId,
    given: &BTreeMap<SmolStr, VarId>,
    is_block: bool,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let test = &prog.tests[tid.0 as usize];
    let Some(info) = &test.info else {
        return Ok(());
    };
    for (vid, (mid, span)) in params_read(prog, test.main, info, &test.checks) {
        let name = &prog.vars[vid.0 as usize].name;
        let reader = &prog.machines[mid.0 as usize].name;
        // The own parameter of a test with a block is another one, even with the same name.
        if !is_block && given.contains_key(name) {
            continue;
        }
        diag.report(
            Diagnostic::error(
                test.span,
                format!(
                    "test '{}' gives no value to global param '{name}', which '{reader}' reads",
                    test.name
                ),
            )
            .with_code(codes::E_PARAM_ERROR)
            .with_secondary(span, "read here")
            .with_help(if is_block {
                format!("declare '{name}' as a parameter of '{reader}' instead")
            } else {
                format!("list its values: `test param ({name} in [...])`")
            }),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use p_span::Span;
    use p_syntax::ast::Ident;

    fn int_e(v: i64) -> Expr {
        Expr::Int(v, Span::DUMMY)
    }

    fn bin(op: BinOp, l: Expr, r: Expr) -> Expr {
        Expr::Binary {
            op,
            lhs: Box::new(l),
            rhs: Box::new(r),
            span: Span::DUMMY,
        }
    }

    #[test]
    fn simple_expr_eval_arithmetic_and_comparisons() {
        let empty = BTreeMap::new();
        assert_eq!(
            eval_simple_expr(&empty, &bin(BinOp::Add, int_e(6), int_e(7))).unwrap(),
            ConstVal::Int(13)
        );
        assert_eq!(
            eval_simple_expr(&empty, &bin(BinOp::Sub, int_e(6), int_e(7))).unwrap(),
            ConstVal::Int(-1)
        );
        assert_eq!(
            eval_simple_expr(&empty, &bin(BinOp::Mul, int_e(6), int_e(7))).unwrap(),
            ConstVal::Int(42)
        );
        assert_eq!(
            eval_simple_expr(&empty, &bin(BinOp::Div, int_e(7), int_e(2))).unwrap(),
            ConstVal::Int(3)
        );
        assert_eq!(
            eval_simple_expr(&empty, &bin(BinOp::Mod, int_e(7), int_e(2))).unwrap(),
            ConstVal::Int(1)
        );
        assert_eq!(
            eval_simple_expr(&empty, &bin(BinOp::Eq, int_e(5), int_e(5))).unwrap(),
            ConstVal::Bool(true)
        );
        assert_eq!(
            eval_simple_expr(&empty, &bin(BinOp::Ne, int_e(5), int_e(5))).unwrap(),
            ConstVal::Bool(false)
        );
        assert_eq!(
            eval_simple_expr(&empty, &bin(BinOp::Lt, int_e(3), int_e(4))).unwrap(),
            ConstVal::Bool(true)
        );
        let nested = bin(BinOp::Add, bin(BinOp::Mul, int_e(2), int_e(3)), int_e(4));
        assert_eq!(
            eval_simple_expr(&empty, &nested).unwrap(),
            ConstVal::Int(10)
        );
    }

    #[test]
    fn param_assignment_combinations_and_twise_covering() {
        let c2 = combinations(&[1, 2, 3], 2);
        assert_eq!(c2, vec![vec![1, 2], vec![1, 3], vec![2, 3]]);

        let params = vec![
            (
                SmolStr::new_static("a"),
                vec![ConstVal::Int(1), ConstVal::Int(2)],
            ),
            (
                SmolStr::new_static("b"),
                vec![ConstVal::Int(1), ConstVal::Int(2), ConstVal::Int(3)],
            ),
            (
                SmolStr::new_static("c"),
                vec![ConstVal::Int(1), ConstVal::Int(2)],
            ),
        ];
        // t=1 covers all singletons in 3 tests; t=2 covers all 16 pairs in 6 tests; t=3 yields all 12.
        let t1 = generate_assignments(&params, Some(1), None, &BTreeMap::new()).unwrap();
        assert_eq!(t1.len(), 3);
        let t2 = generate_assignments(&params, Some(2), None, &BTreeMap::new()).unwrap();
        assert_eq!(t2.len(), 6);
        let t3 = generate_assignments(&params, Some(3), None, &BTreeMap::new()).unwrap();
        assert_eq!(t3.len(), 12);

        // Assume filter: a != c
        let assume = bin(
            BinOp::Ne,
            Expr::Ident(Ident::new("a", Span::DUMMY)),
            Expr::Ident(Ident::new("c", Span::DUMMY)),
        );
        let filtered =
            generate_assignments(&params, None, Some(&assume), &BTreeMap::new()).unwrap();
        assert_eq!(filtered.len(), 6);
        assert!(filtered.iter().all(|m| m["a"] != m["c"]));
    }

    #[test]
    fn simple_expr_eval_checked_arithmetic_prevents_overflow_panics() {
        let empty = BTreeMap::new();
        assert!(eval_simple_expr(&empty, &bin(BinOp::Div, int_e(i64::MIN), int_e(-1))).is_err());
        assert!(eval_simple_expr(&empty, &bin(BinOp::Mod, int_e(i64::MIN), int_e(-1))).is_err());
        assert!(eval_simple_expr(&empty, &bin(BinOp::Add, int_e(i64::MAX), int_e(1))).is_err());
        assert!(
            eval_simple_expr(
                &empty,
                &Expr::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(int_e(i64::MIN)),
                    span: Span::DUMMY,
                },
            )
            .is_err()
        );
    }
}
