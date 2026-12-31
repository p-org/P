//! The parameters of a test with a block, and the arguments that it gives its driver and its specs:
//! `test T(n: int in [1, 2]) { system M; main Driver(n); check S(n); }`. Also the specs of a group,
//! `specs Safety = S(1), T;`.

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{Expr, Ident, MachineKind, ProgramFile, TestDecl, TestUse, TopDecl};
use rustc_hash::FxHashMap;
use smol_str::SmolStr;

use crate::check::check_test_code;
use crate::definitions::definition;
use crate::env::{AstIndex, alloc_var, check_global_param_collision, resolve_type_expr};
use crate::hir::{
    FunId, FunRole, HirExpr, HirFun, HirSpecUse, HirStmt, MachineId, Program, SpecGroupId, TestId,
    VarId, VarRole,
};
use crate::ty::{PType, format_type, is_same_type};

type Locals = FxHashMap<SmolStr, VarId>;

pub fn check_test_arguments(
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    for idx in 0..prog.spec_groups.len() {
        let (file, decl) = ast_index.spec_group_ast[&SpecGroupId(idx as u32)];
        if let TopDecl::SpecGroup(group) = &files[file].decls[decl] {
            for used in &group.specs {
                let spec = spec_use(used, 0, &Locals::default(), prog, diag)?;
                prog.spec_groups[idx].specs.extend(spec);
            }
        }
    }
    for idx in 0..prog.tests.len() {
        let Some(&(file, decl)) = ast_index.test_ast.get(&TestId(idx as u32)) else {
            continue;
        };
        let TopDecl::Test(test) = &files[file].decls[decl] else {
            continue;
        };
        let Some(block) = &test.block else {
            continue;
        };
        let locals = declare_params(idx, test, prog, diag)?;
        if let Some(cond) = &test.assume {
            check_where(cond, &locals, prog, diag)?;
        }
        // A driver or a spec that does not exist is reported with the modules.
        let driver = find(&block.main.machine, prog);
        if let Some(mid) = driver.filter(|&m| kind(m, prog) == MachineKind::Machine) {
            prog.tests[idx].main_args = arguments(mid, &block.main, &locals, prog, diag)?;
        }
        for d in &block.defines {
            let Some(new) = definition(d, None, locals.clone(), prog, diag)? else {
                continue;
            };
            let others = &mut prog.tests[idx].defines;
            if let Some(first) = others.iter().find(|other| other.pure == new.pure) {
                let message = format!("'{}' is defined twice", d.name.as_str());
                let error = Diagnostic::error(d.name.span, message).with_code(codes::E_DUP_DECL);
                diag.report(error.with_secondary(first.span, "first defined here"))?;
            } else {
                others.push(new);
            }
        }
        for (clause, check) in block.checks.iter().enumerate() {
            for used in &check.specs {
                if let Some(&group) = prog.spec_group_by_name.get(&prog.full_name(&used.machine)) {
                    if let Some(first) = used.args.first() {
                        let message = format!(
                            "'{}' is a group of specs, without parameters",
                            used.machine.name
                        );
                        diag.report(
                            Diagnostic::error(first.span(), message)
                                .with_code(codes::E_ARITY_MISMATCH)
                                .with_help("give the values in the group: `specs G = S(1), T;`"),
                        )?;
                    }
                    let mut specs = prog.spec_groups[group.0 as usize].specs.clone();
                    for spec in &mut specs {
                        (spec.clause, spec.span) = (clause, used.span);
                    }
                    prog.tests[idx].checks.extend(specs);
                } else {
                    let spec = spec_use(used, clause, &locals, prog, diag)?;
                    prog.tests[idx].checks.extend(spec);
                }
            }
        }
    }
    Ok(())
}

/// A name that is no spec is reported with the modules.
fn spec_use(
    used: &TestUse,
    clause: usize,
    locals: &Locals,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<Option<HirSpecUse>, StrictAbort> {
    let spec = find(&used.machine, prog);
    let Some(spec) = spec.filter(|&m| kind(m, prog) != MachineKind::Machine) else {
        return Ok(None);
    };
    let args = arguments(spec, used, locals, prog, diag)?;
    Ok(Some(HirSpecUse {
        spec,
        args,
        interfaces: Vec::new(),
        clause,
        within: None,
        span: used.span,
    }))
}

fn find(name: &Ident, prog: &Program) -> Option<MachineId> {
    prog.machine_by_name.get(&prog.full_name(name)).copied()
}

fn kind(mid: MachineId, prog: &Program) -> MachineKind {
    prog.machines[mid.0 as usize].kind
}

fn declare_params(
    idx: usize,
    test: &TestDecl,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<Locals, StrictAbort> {
    let mut locals = Locals::default();
    for binding in &test.params {
        let Some(ty_expr) = &binding.ty else {
            continue;
        };
        let name = &binding.name;
        let ty = resolve_type_expr(ty_expr, prog, diag)?;
        if check_global_param_collision(name, "test parameter", prog, diag)? {
            continue;
        }
        let is = |other| is_same_type(&ty, &other, prog);
        if !ty.is_error() && !is(PType::Bool) && !is(PType::Int) {
            let message = format!(
                "a test parameter is a 'bool' or an 'int', not a '{}'",
                format_type(&ty, prog)
            );
            diag.report(
                Diagnostic::error(ty_expr.span(), message).with_code(codes::E_PARAM_ERROR),
            )?;
        }
        let var = alloc_var(
            prog,
            name.name.clone(),
            ty,
            false,
            VarRole::TestParam,
            None,
            name.span,
        );
        prog.tests[idx].params.push(var);
        // `param.rs` reports a name that is there twice.
        locals.entry(name.name.clone()).or_insert(var);
    }
    Ok(locals)
}

fn check_where(
    cond: &Expr,
    locals: &Locals,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let fid = add_fun(FunRole::TestArguments, cond.span(), PType::Bool, prog);
    let value = check_test_code(fid, locals.clone(), prog, diag, |c| c.check_expr(cond))?;
    // `param.rs` evaluates the condition; nothing calls this function.
    prog.funs.pop();
    if !value.ty.is_error() && !is_same_type(&value.ty, &PType::Bool, prog) {
        let message = format!(
            "a `where` condition is a 'bool', but this has type '{}'",
            format_type(&value.ty, prog)
        );
        diag.report(Diagnostic::error(value.span, message).with_code(codes::E_TYPE_MISMATCH))?;
    }
    Ok(())
}

/// The function that computes the arguments of `used`, if the machine or spec has parameters.
fn arguments(
    mid: MachineId,
    used: &TestUse,
    locals: &Locals,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<Option<FunId>, StrictAbort> {
    let m = &prog.machines[mid.0 as usize];
    if m.params.is_empty() {
        if let Some(first) = used.args.first() {
            let (word, name) = (m.kind_word(), &m.name);
            let message = format!("{word} '{name}' has no parameters");
            let help = format!("declare them after its name: `{word} {name}(n: int)`");
            diag.report(
                Diagnostic::error(first.span(), message)
                    .with_code(codes::E_ARITY_MISMATCH)
                    .with_help(help),
            )?;
        }
        return Ok(None);
    }
    let payload = m.payload.clone();
    let fid = add_fun(FunRole::TestArguments, used.span, payload, prog);
    let value: HirExpr = check_test_code(fid, locals.clone(), prog, diag, |c| {
        let args = c.check_argument_values(mid, &used.names, &used.args)?;
        c.check_arguments(mid, &used.names, args, used.span)
    })?;
    prog.funs[fid.0 as usize].body = vec![HirStmt::Return {
        value: Some(value),
        span: used.span,
    }];
    Ok(Some(fid))
}

pub(crate) fn add_fun(role: FunRole, span: Span, ret: PType, prog: &mut Program) -> FunId {
    let id = FunId(prog.funs.len() as u32);
    prog.funs.push(HirFun {
        id,
        name: SmolStr::new(format!("__anon_{}", id.0)),
        owner: None,
        role,
        is_anon: true,
        is_foreign: false,
        params: Vec::new(),
        ret,
        ret_var: None,
        declared_creates: None,
        creates: Default::default(),
        locals: Vec::new(),
        body: Vec::new(),
        requires: Vec::new(),
        ensures: Vec::new(),
        caps: Default::default(),
        callees: Vec::new(),
        span,
    });
    id
}
