//! Pass 3A: P Module System elaboration and well-formedness checking
//! (`Primitive`/bind, `Named`, `Compose`, `Union`, `HideEvents`, `HideInterfaces`,
//! `Assert`, `Rename`, `Main`, `Test`, `Implementation`).

use std::collections::BTreeSet;

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{BufferKind, Ident, ModExpr, ProgramFile, TopDecl};

use crate::effects::taken_events;
use crate::env::{AstIndex, resolve_event_ref_flags};
use crate::hir::{EVENT_HALT, EventId, InterfaceId, MachineId, ModuleId, ModuleInfo, Program};
use crate::index::SymbolRef;
use crate::test_system::{
    attach_specs, check_all_clauses, check_expectation, check_spec_group, check_system,
    event_names, missing_machine, warn_about_unused,
};
use crate::ty::{PType, allowed_permissions, format_type, is_assignable_from, is_same_type};

/// Returns a conflicting event from `forbidden` if `payload`'s embedded permissions include it.
///
/// Unbounded permission types (`any`, `machine`, `foreign`, or containers holding them) return
/// `None` from [`allowed_permissions`], representing the universal event set; therefore they
/// conflict with every event in `forbidden` whenever `forbidden` is non-empty.
fn payload_contains_any_event(
    payload: &PType,
    forbidden: &BTreeSet<EventId>,
    prog: &Program,
) -> Option<EventId> {
    if forbidden.is_empty() {
        return None;
    }
    match allowed_permissions(payload, prog) {
        Some(perms) => forbidden.intersection(&perms).next().copied(),
        None => forbidden.iter().next().copied(),
    }
}

/// Checks all named module expressions, test declarations, and implementation declarations.
pub fn check_modules_and_tests(
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    for decl in files.iter().flat_map(|f| &f.decls) {
        if let TopDecl::SpecGroup(group) = decl {
            check_spec_group(group, prog, diag)?;
        }
    }

    // 1. Elaborate all named modules (with cycle detection).
    let mut mod_state: Vec<u8> = vec![0; prog.modules.len()]; // 0=unvisited, 1=visiting, 2=done
    for idx in 0..prog.modules.len() {
        let mid = ModuleId(idx as u32);
        let _ = eval_named_module(mid, files, ast_index, prog, &mut mod_state, diag)?;
    }

    // 2. Check all `implementation` declarations.
    for idx in 0..prog.impls.len() {
        let imp_id = crate::hir::ImplId(idx as u32);
        let Some(&(file_idx, decl_idx)) = ast_index.impl_ast.get(&imp_id) else {
            continue;
        };
        let TopDecl::Implementation(imp_ast) = &files[file_idx].decls[decl_idx] else {
            continue;
        };
        let Some(info) =
            eval_mod_expr(&imp_ast.expr, files, ast_index, prog, &mut mod_state, diag)?
        else {
            continue;
        };
        // Implementation module must be closed with respect to created interfaces.
        for &cid in &info.creates {
            if !info.interface_def.contains_key(&cid) {
                let iname = prog.interfaces[cid.0 as usize].name.clone();
                diag.report(
                    Diagnostic::error(
                        imp_ast.span,
                        format!(
                            "implementation '{}' is not closed: interface '{iname}' is created but not bound",
                            imp_ast.name.as_str()
                        ),
                    )
                    .with_code(codes::E_UNBOUND_INTERFACE),
                )?;
            }
        }
        if let Some(main_ident) = &imp_ast.main {
            let main_mid = check_main_machine(main_ident, false, &info, prog, diag)?;
            prog.impls[idx].main = main_mid;
        }
        prog.impls[idx].info = Some(info);
    }

    // 3. Check all `test` declarations.
    for idx in 0..prog.tests.len() {
        let tid = crate::hir::TestId(idx as u32);
        let Some(&(file_idx, decl_idx)) = ast_index.test_ast.get(&tid) else {
            continue;
        };
        let TopDecl::Test(test_ast) = &files[file_idx].decls[decl_idx] else {
            continue;
        };
        let Some(mut info) =
            eval_mod_expr(&test_ast.expr, files, ast_index, prog, &mut mod_state, diag)?
        else {
            continue;
        };
        if let Some(block) = &test_ast.block {
            let (system, driver) = (&test_ast.expr, &test_ast.main);
            let Some(with_driver) = check_system(system, driver, info, prog, diag)? else {
                continue;
            };
            info = with_driver;
            for (clause, check) in block.checks.iter().enumerate() {
                let part = match &check.within {
                    None => None,
                    Some(expr) => {
                        match eval_mod_expr(expr, files, ast_index, prog, &mut mod_state, diag)? {
                            None => continue,
                            Some(part) => Some((expr, part)),
                        }
                    }
                };
                attach_specs(idx, clause, check, part.as_ref(), &info, prog, diag)?;
            }
            check_expectation(idx, block, prog, diag)?;
            check_all_clauses(idx, prog, diag)?;
        }

        // Test module must be closed with respect to created interfaces.
        for &cid in &info.creates {
            if !info.interface_def.contains_key(&cid) {
                if test_ast.block.is_some() {
                    diag.report(missing_machine(test_ast, cid, &info, prog))?;
                    continue;
                }
                let iname = prog.interfaces[cid.0 as usize].name.clone();
                diag.report(
                    Diagnostic::error(
                        test_ast.span,
                        format!(
                            "test '{}' is not closed: interface '{iname}' is created but not bound",
                            test_ast.name.as_str()
                        ),
                    )
                    .with_code(codes::E_UNBOUND_INTERFACE),
                )?;
            }
        }

        let has_args = prog.tests[idx].main_args.is_some();
        let main_mid = check_main_machine(&test_ast.main, has_args, &info, prog, diag)?;
        prog.tests[idx].main = main_mid;
        prog.tests[idx].info = Some(info);
    }

    if !diag.has_errors() {
        warn_about_unused(files, ast_index, prog, diag);
    }
    Ok(())
}

fn check_main_machine(
    main_ident: &p_syntax::ast::Ident,
    has_args: bool,
    info: &ModuleInfo,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<Option<crate::hir::MachineId>, StrictAbort> {
    let Some(&mid) = prog.machine_by_name.get(&prog.full_name(main_ident)) else {
        diag.report(crate::with_did_you_mean(
            Diagnostic::error(
                main_ident.span,
                format!("undefined main machine '{}'", main_ident.as_str()),
            )
            .with_code(codes::E_INVALID_MAIN),
            main_ident.as_str(),
            prog.machines
                .iter()
                .filter(|m| !m.is_monitor())
                .map(|m| m.name.as_str()),
        ))?;
        return Ok(None);
    };
    prog.index
        .record_ref(SymbolRef::Machine(mid), main_ident.span);
    if prog.machines[mid.0 as usize].is_monitor() {
        diag.report(
            Diagnostic::error(
                main_ident.span,
                format!(
                    "main machine '{}' cannot be a spec or scenario monitor",
                    main_ident.as_str()
                ),
            )
            .with_code(codes::E_INVALID_MAIN),
        )?;
        return Ok(None);
    }
    let in_module = info.interface_def.values().any(|&m| m == mid);
    if !in_module {
        diag.report(
            Diagnostic::error(
                main_ident.span,
                format!(
                    "main machine '{}' does not exist in the test module",
                    main_ident.as_str()
                ),
            )
            .with_code(codes::E_INVALID_MAIN),
        )?;
        return Ok(None);
    }
    let needs_args = !is_same_type(&prog.machines[mid.0 as usize].payload, &PType::Null, prog);
    if needs_args && !has_args {
        let name = main_ident.as_str();
        let message = if prog.machines[mid.0 as usize].params.is_empty() {
            format!(
                "main machine '{name}' cannot take a constructor parameter in its start state entry"
            )
        } else {
            format!(
                "main machine '{name}' has parameters, so the test needs the form `test T {{ system M; main {name}(...); }}`"
            )
        };
        diag.report(Diagnostic::error(main_ident.span, message).with_code(codes::E_INVALID_MAIN))?;
        return Ok(None);
    }
    Ok(Some(mid))
}

/// The spec or scenario called `mon`. Reports what is wrong.
pub(crate) fn find_spec(
    mon: &Ident,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<Option<MachineId>, StrictAbort> {
    let Some(&mid) = prog.machine_by_name.get(&prog.full_name(mon)) else {
        diag.report(crate::with_did_you_mean(
            Diagnostic::error(
                mon.span,
                format!("undefined spec/scenario monitor '{}'", mon.as_str()),
            )
            .with_code(codes::E_UNDEF_MACHINE),
            mon.as_str(),
            prog.machines
                .iter()
                .filter(|m| m.is_monitor())
                .map(|m| m.name.as_str()),
        ))?;
        return Ok(None);
    };
    prog.index.record_ref(SymbolRef::Machine(mid), mon.span);
    if !prog.machines[mid.0 as usize].is_monitor() {
        diag.report(
            Diagnostic::error(
                mon.span,
                format!("'{}' is not a spec or scenario monitor", mon.as_str()),
            )
            .with_code(codes::E_MODULE_ERROR),
        )?;
        return Ok(None);
    }
    Ok(Some(mid))
}

/// Whether a spec, named at `span`, observes only what is in `can_send`. Reports what is not.
pub(crate) fn check_observed(
    mid: MachineId,
    span: Span,
    can_send: &BTreeSet<EventId>,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<bool, StrictAbort> {
    // `halt` is in no send set, because every machine may send it.
    let unsent: Vec<EventId> = prog.machines[mid.0 as usize]
        .observes
        .difference(can_send)
        .copied()
        .filter(|&eid| eid != EVENT_HALT)
        .collect();
    if !unsent.is_empty() {
        let noun = if unsent.len() == 1 { "event" } else { "events" };
        diag.report(
            Diagnostic::error(
                span,
                format!(
                    "monitor '{}' observes {noun} {}, which no machine in the monitored module can send or announce",
                    prog.machines[mid.0 as usize].name,
                    event_names(unsent.iter().copied(), prog)
                ),
            )
            .with_code(codes::E_MODULE_ERROR)
            .with_help(
                "attach the monitor to the module that sends what it observes, or remove the event from its observes list",
            ),
        )?;
    }
    Ok(unsent.is_empty())
}

/// The machine called `name`, for a module.
fn find_machine(
    name: &Ident,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<Option<MachineId>, StrictAbort> {
    let Some(&mid) = prog.machine_by_name.get(&prog.full_name(name)) else {
        diag.report(crate::with_did_you_mean(
            Diagnostic::error(name.span, format!("undefined machine '{}'", name.as_str()))
                .with_code(codes::E_UNDEF_MACHINE),
            name.as_str(),
            prog.machines
                .iter()
                .filter(|m| !m.is_monitor())
                .map(|m| m.name.as_str()),
        ))?;
        return Ok(None);
    };
    prog.index.record_ref(SymbolRef::Machine(mid), name.span);
    if prog.machines[mid.0 as usize].is_monitor() {
        diag.report(
            Diagnostic::error(
                name.span,
                format!(
                    "spec/scenario monitor '{}' cannot be bound in a primitive module (use 'assert')",
                    name.as_str()
                ),
            )
            .with_code(codes::E_MODULE_ERROR),
        )?;
        return Ok(None);
    }
    Ok(Some(mid))
}

/// Whether machine `mid` can stand behind the name `iid`.
fn check_binding(
    iid: InterfaceId,
    mid: MachineId,
    span: Span,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<bool, StrictAbort> {
    // Check interface receives subset of machine receives.
    let iface_recvs = &prog.interfaces[iid.0 as usize].receives;
    let mach_recvs = &prog.machines[mid.0 as usize].receives;
    if !iface_recvs.is_subset(mach_recvs) {
        let iname = prog.interfaces[iid.0 as usize].name.clone();
        let mname = prog.machines[mid.0 as usize].name.clone();
        diag.report(
            Diagnostic::error(
                span,
                format!("receive set of interface '{iname}' is not a subset of machine '{mname}'"),
            )
            .with_code(codes::E_MODULE_ERROR),
        )?;
        return Ok(false);
    }

    // Check machine payload assignable from interface payload.
    let mach_payload = prog.machines[mid.0 as usize].payload.clone();
    let iface_payload = prog.interfaces[iid.0 as usize].payload.clone();
    if !is_assignable_from(&mach_payload, &iface_payload, prog) {
        let iname = prog.interfaces[iid.0 as usize].name.clone();
        let mname = prog.machines[mid.0 as usize].name.clone();
        diag.report(
            Diagnostic::error(
                span,
                format!(
                    "payload type of interface '{iname}' is not compatible with machine '{mname}'"
                ),
            )
            .with_code(codes::E_MODULE_ERROR),
        )?;
        return Ok(false);
    }
    Ok(true)
}

/// Puts machine `mid` behind the name `iid`.
pub(crate) fn bind(info: &mut ModuleInfo, iid: InterfaceId, mid: MachineId, prog: &Program) {
    info.interface_def.insert(iid, mid);
    let creates = &prog.machines[mid.0 as usize].creates;
    let links = creates.iter().map(|&created| (created, created)).collect();
    info.link_map.insert(iid, links);
}

/// Works out what the machines of a module send, receive and create.
pub(crate) fn summarize(info: &mut ModuleInfo, prog: &Program) {
    info.sends.clear();
    info.can_send.clear();
    info.receives.clear();
    for mid in info.interface_def.values() {
        let machine = &prog.machines[mid.0 as usize];
        info.sends.extend(if machine.has_explicit_sends {
            &machine.sends
        } else {
            &machine.can_send
        });
        info.can_send.extend(&machine.can_send);
        info.receives.extend(&machine.receives);
    }
    for hidden in &info.private_events {
        info.sends.remove(hidden);
        info.receives.remove(hidden);
    }
    info.creates = (info.link_map.values())
        .flat_map(|links| links.values().copied())
        .collect();
}

/// The events that `old` takes in some state and `new` in none.
fn missing_events(prog: &Program, old: MachineId, new: MachineId) -> BTreeSet<EventId> {
    let mut missing = taken_events(prog, old);
    for event in taken_events(prog, new).into_iter().chain([EVENT_HALT]) {
        missing.remove(&event);
    }
    missing
}

/// Whether `replace old with new in M` is allowed for two machines that `new -> old` can bind.
pub fn can_replace(prog: &Program, old: MachineId, new: MachineId) -> bool {
    let [gets, needs] = [old, new].map(|m| &prog.machines[m.0 as usize].payload);
    is_same_type(needs, gets, prog) && missing_events(prog, old, new).is_empty()
}

/// `replace old with new in M`: machine `new` stands behind the name `old`.
fn replace_machine(
    old: &Ident,
    new: &Ident,
    mut info: ModuleInfo,
    span: Span,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<Option<ModuleInfo>, StrictAbort> {
    let name = |iid: &InterfaceId| prog.interfaces[iid.0 as usize].name.as_str();
    let old_iid = (prog.interface_by_name.get(&prog.full_name(old))).copied();
    let Some(iid) = old_iid.filter(|iid| info.interface_def.contains_key(iid)) else {
        let message = format!("the module has no machine '{}' to replace", old.as_str());
        diag.report(crate::with_did_you_mean(
            Diagnostic::error(old.span, message).with_code(codes::E_UNDEF_MACHINE),
            old.as_str(),
            info.interface_def.keys().map(name),
        ))?;
        return Ok(None);
    };
    let Some(&old_mid) = prog.machine_by_name.get(&prog.full_name(old)) else {
        let message = format!("'{}' is no machine", old.as_str());
        diag.report(Diagnostic::error(old.span, message).with_code(codes::E_UNDEF_MACHINE))?;
        return Ok(None);
    };
    prog.index.record_ref(SymbolRef::Machine(old_mid), old.span);
    if let Some(&spec) = prog.machine_by_name.get(&prog.full_name(new))
        && prog.machines[spec.0 as usize].is_monitor()
    {
        let message = format!("'{}' is a spec, not a machine", new.as_str());
        diag.report(Diagnostic::error(new.span, message).with_code(codes::E_MODULE_ERROR))?;
        return Ok(None);
    }
    let Some(new_mid) = find_machine(new, prog, diag)? else {
        return Ok(None);
    };

    let machine = |mid: MachineId| &prog.machines[mid.0 as usize];
    let (needs, gets) = (&machine(new_mid).payload, &machine(old_mid).payload);
    let cannot = format!("'{}' cannot replace '{}'", new.as_str(), old.as_str());
    if !is_same_type(needs, gets, prog) {
        let params = |ty: &PType| match ty {
            PType::Null => "no parameters".to_string(),
            ty => format!("the parameters {}", format_type(ty, prog)),
        };
        let message = format!(
            "{cannot}: it has {}, and '{}' has {}",
            params(needs),
            old.as_str(),
            params(gets)
        );
        diag.report(Diagnostic::error(new.span, message).with_code(codes::E_MODULE_ERROR))?;
        return Ok(None);
    }
    let missing = missing_events(prog, old_mid, new_mid);
    if !missing.is_empty() {
        let message = format!(
            "{cannot}: '{}' takes {}, and '{}' never does",
            old.as_str(),
            event_names(missing, prog),
            new.as_str()
        );
        diag.report(
            Diagnostic::error(new.span, message)
                .with_code(codes::E_MODULE_ERROR)
                .with_help(
                    "add a handler, or `ignore` the event if nobody sends it to this machine",
                ),
        )?;
        return Ok(None);
    }
    if !check_binding(iid, new_mid, span, prog, diag)? {
        return Ok(None);
    }
    let strictness = |kind: BufferKind| match kind {
        BufferKind::Bag => 0,
        BufferKind::PerSender => 1,
        BufferKind::Queue => 2,
    };
    if let (Some(had), Some(has)) = (machine(old_mid).buffer, machine(new_mid).buffer)
        && strictness(has) > strictness(had)
    {
        let message = format!(
            "'{}' takes its messages in fewer orders than '{}', so tests with it can miss bugs",
            new.as_str(),
            old.as_str()
        );
        diag.warn(Diagnostic::warning(new.span, message));
    }
    bind(&mut info, iid, new_mid, prog);
    summarize(&mut info, prog);
    Ok(Some(info))
}

fn eval_named_module(
    mod_id: ModuleId,
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    mod_state: &mut [u8],
    diag: &mut DiagnosticBag,
) -> Result<Option<ModuleInfo>, StrictAbort> {
    let idx = mod_id.0 as usize;
    if mod_state[idx] == 2 {
        return Ok(prog.modules[idx].info.clone());
    }
    if mod_state[idx] == 1 {
        let span = prog.modules[idx].span;
        let name = prog.modules[idx].name.clone();
        diag.report(
            Diagnostic::error(span, format!("cyclic module definition '{name}'"))
                .with_code(codes::E_MODULE_ERROR),
        )?;
        return Ok(None);
    }
    mod_state[idx] = 1;
    let info = if let Some(&(file_idx, decl_idx)) = ast_index.module_ast.get(&mod_id)
        && let TopDecl::NamedModule(nm) = &files[file_idx].decls[decl_idx]
    {
        eval_mod_expr(&nm.expr, files, ast_index, prog, mod_state, diag)?
    } else {
        None
    };
    mod_state[idx] = 2;
    prog.modules[idx].info = info.clone();
    Ok(info)
}

fn eval_mod_expr(
    expr: &ModExpr,
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    mod_state: &mut [u8],
    diag: &mut DiagnosticBag,
) -> Result<Option<ModuleInfo>, StrictAbort> {
    match expr {
        ModExpr::Primitive(binds, sp) => {
            let mut info = ModuleInfo::default();
            for b in binds {
                let Some(mid) = find_machine(&b.machine, prog, diag)? else {
                    return Ok(None);
                };
                let iid = match &b.interface {
                    Some(iface_ident) => {
                        let Some(&id) = prog.interface_by_name.get(&prog.full_name(iface_ident))
                        else {
                            diag.report(crate::with_did_you_mean(
                                Diagnostic::error(
                                    iface_ident.span,
                                    format!("undefined interface '{}'", iface_ident.as_str()),
                                )
                                .with_code(codes::E_UNDEF_INTERFACE),
                                iface_ident.as_str(),
                                prog.interface_by_name.keys().map(|s| s.as_str()),
                            ))?;
                            return Ok(None);
                        };
                        prog.index
                            .record_ref(SymbolRef::Interface(id), iface_ident.span);
                        id
                    }
                    None => match prog.machines[mid.0 as usize].implicit_interface {
                        Some(id) => id,
                        None => {
                            diag.report(
                                Diagnostic::error(
                                    b.span,
                                    format!(
                                        "machine '{}' has no implicit interface",
                                        b.machine.as_str()
                                    ),
                                )
                                .with_code(codes::E_MODULE_ERROR),
                            )?;
                            return Ok(None);
                        }
                    },
                };

                if info.interface_def.contains_key(&iid) {
                    let iname = prog.interfaces[iid.0 as usize].name.clone();
                    diag.report(
                        Diagnostic::error(
                            b.span,
                            format!("duplicate binding for interface '{iname}'"),
                        )
                        .with_code(codes::E_DUP_BINDING),
                    )?;
                    return Ok(None);
                }

                if !check_binding(iid, mid, b.span, prog, diag)? {
                    return Ok(None);
                }
                bind(&mut info, iid, mid, prog);
                info.listed.insert(iid, 1);
            }
            summarize(&mut info, prog);
            let _ = sp;
            Ok(Some(info))
        }
        ModExpr::Named(ident) => {
            let Some(&mod_id) = prog.module_by_name.get(&prog.full_name(ident)) else {
                diag.report(crate::with_did_you_mean(
                    Diagnostic::error(ident.span, format!("undefined module '{}'", ident.as_str()))
                        .with_code(codes::E_UNDEF_MODULE),
                    ident.as_str(),
                    prog.module_by_name.keys().map(|s| s.as_str()),
                ))?;
                return Ok(None);
            };
            prog.index.record_ref(SymbolRef::Module(mod_id), ident.span);
            eval_named_module(mod_id, files, ast_index, prog, mod_state, diag)
        }
        ModExpr::Compose(parts, sp) => {
            eval_compose_or_union(parts, true, *sp, files, ast_index, prog, mod_state, diag)
        }
        ModExpr::Union(parts, sp) => {
            eval_compose_or_union(parts, false, *sp, files, ast_index, prog, mod_state, diag)
        }
        ModExpr::HideEvents(evs, inner, sp) => {
            let Some(mut inner_info) =
                eval_mod_expr(inner, files, ast_index, prog, mod_state, diag)?
            else {
                return Ok(None);
            };
            let mut hide_set = BTreeSet::new();
            for er in evs {
                if let Some(eid) = resolve_event_ref_flags(er, prog, false, true, diag)? {
                    hide_set.insert(eid);
                }
            }

            // 1) Hidden events must belong to both receives and sends of inner module.
            for &eid in &hide_set {
                if !inner_info.receives.contains(&eid) || !inner_info.sends.contains(&eid) {
                    let ev_name = prog.events[eid.0 as usize].name.clone();
                    diag.report(
                        Diagnostic::error(
                            *sp,
                            format!(
                                "event '{ev_name}' cannot be hidden: it must belong to both sends and receives of the module"
                            ),
                        )
                        .with_code(codes::E_HIDDEN_EVENT_CONFLICT),
                    )?;
                    return Ok(None);
                }
            }

            // 2) Only events in interfaces that are BOTH created and bound can be hidden.
            let bound_keys: BTreeSet<InterfaceId> =
                inner_info.interface_def.keys().copied().collect();
            for &iid in inner_info.creates.symmetric_difference(&bound_keys) {
                for &eid in &hide_set {
                    if prog.interfaces[iid.0 as usize].receives.contains(&eid) {
                        let ev_name = prog.events[eid.0 as usize].name.clone();
                        let iname = prog.interfaces[iid.0 as usize].name.clone();
                        diag.report(
                            Diagnostic::error(
                                *sp,
                                format!(
                                    "event '{ev_name}' cannot be hidden because interface '{iname}' is not both created and bound in the module"
                                ),
                            )
                            .with_code(codes::E_HIDDEN_EVENT_CONFLICT),
                        )?;
                        return Ok(None);
                    }
                }
            }

            // 3) Remaining public sends/receives must not embed hidden events in payload permissions.
            let public_events: Vec<EventId> = inner_info
                .sends
                .union(&inner_info.receives)
                .copied()
                .filter(|e| !hide_set.contains(e))
                .collect();
            for eid in public_events {
                let payload = prog.events[eid.0 as usize].payload.clone();
                if let Some(hid) = payload_contains_any_event(&payload, &hide_set, prog) {
                    let hname = prog.events[hid.0 as usize].name.clone();
                    let ename = prog.events[eid.0 as usize].name.clone();
                    diag.report(
                        Diagnostic::error(
                            *sp,
                            format!(
                                "event '{hname}' cannot be hidden because it appears in payload permissions of '{ename}'"
                            ),
                        )
                        .with_code(codes::E_HIDDEN_EVENT_CONFLICT),
                    )?;
                    return Ok(None);
                }
            }

            // 4) Bound/created interfaces' constructor payloads must not embed hidden events.
            for &iid in bound_keys.union(&inner_info.creates) {
                let payload = prog.interfaces[iid.0 as usize].payload.clone();
                if let Some(hid) = payload_contains_any_event(&payload, &hide_set, prog) {
                    let hname = prog.events[hid.0 as usize].name.clone();
                    let iname = prog.interfaces[iid.0 as usize].name.clone();
                    diag.report(
                        Diagnostic::error(
                            *sp,
                            format!(
                                "event '{hname}' cannot be hidden because it appears in constructor permissions of interface '{iname}'"
                            ),
                        )
                        .with_code(codes::E_HIDDEN_EVENT_CONFLICT),
                    )?;
                    return Ok(None);
                }
            }

            for eid in &hide_set {
                inner_info.private_events.insert(*eid);
                inner_info.sends.remove(eid);
                inner_info.receives.remove(eid);
            }
            Ok(Some(inner_info))
        }
        ModExpr::HideInterfaces(ifaces, inner, sp) => {
            let Some(mut inner_info) =
                eval_mod_expr(inner, files, ast_index, prog, mod_state, diag)?
            else {
                return Ok(None);
            };
            for id in ifaces {
                let Some(&iid) = prog.interface_by_name.get(&prog.full_name(id)) else {
                    diag.report(crate::with_did_you_mean(
                        Diagnostic::error(
                            id.span,
                            format!("undefined interface '{}'", id.as_str()),
                        )
                        .with_code(codes::E_UNDEF_INTERFACE),
                        id.as_str(),
                        prog.interface_by_name.keys().map(|s| s.as_str()),
                    ))?;
                    return Ok(None);
                };
                prog.index.record_ref(SymbolRef::Interface(iid), id.span);
                if !inner_info.creates.contains(&iid)
                    || !inner_info.interface_def.contains_key(&iid)
                {
                    diag.report(
                        Diagnostic::error(
                            *sp,
                            format!(
                                "interface '{}' cannot be hidden: it must be both created and bound in the module",
                                id.as_str()
                            ),
                        )
                        .with_code(codes::E_MODULE_ERROR),
                    )?;
                    return Ok(None);
                }
                inner_info.private_interfaces.insert(iid);
            }
            Ok(Some(inner_info))
        }
        ModExpr::Assert(monitors, inner, sp) => {
            let Some(mut inner_info) =
                eval_mod_expr(inner, files, ast_index, prog, mod_state, diag)?
            else {
                return Ok(None);
            };
            let monitored: Vec<InterfaceId> = inner_info.interface_def.keys().copied().collect();
            let mut all_sent = true;
            for mon in monitors {
                let Some(mid) = find_spec(mon, prog, diag)? else {
                    return Ok(None);
                };
                all_sent &= check_observed(mid, mon.span, &inner_info.can_send, prog, diag)?;
                if !prog.machines[mid.0 as usize].params.is_empty() {
                    let message = format!("spec '{}' has parameters", mon.as_str());
                    let help = "give their values in a test: `test T { system M; main Driver; check S(1); }`";
                    diag.report(
                        Diagnostic::error(mon.span, message)
                            .with_code(codes::E_MODULE_ERROR)
                            .with_help(help),
                    )?;
                    return Ok(None);
                }
                if inner_info.monitor_map.contains_key(&mid) {
                    diag.report(
                        Diagnostic::error(
                            *sp,
                            format!(
                                "monitor '{}' is already attached to this module",
                                mon.as_str()
                            ),
                        )
                        .with_code(codes::E_MODULE_ERROR),
                    )?;
                    return Ok(None);
                }
                inner_info.monitor_map.insert(mid, monitored.clone());
            }
            Ok(all_sent.then_some(inner_info))
        }
        ModExpr::Rename {
            old,
            new,
            inner,
            span,
        } => {
            let Some(inner_info) = eval_mod_expr(inner, files, ast_index, prog, mod_state, diag)?
            else {
                return Ok(None);
            };
            let Some(&old_iid) = prog.interface_by_name.get(&prog.full_name(old)) else {
                diag.report(crate::with_did_you_mean(
                    Diagnostic::error(
                        old.span,
                        format!("undefined interface '{}' in rename", old.as_str()),
                    )
                    .with_code(codes::E_RENAME_ERROR),
                    old.as_str(),
                    prog.interface_by_name.keys().map(|s| s.as_str()),
                ))?;
                return Ok(None);
            };
            prog.index
                .record_ref(SymbolRef::Interface(old_iid), old.span);

            let Some(&new_iid) = prog.interface_by_name.get(&prog.full_name(new)) else {
                diag.report(crate::with_did_you_mean(
                    Diagnostic::error(
                        new.span,
                        format!("undefined interface '{}' in rename", new.as_str()),
                    )
                    .with_code(codes::E_RENAME_ERROR),
                    new.as_str(),
                    prog.interface_by_name.keys().map(|s| s.as_str()),
                ))?;
                return Ok(None);
            };
            prog.index
                .record_ref(SymbolRef::Interface(new_iid), new.span);

            if prog.interfaces[old_iid.0 as usize].receives
                != prog.interfaces[new_iid.0 as usize].receives
            {
                diag.report(
                    Diagnostic::error(
                        *span,
                        format!(
                            "interfaces '{}' and '{}' must have identical receive sets in rename",
                            old.as_str(),
                            new.as_str()
                        ),
                    )
                    .with_code(codes::E_RENAME_ERROR),
                )?;
                return Ok(None);
            }

            if !is_same_type(
                &prog.interfaces[old_iid.0 as usize].payload,
                &prog.interfaces[new_iid.0 as usize].payload,
                prog,
            ) {
                diag.report(
                    Diagnostic::error(
                        *span,
                        format!(
                            "interfaces '{}' and '{}' must have identical payload types in rename",
                            old.as_str(),
                            new.as_str()
                        ),
                    )
                    .with_code(codes::E_RENAME_ERROR),
                )?;
                return Ok(None);
            }

            let old_in_mod = inner_info.creates.contains(&old_iid)
                || inner_info.interface_def.contains_key(&old_iid);
            if !old_in_mod {
                diag.report(
                    Diagnostic::error(
                        *span,
                        format!(
                            "interface '{}' is neither created nor bound in the module",
                            old.as_str()
                        ),
                    )
                    .with_code(codes::E_RENAME_ERROR),
                )?;
                return Ok(None);
            }

            let new_in_mod = inner_info.creates.contains(&new_iid)
                || inner_info.interface_def.contains_key(&new_iid);
            if new_in_mod {
                diag.report(
                    Diagnostic::error(
                        *span,
                        format!(
                            "interface '{}' is already created or bound in the module",
                            new.as_str()
                        ),
                    )
                    .with_code(codes::E_RENAME_ERROR),
                )?;
                return Ok(None);
            }

            let subst = |id: InterfaceId| if id == old_iid { new_iid } else { id };
            let mut out = ModuleInfo {
                private_events: inner_info.private_events,
                sends: inner_info.sends,
                can_send: inner_info.can_send,
                receives: inner_info.receives,
                ..Default::default()
            };
            for (k, n) in inner_info.listed {
                out.listed.insert(subst(k), n);
            }
            for (k, v) in inner_info.interface_def {
                out.interface_def.insert(subst(k), v);
            }
            for (k, map) in inner_info.link_map {
                let new_map = map.into_iter().map(|(lk, lv)| (lk, subst(lv))).collect();
                out.link_map.insert(subst(k), new_map);
            }
            for (m, list) in inner_info.monitor_map {
                out.monitor_map
                    .insert(m, list.into_iter().map(subst).collect());
            }
            for pi in inner_info.private_interfaces {
                out.private_interfaces.insert(subst(pi));
            }
            for ci in inner_info.creates {
                out.creates.insert(subst(ci));
            }
            Ok(Some(out))
        }
        ModExpr::Replace {
            old,
            new,
            inner,
            span,
        } => {
            let Some(info) = eval_mod_expr(inner, files, ast_index, prog, mod_state, diag)? else {
                return Ok(None);
            };
            replace_machine(old, new, info, *span, prog, diag)
        }
        ModExpr::Main { main, inner, .. } => {
            let Some(info) = eval_mod_expr(inner, files, ast_index, prog, mod_state, diag)? else {
                return Ok(None);
            };
            let _ = check_main_machine(main, false, &info, prog, diag)?;
            Ok(Some(info))
        }
        ModExpr::Error(_) => Ok(None),
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_compose_or_union(
    parts: &[ModExpr],
    is_compose: bool,
    span: Span,
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    mod_state: &mut [u8],
    diag: &mut DiagnosticBag,
) -> Result<Option<ModuleInfo>, StrictAbort> {
    let mut infos = Vec::with_capacity(parts.len());
    for p in parts {
        match eval_mod_expr(p, files, ast_index, prog, mod_state, diag)? {
            Some(i) => infos.push(i),
            None => return Ok(None),
        }
    }
    combine(infos, is_compose, span, prog, diag)
}

pub(crate) fn combine(
    infos: Vec<ModuleInfo>,
    is_compose: bool,
    span: Span,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<Option<ModuleInfo>, StrictAbort> {
    for i in 0..infos.len() {
        for j in (i + 1)..infos.len() {
            let m1 = &infos[i];
            let m2 = &infos[j];

            // 1) A name stands for one machine. `union` allows the same machine in both modules.
            for (&iid, &mid) in &m1.interface_def {
                let Some(&other) = m2.interface_def.get(&iid) else {
                    continue;
                };
                let is_watched = |m: &ModuleInfo| m.monitor_map.values().any(|w| w.contains(&iid));
                let is_same = other == mid && m1.link_map.get(&iid) == m2.link_map.get(&iid);
                if is_same && !is_compose && !is_watched(m1) && !is_watched(m2) {
                    continue;
                }
                let iname = &prog.interfaces[iid.0 as usize].name;
                let mut d = Diagnostic::error(
                    span,
                    format!("interface '{iname}' is bound in multiple modules being combined"),
                )
                .with_code(codes::E_DUP_BINDING);
                if is_same && is_compose {
                    d = d.with_help(format!(
                        "take '{iname}' out of both modules and list it once: `compose A, B, {{ {iname} }}`"
                    ));
                } else if other != mid {
                    let name = |m: MachineId| &prog.machines[m.0 as usize].name;
                    d = d.with_help(format!(
                        "it stands for machine '{}' in one module and for '{}' in the other",
                        name(mid),
                        name(other)
                    ));
                }
                diag.report(d)?;
                return Ok(None);
            }

            let all_private: BTreeSet<EventId> = m1
                .private_events
                .union(&m2.private_events)
                .copied()
                .collect();
            let all_public: BTreeSet<EventId> = m1
                .sends
                .union(&m1.receives)
                .chain(m2.sends.iter())
                .chain(m2.receives.iter())
                .copied()
                .collect();

            // 2) Private events must be disjoint from public sends/receives.
            if let Some(&eid) = all_private.intersection(&all_public).next() {
                let ename = prog.events[eid.0 as usize].name.clone();
                diag.report(
                    Diagnostic::error(
                        span,
                        format!(
                            "private event '{ename}' conflicts with public sends/receives across modules"
                        ),
                    )
                    .with_code(codes::E_HIDDEN_EVENT_CONFLICT),
                )?;
                return Ok(None);
            }

            // 3) Private events must not appear in payload permissions of public events.
            for &eid in &all_public {
                let payload = prog.events[eid.0 as usize].payload.clone();
                if let Some(peid) = payload_contains_any_event(&payload, &all_private, prog) {
                    let pname = prog.events[peid.0 as usize].name.clone();
                    let ename = prog.events[eid.0 as usize].name.clone();
                    diag.report(
                        Diagnostic::error(
                            span,
                            format!(
                                "private event '{pname}' appears in payload permissions of public event '{ename}'"
                            ),
                        )
                        .with_code(codes::E_HIDDEN_EVENT_CONFLICT),
                    )?;
                    return Ok(None);
                }
            }

            // 4) Private events must not appear in receives of unbound/uncreated interfaces.
            let m1_keys: BTreeSet<InterfaceId> = m1.interface_def.keys().copied().collect();
            let m2_keys: BTreeSet<InterfaceId> = m2.interface_def.keys().copied().collect();
            let open_ifaces: Vec<InterfaceId> = m1
                .creates
                .symmetric_difference(&m1_keys)
                .chain(m2.creates.symmetric_difference(&m2_keys))
                .copied()
                .collect();
            for iid in open_ifaces {
                if let Some(&peid) = all_private
                    .intersection(&prog.interfaces[iid.0 as usize].receives)
                    .next()
                {
                    let pname = prog.events[peid.0 as usize].name.clone();
                    let iname = prog.interfaces[iid.0 as usize].name.clone();
                    diag.report(
                        Diagnostic::error(
                            span,
                            format!(
                                "private event '{pname}' appears in receivable events of interface '{iname}'"
                            ),
                        )
                        .with_code(codes::E_HIDDEN_EVENT_CONFLICT),
                    )?;
                    return Ok(None);
                }
            }

            // 4b) Private events of one module must not appear in constructor payload permissions
            // of interfaces bound or created by the peer module.
            for &iid in m1_keys.union(&m1.creates) {
                let payload = prog.interfaces[iid.0 as usize].payload.clone();
                if let Some(peid) = payload_contains_any_event(&payload, &m2.private_events, prog) {
                    let pname = prog.events[peid.0 as usize].name.clone();
                    let iname = prog.interfaces[iid.0 as usize].name.clone();
                    diag.report(
                        Diagnostic::error(
                            span,
                            format!(
                                "private event '{pname}' appears in constructor permissions of public interface '{iname}'"
                            ),
                        )
                        .with_code(codes::E_HIDDEN_EVENT_CONFLICT),
                    )?;
                    return Ok(None);
                }
            }
            for &iid in m2_keys.union(&m2.creates) {
                let payload = prog.interfaces[iid.0 as usize].payload.clone();
                if let Some(peid) = payload_contains_any_event(&payload, &m1.private_events, prog) {
                    let pname = prog.events[peid.0 as usize].name.clone();
                    let iname = prog.interfaces[iid.0 as usize].name.clone();
                    diag.report(
                        Diagnostic::error(
                            span,
                            format!(
                                "private event '{pname}' appears in constructor permissions of public interface '{iname}'"
                            ),
                        )
                        .with_code(codes::E_HIDDEN_EVENT_CONFLICT),
                    )?;
                    return Ok(None);
                }
            }

            // 5) Monitor maps must be disjoint.
            for &mon in m1.monitor_map.keys() {
                if m2.monitor_map.contains_key(&mon) {
                    let mname = prog.machines[mon.0 as usize].name.clone();
                    diag.report(
                        Diagnostic::error(
                            span,
                            format!(
                                "monitor '{mname}' is attached in multiple modules being combined"
                            ),
                        )
                        .with_code(codes::E_MODULE_ERROR),
                    )?;
                    return Ok(None);
                }
            }

            // 6) Compose requires disjoint sends & creates (Union allows overlap).
            if is_compose {
                let mut shared = m1.sends.intersection(&m2.sends);
                if let Some(&eid) = shared.find(|&&eid| eid != EVENT_HALT) {
                    let ename = prog.events[eid.0 as usize].name.clone();
                    diag.report(
                        Diagnostic::error(
                            span,
                            format!(
                                "output sends are not disjoint in compose: event '{ename}' is sent by multiple modules"
                            ),
                        )
                        .with_code(codes::E_MODULE_ERROR),
                    )?;
                    return Ok(None);
                }
                if let Some(&iid) = m1.creates.intersection(&m2.creates).next() {
                    let iname = prog.interfaces[iid.0 as usize].name.clone();
                    diag.report(
                        Diagnostic::error(
                            span,
                            format!(
                                "output creates are not disjoint in compose: interface '{iname}' is created by multiple modules"
                            ),
                        )
                        .with_code(codes::E_MODULE_ERROR),
                    )?;
                    return Ok(None);
                }
            }
        }
    }

    let mut out = ModuleInfo::default();
    for m in infos {
        out.private_events.extend(m.private_events);
        out.private_interfaces.extend(m.private_interfaces);
        out.sends.extend(m.sends);
        out.can_send.extend(m.can_send);
        out.receives.extend(m.receives);
        out.creates.extend(m.creates);
        for (k, n) in m.listed {
            *out.listed.entry(k).or_default() += n;
        }
        for (k, v) in m.interface_def {
            out.interface_def.insert(k, v);
        }
        for (k, v) in m.link_map {
            out.link_map.insert(k, v);
        }
        for (k, v) in m.monitor_map {
            out.monitor_map.insert(k, v);
        }
    }
    Ok(Some(out))
}
