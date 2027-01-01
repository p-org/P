//! The machines and the specs of a test with a block: `system`, `check S;` and `check S in M;`.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::TopDecl;
use p_syntax::ast::{
    CheckClause, Ident, MachineKind, ModExpr, ProgramFile, SpecGroupDecl, TestBlock, TestDecl,
};
use smol_str::SmolStr;

use crate::effects::{creatable, creation_site, misfits};
use crate::env::AstIndex;
use crate::hir::{
    EventId, HirExpected, HirSpecUse, InterfaceId, MachineId, ModuleInfo, Program, TestId,
};
use crate::index::SymbolRef;
use crate::module_algebra::{bind, check_observed, combine, find_spec, summarize};
use crate::with_did_you_mean;

/// Reports members of a group that are no specs. What they observe is checked where a test uses it.
pub fn check_spec_group(
    group: &SpecGroupDecl,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    for used in &group.specs {
        if let Some(&other) = prog.spec_group_by_name.get(&prog.full_name(&used.machine)) {
            prog.index
                .record_ref(SymbolRef::SpecGroup(other), used.machine.span);
            let message = format!("'{}' is itself a group of specs", used.machine.as_str());
            diag.report(
                Diagnostic::error(used.span, message)
                    .with_code(codes::E_MODULE_ERROR)
                    .with_help("name its specs here, or name both groups in `check`"),
            )?;
            continue;
        }
        find_spec(&used.machine, prog, diag)?;
    }
    Ok(())
}

/// The machines of a test. `main` already names the driver, so `system` need not do it.
pub fn check_system(
    system: &ModExpr,
    driver: &Ident,
    info: ModuleInfo,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<Option<ModuleInfo>, StrictAbort> {
    if !names_only_machines("system", system, &info, diag)? {
        return Ok(None);
    }
    let Some(&mid) = prog.machine_by_name.get(&prog.full_name(driver)) else {
        return Ok(Some(info));
    };
    let machine = &prog.machines[mid.0 as usize];
    let Some(iid) = machine.implicit_interface else {
        return Ok(Some(info));
    };
    if info.interface_def.values().any(|&m| m == mid) {
        return Ok(Some(info));
    }
    if let Some(&other) = info.interface_def.get(&iid) {
        let message = format!(
            "'{}' stands for '{}' in the `system`, so it cannot also be the driver",
            machine.name, prog.machines[other.0 as usize].name
        );
        diag.report(Diagnostic::error(driver.span, message).with_code(codes::E_MODULE_ERROR))?;
        return Ok(None);
    }
    let mut only_driver = ModuleInfo::default();
    bind(&mut only_driver, iid, mid, prog);
    only_driver.listed.insert(iid, 1);
    summarize(&mut only_driver, prog);
    combine(vec![info, only_driver], false, system.span(), prog, diag)
}

fn names_only_machines(
    word: &str,
    expr: &ModExpr,
    info: &ModuleInfo,
    diag: &mut DiagnosticBag,
) -> Result<bool, StrictAbort> {
    if !info.monitor_map.is_empty() {
        let message = format!(
            "`{word}` only names machines, but this module also attaches specs with `assert`"
        );
        diag.report(
            Diagnostic::error(expr.span(), message)
                .with_code(codes::E_MODULE_ERROR)
                .with_help("name the specs of a test with `check S, T;`"),
        )?;
    }
    Ok(info.monitor_map.is_empty())
}

/// What a machine of the system that is missing in it means for the test.
pub fn missing_machine(
    test: &TestDecl,
    created: InterfaceId,
    info: &ModuleInfo,
    prog: &Program,
) -> Diagnostic {
    let name = &prog.interfaces[created.0 as usize].name;
    let creator = info.link_map.iter().find_map(|(creator, links)| {
        let (&used, _) = links.iter().find(|&(_, &bound)| bound == created)?;
        Some((*info.interface_def.get(creator)?, used))
    });
    let mut message = format!(
        "the `system` of test '{}' has no '{name}'",
        test.name.as_str()
    );
    let mut site = None;
    if let Some((mid, used)) = creator {
        let creator = &prog.machines[mid.0 as usize].name;
        message.push_str(&format!(", but '{creator}' creates one"));
        site = creation_site(prog, mid, used);
    }
    let d = Diagnostic::error(test.expr.span(), message).with_code(codes::E_UNBOUND_INTERFACE);
    match site {
        Some(site) => d.with_secondary(site, "here"),
        None => d,
    }
}

/// Attaches the specs of one `check` clause: to all machines of the test, or to those of the module
/// that it names with `in`.
pub fn attach_specs(
    idx: usize,
    clause: usize,
    check: &CheckClause,
    part: Option<&(&ModExpr, ModuleInfo)>,
    info: &ModuleInfo,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    for used in &check.specs {
        match prog.spec_group_by_name.get(&prog.full_name(&used.machine)) {
            Some(&group) => prog
                .index
                .record_ref(SymbolRef::SpecGroup(group), used.machine.span),
            None => {
                find_spec(&used.machine, prog, diag)?;
            }
        }
    }
    let mut can_send = info.can_send.clone();
    let mut interfaces: Vec<InterfaceId> = info.interface_def.keys().copied().collect();
    let mut within = None;
    // Machines of the module that other modules of the system contain as well.
    let mut shared = Vec::new();
    if let Some((expr, part)) = part {
        if !names_only_machines("in", expr, part, diag)? {
            return Ok(());
        }
        can_send.clear();
        interfaces = part.interface_def.keys().copied().collect();
        for iid in &interfaces {
            // The name counts, so the spec follows a `replace` in the system.
            let Some(&mid) = info.interface_def.get(iid) else {
                let message = format!(
                    "'{}' is not in the `system` of test '{}'",
                    prog.interfaces[iid.0 as usize].name, prog.tests[idx].name
                );
                diag.report(
                    Diagnostic::error(expr.span(), message).with_code(codes::E_MODULE_ERROR),
                )?;
                return Ok(());
            };
            let named = part.interface_def[iid];
            let is_replaced = prog.interfaces[iid.0 as usize].implicit_machine != Some(named);
            if is_replaced && named != mid {
                let machine = |m: MachineId| &prog.machines[m.0 as usize].name;
                let message = format!(
                    "'{}' stands for '{}' in this module, but for '{}' in the `system` of test '{}'",
                    prog.interfaces[iid.0 as usize].name,
                    machine(named),
                    machine(mid),
                    prog.tests[idx].name
                );
                diag.report(
                    Diagnostic::error(expr.span(), message).with_code(codes::E_MODULE_ERROR),
                )?;
                return Ok(());
            }
            can_send.extend(&prog.machines[mid.0 as usize].can_send);
            if info.listed.get(iid) > part.listed.get(iid) {
                shared.push((*iid, mid));
            }
        }
        within = Some(module_name(expr, part, prog));
    }

    for i in 0..prog.tests[idx].checks.len() {
        let used = &prog.tests[idx].checks[i];
        if used.clause != clause {
            continue;
        }
        let (spec, span) = (used.spec, used.span);
        if check_observed(spec, span, &can_send, prog, diag)?
            && let Some(within) = &within
        {
            check_not_shared(spec, span, within, &shared, prog, diag)?;
        }
        let used = &mut prog.tests[idx].checks[i];
        used.interfaces.clone_from(&interfaces);
        used.within.clone_from(&within);
    }
    Ok(())
}

/// `in M` says that a spec watches what `M` sends. If other modules of the system contain the same
/// machine, nobody can tell whose messages it sends.
fn check_not_shared(
    spec: MachineId,
    span: Span,
    within: &str,
    shared: &[(InterfaceId, MachineId)],
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let observes = &prog.machines[spec.0 as usize].observes;
    for (iid, mid) in shared {
        let can_send = &prog.machines[mid.0 as usize].can_send;
        let Some(event) = can_send.intersection(observes).next() else {
            continue;
        };
        let machine = &prog.interfaces[iid.0 as usize].name;
        let message = format!(
            "'{}' observes '{}', which '{machine}' sends, and '{machine}' is not only in '{within}' \
             but also in another module of the system",
            prog.machines[spec.0 as usize].name, prog.events[event.0 as usize].name,
        );
        diag.report(
            Diagnostic::error(span, message)
                .with_code(codes::E_MODULE_ERROR)
                .with_help("check the spec without `in`, or list the machine in one module"),
        )?;
        return Ok(());
    }
    Ok(())
}

/// How a trace names the module of `check S in M`.
fn module_name(expr: &ModExpr, info: &ModuleInfo, prog: &Program) -> SmolStr {
    if let ModExpr::Named(name) = expr {
        return prog.full_name(name);
    }
    let names: Vec<&str> = (info.interface_def.keys())
        .map(|iid| prog.interfaces[iid.0 as usize].name.as_str())
        .collect();
    SmolStr::new(format!("{{ {} }}", names.join(", ")))
}

/// Finds what `expect violation X;` names: an invariant, or a spec that the test checks.
pub fn check_expectation(
    idx: usize,
    block: &TestBlock,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let Some(name) = &block.expect else {
        return Ok(());
    };
    let error = |message: String, help: &str| {
        let error = Diagnostic::error(name.span, message).with_code(codes::E_EXPECTATION);
        error.with_help(help)
    };
    for r in &block.reachables {
        let message = "a test that expects a violation ends when it finds one, so it has no \
                       `reachable`";
        diag.report(
            Diagnostic::error(r.span, message)
                .with_code(codes::E_EXPECTATION)
                .with_secondary(name.span, "the expected violation")
                .with_help("write another test for the `reachable`"),
        )?;
    }
    let text = name.as_str();
    let full_name = prog.full_name(name);
    if let Some(inv) = (prog.verif.invariants.iter()).find(|i| i.name == full_name) {
        let id = inv.id;
        prog.index.record_ref(SymbolRef::Invariant(id), name.span);
        prog.tests[idx].expect = Some(HirExpected::Invariant(id));
        return Ok(());
    }
    if let Some(&mid) = prog.machine_by_name.get(&full_name) {
        prog.index.record_ref(SymbolRef::Machine(mid), name.span);
        let kind = prog.machines[mid.0 as usize].kind;
        if kind != MachineKind::Spec {
            let word = prog.machines[mid.0 as usize].kind_word();
            let message = format!("'{text}' is a {word}, which nothing can violate");
            diag.report(error(message, "name an invariant or a spec"))?;
        } else if !prog.tests[idx].checks.iter().any(|used| used.spec == mid) {
            let message = format!("the test does not check '{text}', so it cannot violate it");
            diag.report(error(message, &format!("add `check {text};` to the test")))?;
        } else {
            prog.tests[idx].expect = Some(HirExpected::Spec(mid));
        }
        return Ok(());
    }
    let group = prog.verif.groups.iter().find(|g| g.name == full_name);
    let members: Vec<&str> = match group {
        Some(group) => (group.invariants.iter())
            .map(|i| prog.verif.invariants[i.0 as usize].name.as_str())
            .collect(),
        None => match prog.spec_group_by_name.get(&full_name) {
            Some(g) => (prog.spec_groups[g.0 as usize].specs.iter())
                .map(|used| prog.machines[used.spec.0 as usize].name.as_str())
                .collect(),
            None => {
                let what = format!("there is no invariant or spec '{text}'");
                let error = Diagnostic::error(name.span, what).with_code(codes::E_EXPECTATION);
                let invariants = prog.verif.invariants.iter().map(|i| i.name.as_str());
                let specs = prog.machines.iter().filter(|m| m.kind == MachineKind::Spec);
                let known = invariants.chain(specs.map(|m| m.name.as_str()));
                return diag.report(with_did_you_mean(error, text, known));
            }
        },
    };
    let message = format!("'{text}' is a group, and a test expects one violation");
    let help = format!(
        "name the one that this test has to break: {}",
        members.join(", ")
    );
    diag.report(error(message, &help))
}

/// Reports a spec that the test checks twice in the same way, and a test that checks nothing.
pub fn check_all_clauses(
    idx: usize,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let test = &prog.tests[idx];
    let mut seen: BTreeMap<(MachineId, &[InterfaceId]), Span> = BTreeMap::new();
    // A clause with a mistake has attached its specs to no machine.
    let attached = |used: &&HirSpecUse| used.args.is_none() && !used.interfaces.is_empty();
    for used in test.checks.iter().filter(attached) {
        if let Some(first) = seen.insert((used.spec, &used.interfaces), used.span) {
            let message = format!(
                "the test already checks '{}'",
                prog.machines[used.spec.0 as usize].name
            );
            diag.report(
                Diagnostic::error(used.span, message)
                    .with_code(codes::E_MODULE_ERROR)
                    .with_secondary(first, "here"),
            )?;
        }
    }
    // Its block says what else the test looks for.
    let looks_for_something = matches!(test.expect, Some(HirExpected::Invariant(_)))
        || (prog.verif.reachables.iter()).any(|r| r.test == Some(test.id));
    let checks_nothing = test.checks.is_empty() && !looks_for_something;
    let mut specs = prog.machines.iter().filter(|m| m.kind == MachineKind::Spec);
    // Nobody has to check the specs of a library.
    let has_own_spec = specs.any(|m| !prog.projects.is_of_other_project(m.span.file));
    if checks_nothing && has_own_spec {
        diag.warn(
            Diagnostic::warning(test.span, format!("test '{}' checks no spec", test.name))
                .with_help("name the specs that it should check: `check S, T;`"),
        );
    }
    Ok(())
}

/// Reports a machine that replaces another one, but never takes what the system of a test sends to it.
/// What only the helpers of the old machine send to it does not matter, as they do not run.
pub fn check_replacements(
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let mut said = BTreeSet::new();
    for (idx, test) in prog.tests.iter().enumerate() {
        let ast = ast_index.test_ast.get(&TestId(idx as u32));
        let Some(TopDecl::Test(ast)) = ast.map(|&(file, decl)| &files[file].decls[decl]) else {
            continue;
        };
        let Some(info) = test.info.as_ref().filter(|_| ast.block.is_some()) else {
            continue;
        };
        for (misfit, (sender, sent)) in misfits(prog, test.main, info) {
            // Several tests can share one system.
            if !said.insert(misfit) {
                continue;
            }
            let name = |mid: MachineId| &prog.machines[mid.0 as usize].name;
            let (old, new) = (name(misfit.old), name(misfit.new));
            let event = event_names([misfit.event], prog);
            let message = format!(
                "'{new}' cannot replace '{old}' in test '{}': '{}' sends it {event}, and '{new}' \
                 takes that in none of its states",
                test.name,
                name(sender)
            );
            let error = Diagnostic::error(ast.expr.span(), message)
                .with_code(codes::E_MODULE_ERROR)
                .with_secondary(sent, "the event is sent here")
                .with_help(format!("handle {event} in '{new}', or `ignore` it there"));
            diag.report(error)?;
        }
    }
    Ok(())
}

/// Warns about specs that no test checks, and about machines that are in the system of tests although
/// nothing can create them there.
pub fn warn_about_unused(
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &Program,
    diag: &mut DiagnosticBag,
) {
    let mut created: BTreeSet<InterfaceId> = BTreeSet::new();
    let mut never_created: BTreeMap<InterfaceId, (Span, &SmolStr)> = BTreeMap::new();
    let mut checked: BTreeSet<MachineId> = BTreeSet::new();
    let mut has_check = false;
    for (idx, test) in prog.tests.iter().enumerate() {
        let Some(info) = &test.info else {
            continue;
        };
        checked.extend(info.monitor_map.keys());
        checked.extend(test.checks.iter().map(|used| used.spec));
        has_check |= !test.checks.is_empty();
        let ast = ast_index.test_ast.get(&TestId(idx as u32));
        let Some(TopDecl::Test(ast)) = ast.map(|&(file, decl)| &files[file].decls[decl]) else {
            continue;
        };
        let reached = creatable(prog, test.main, info);
        if ast.block.is_some() {
            for iid in info
                .interface_def
                .keys()
                .filter(|iid| !reached.contains(iid))
            {
                never_created
                    .entry(*iid)
                    .or_insert((ast.expr.span(), &test.name));
            }
        }
        created.extend(reached);
    }
    // Several tests can share one system, so one that needs the machine is enough.
    never_created.retain(|iid, _| !created.contains(iid));
    let mut by_test: BTreeMap<&SmolStr, (Span, Vec<String>)> = BTreeMap::new();
    for (iid, (span, test)) in never_created {
        let (_, names) = by_test.entry(test).or_insert((span, Vec::new()));
        names.push(format!("'{}'", prog.interfaces[iid.0 as usize].name));
    }
    for (test, (span, names)) in by_test {
        let names = names.join(", ");
        let message = format!("test '{test}' never creates {names} from its `system`");
        diag.warn(Diagnostic::warning(span, message));
    }
    if !has_check {
        return;
    }
    for spec in prog.machines.iter().filter(|m| m.kind == MachineKind::Spec) {
        if !checked.contains(&spec.id) {
            let message = format!("no test checks spec '{}'", spec.name);
            let help = format!("add `check {};` to a test", spec.name);
            diag.warn(Diagnostic::warning(spec.span, message).with_help(help));
        }
    }
}

/// The events of `events` by name, for messages.
pub fn event_names(events: impl IntoIterator<Item = EventId>, prog: &Program) -> String {
    let names: Vec<String> = (events.into_iter())
        .map(|eid| format!("'{}'", prog.events[eid.0 as usize].name))
        .collect();
    names.join(", ")
}
