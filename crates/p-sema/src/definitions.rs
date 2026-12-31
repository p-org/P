//! `define f(x) = e;` and `define n = e;`: what a test uses for a `pure` function or a constant that
//! the model leaves open. Proofs do not look at it: they hold for every value that satisfies the
//! axioms.
//!
//! A definition becomes a function. In the code of a driver, it takes the values that the variables
//! have where it stands, as the first parameters of that function.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::Definition;
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use crate::check::BodyChecker;
use crate::effects::{open_names, open_names_at_start, open_names_in};
use crate::env::{alloc_var, resolve_type_expr};
use crate::hir::{
    FunRole, HirDefinition, HirExpr, HirExprKind, HirPure, HirStmt, HirTestDecl, HirVar, MachineId,
    Program, PureId, VarId, VarRole,
};
use crate::test_block::add_fun;
use crate::ty::{format_type, is_same_type};

impl BodyChecker<'_> {
    #[inline(never)]
    pub(crate) fn check_define(&mut self, d: &Definition) -> Result<HirStmt, StrictAbort> {
        if self.owner_is_monitor() {
            let message = "a spec cannot define anything; the test or its driver does that";
            self.error(d.span, message, codes::E_DEFINITION)?;
        }
        let locals = self.locals.clone();
        let definition = definition(d, self.owner, locals, self.prog, self.diag)?;
        Ok(match definition {
            Some(definition) => HirStmt::Define(definition),
            None => HirStmt::Error(d.span),
        })
    }

    fn error(&mut self, span: Span, text: &str, code: &'static str) -> Result<(), StrictAbort> {
        self.diag
            .report(Diagnostic::error(span, text).with_code(code))
    }
}

/// `locals` are the variables around the definition, and `owner` is the machine that contains it.
pub(crate) fn definition(
    d: &Definition,
    owner: Option<MachineId>,
    locals: FxHashMap<SmolStr, VarId>,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<Option<HirDefinition>, StrictAbort> {
    let Some(pure) = defined_name(d, prog, diag)? else {
        return Ok(None);
    };
    let HirPure { params, ret, .. } = prog.pures[pure.0 as usize].clone();
    let fun = add_fun(FunRole::Definition, d.span, ret.clone(), prog);
    let mut ctx = BodyChecker {
        fid: fun,
        owner,
        locals,
        loop_depth: 0,
        alias: None,
        verif_mode: false,
        quant_binders: Vec::new(),
        prog,
        diag,
    };
    let mut own = Vec::with_capacity(params.len());
    for (given, declared) in d.params.iter().flatten().zip(params) {
        let ty = ctx.prog.vars[declared.0 as usize].ty.clone();
        if let Some(written) = &given.ty {
            let other = resolve_type_expr(written, ctx.prog, ctx.diag)?;
            let is_error = ty.is_error() || other.is_error();
            if !is_error && !is_same_type(&ty, &other, ctx.prog) {
                let message = format!(
                    "'{}' has type '{}' in the declaration of '{}', not '{}'",
                    given.name.as_str(),
                    format_type(&ty, ctx.prog),
                    d.name.as_str(),
                    format_type(&other, ctx.prog)
                );
                ctx.error(written.span(), &message, codes::E_TYPE_MISMATCH)?;
            }
        }
        ctx.report_if_taken(&given.name)?;
        let (name, span) = (given.name.name.clone(), given.name.span);
        let var = alloc_var(ctx.prog, name, ty, false, VarRole::Param, None, span);
        ctx.locals.insert(given.name.name.clone(), var);
        own.push(var);
    }
    let mut value = ctx.check_expr_with(&d.value, Some(&ret))?;
    ctx.check_assignable(&ret, &value.ty, value.span)?;
    report_effects(&value, prog, diag)?;

    let mut taken = Taken {
        own: own.iter().copied().collect(),
        vars: Vec::new(),
        captured: Vec::new(),
    };
    taken.replace_in(&mut value, prog);
    let f = &mut prog.funs[fun.0 as usize];
    f.params = taken.vars;
    f.params.extend(own);
    f.body = vec![HirStmt::Return {
        span: value.span,
        value: Some(value),
    }];
    Ok(Some(HirDefinition {
        pure,
        fun,
        captured: taken.captured,
        span: d.span,
    }))
}

/// What `d` gives a value to, if it is open and `d` has the right form.
fn defined_name(
    d: &Definition,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<Option<PureId>, StrictAbort> {
    let name = d.name.as_str();
    let error = |text: String, code| Diagnostic::error(d.name.span, text).with_code(code);
    let function = prog.pure_by_name.get(&prog.full_name(&d.name));
    let constant = prog.open_const_by_name.get(&prog.full_name(&d.name));
    let found = match d.params {
        Some(_) => function.or(constant),
        None => constant.or(function),
    };
    let Some(&pure) = found else {
        let problem = if let Some(id) = prog.const_by_name.get(&prog.full_name(&d.name)) {
            let first = prog.consts[id.0 as usize].span;
            error(format!("'{name}' has a value already"), codes::E_DEFINITION)
                .with_secondary(first, "here")
                .with_help(format!(
                    "declare it as `const {name}: <type>;` if each test gives it a value"
                ))
        } else if prog
            .global_fun_by_name
            .contains_key(&prog.full_name(&d.name))
        {
            let text = format!("'{name}' is a `fun`; only `pure` functions can be defined here");
            error(text, codes::E_DEFINITION)
        } else {
            let open = prog.pures.iter().filter(|p| p.is_open);
            let help = match &d.params {
                Some(params) => {
                    let params = params
                        .iter()
                        .map(|p| format!("{}: <type>", p.name.as_str()));
                    let params: Vec<String> = params.collect();
                    format!(
                        "declare it outside the machines: `pure {name}({}): <type>;`",
                        params.join(", ")
                    )
                }
                None => "a variable is declared with `var`".to_owned(),
            };
            crate::with_did_you_mean(
                error(
                    format!("there is no `pure` function and no constant '{name}'"),
                    codes::E_UNDEF_FUN,
                )
                .with_help(help),
                name,
                open.map(|p| p.name.as_str()),
            )
        };
        diag.report(problem)?;
        return Ok(None);
    };
    prog.index
        .record_ref(crate::index::SymbolRef::Pure(pure), d.name.span);
    let f = &prog.pures[pure.0 as usize];
    let names: Vec<&str> = (f.params.iter())
        .map(|p| prog.vars[p.0 as usize].name.as_str())
        .collect();
    let form = match f.is_const {
        true => format!("write `define {name} = ...;`"),
        false => format!("write `define {name}({}) = ...;`", names.join(", ")),
    };
    let problem = if !f.is_open {
        error(
            format!("'{name}' has a body already, and proofs use that one"),
            codes::E_DEFINITION,
        )
        .with_secondary(f.span, "here")
    } else {
        match &d.params {
            Some(_) if f.is_const => error(
                format!("'{name}' is a constant, without parameters"),
                codes::E_ARITY_MISMATCH,
            )
            .with_help(form),
            None if !f.is_const => error(
                format!("'{name}' is a function; name its parameters"),
                codes::E_ARITY_MISMATCH,
            )
            .with_help(form),
            Some(given) if given.len() != names.len() => error(
                format!(
                    "'{name}' is declared with {} parameters, but this has {}",
                    names.len(),
                    given.len()
                ),
                codes::E_ARITY_MISMATCH,
            )
            .with_secondary(f.span, "declared here")
            .with_help(form),
            _ => return Ok(Some(pure)),
        }
    };
    diag.report(problem)?;
    Ok(None)
}

/// A definition says as little about how it is computed as the body of a `pure` function, so that
/// invariants can use it.
fn report_effects(
    e: &HirExpr,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let (text, help) = match &e.kind {
        HirExprKind::Nondet | HirExprKind::FairNondet | HirExprKind::Choose(_) => (
            "a definition cannot make a choice".to_owned(),
            "choose first, `var n = ...;`, and use the variable here",
        ),
        HirExprKind::New { .. } => (
            "a definition cannot create a machine".to_owned(),
            "create it first, `var m = new ...;`, and use the variable here",
        ),
        HirExprKind::Call { fun, .. } => (
            format!(
                "a definition can call only `pure` functions, and '{}' is a `fun`",
                prog.funs[fun.0 as usize].name
            ),
            "call it first, `var x = ...;`, and use the variable here",
        ),
        _ => return (e.children().into_iter()).try_for_each(|x| report_effects(x, prog, diag)),
    };
    let problem = Diagnostic::error(e.span, text).with_code(codes::E_DEFINITION);
    diag.report(problem.with_help(help))
}

/// The variables of the driver that a definition uses, and the parameters that stand for them.
struct Taken {
    /// The definition's own parameters.
    own: BTreeSet<VarId>,
    vars: Vec<VarId>,
    captured: Vec<HirExpr>,
}

impl Taken {
    fn replace_in(&mut self, e: &mut HirExpr, prog: &mut Program) {
        let name = match &e.kind {
            HirExprKind::Var(v) if !self.own.contains(v) => {
                let v = &prog.vars[v.0 as usize];
                match v.role {
                    VarRole::Field | VarRole::Param | VarRole::Local => v.name.clone(),
                    // These stay the same during a run, or belong to a query.
                    VarRole::GlobalParam | VarRole::TestParam | VarRole::QuantBinder => return,
                }
            }
            HirExprKind::This(_) => SmolStr::new("this"),
            _ => {
                for x in e.children_mut() {
                    self.replace_in(x, prog);
                }
                return;
            }
        };
        let is_this = |c: &HirExpr| match (&c.kind, &e.kind) {
            (HirExprKind::Var(a), HirExprKind::Var(b)) => a == b,
            (HirExprKind::This(_), HirExprKind::This(_)) => true,
            _ => false,
        };
        let var = match self.captured.iter().position(is_this) {
            Some(i) => self.vars[i],
            None => {
                let var = VarId(prog.vars.len() as u32);
                prog.vars.push(HirVar {
                    id: var,
                    name,
                    ty: e.ty.clone(),
                    is_ghost: false,
                    role: VarRole::Param,
                    owner_machine: None,
                    init: None,
                    read_only: None,
                    span: e.span,
                });
                self.vars.push(var);
                self.captured.push(e.clone());
                var
            }
        };
        e.kind = HirExprKind::Var(var);
    }
}

/// Reports what a test uses and neither the test nor its driver defines, what both define, and what
/// another machine defines. `misplaced` has the last ones that earlier tests reported.
pub(crate) fn check_everything_is_defined(
    test: &HirTestDecl,
    misplaced: &mut FxHashSet<(MachineId, Span)>,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let names = open_names(prog, test);
    let name = |pure: PureId| &prog.pures[pure.0 as usize].name;
    let example = |pure: PureId| {
        let f = &prog.pures[pure.0 as usize];
        let param = |p: &VarId| prog.vars[p.0 as usize].name.as_str();
        let params: Vec<&str> = f.params.iter().map(param).collect();
        match f.is_const {
            true => format!("`define {} = ...;`", f.name),
            false => format!("`define {}({}) = ...;`", f.name, params.join(", ")),
        }
    };
    let driver = (test.main).map_or("", |m| prog.machines[m.0 as usize].name.as_str());
    let in_test: BTreeMap<PureId, &HirDefinition> =
        test.defines.iter().map(|d| (d.pure, d)).collect();
    let used_by = |d: &HirDefinition| open_names_in(prog, d.fun);

    // The arguments of a test are computed before its driver runs, and its specs start before that.
    let mut early: BTreeSet<PureId> = BTreeSet::new();
    let args = (test.main_args.into_iter()).chain(test.checks.iter().filter_map(|c| c.args));
    let mut pending: Vec<(PureId, Span, Option<MachineId>)> = Vec::new();
    for used in &test.checks {
        let names = open_names_at_start(prog, used.spec);
        pending.extend((names.into_iter()).map(|(pure, span)| (pure, span, Some(used.spec))));
    }
    for f in args {
        let names = open_names_in(prog, f);
        pending.extend(names.into_iter().map(|(pure, span)| (pure, span, None)));
    }
    while let Some((pure, span, spec)) = pending.pop() {
        if !early.insert(pure) {
            continue;
        }
        match in_test.get(&pure) {
            Some(d) => {
                let names = used_by(d).into_iter();
                pending.extend(names.map(|(pure, span)| (pure, span, spec)));
            }
            None => {
                let (test, name) = (&test.name, name(pure));
                let text = match spec.map(|id| &prog.machines[id.0 as usize].name) {
                    Some(spec) => format!(
                        "'{spec}' needs '{name}' when it starts, and test '{test}' does not define \
                         it"
                    ),
                    None => format!(
                        "the arguments in test '{test}' need '{name}', and the test does not \
                         define it"
                    ),
                };
                diag.report(
                    Diagnostic::error(span, text)
                        .with_code(codes::E_MISSING_DEFINITION)
                        .with_help(format!(
                            "add {} to the test; its driver runs later",
                            example(pure)
                        )),
                )?;
            }
        }
    }

    for &(mid, pure, span) in &names.misplaced {
        if misplaced.insert((mid, span)) {
            let text = format!(
                "'{}' defines '{}', but only a test and its driver can do that",
                prog.machines[mid.0 as usize].name,
                name(pure)
            );
            diag.report(
                Diagnostic::error(span, text)
                    .with_code(codes::E_DEFINITION)
                    .with_secondary(test.span, format!("the driver of this test is '{driver}'")),
            )?;
        }
    }

    let mut used = names.used;
    for d in &test.defines {
        if let Some(&other) = names.defined.get(&d.pure) {
            let text = format!(
                "'{}' is defined by the test and by its driver '{driver}'",
                name(d.pure)
            );
            let error = Diagnostic::error(d.span, text).with_code(codes::E_DEFINITION);
            diag.report(error.with_secondary(other, "the driver defines it here"))?;
        }
        for (pure, span) in used_by(d) {
            let who = || format!("the definition of '{}'", name(d.pure));
            used.entry(pure).or_insert_with(|| (who(), span));
        }
    }
    for (pure, (who, span)) in used {
        let is_known = in_test.contains_key(&pure)
            || names.defined.contains_key(&pure)
            || names.misplaced.iter().any(|&(_, p, _)| p == pure);
        if is_known || early.contains(&pure) {
            continue;
        }
        let text = format!(
            "test '{}' does not define '{}', which {who} uses",
            test.name,
            name(pure)
        );
        diag.report(
            Diagnostic::error(test.span, text)
                .with_code(codes::E_MISSING_DEFINITION)
                .with_secondary(span, "used here")
                .with_help(format!(
                    "add {} to the test, or to the code that its driver '{driver}' starts with",
                    example(pure)
                )),
        )?;
    }
    Ok(())
}
