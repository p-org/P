//! LSP 3.17 language intelligence powered strictly by read-only `p-sema::SemanticIndex`,
//! `p-sema::Program`, `p-lint`, and `p-syntax::fmt`.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, LabelStyle, Severity, codes};
use p_sema::constants::constant_text;
use p_sema::hir::{
    EVENT_HALT, EVENT_NULL, FunId, FunRole, HirExpected, HirExpr, HirExprKind, HirLValue,
    HirLValueKind, HirStmt, HirTestDecl, MachineId, Program, PureId, TestId, VarId, VarRole,
};
use p_sema::projects::split_project;
use p_sema::ty::{PType, format_type};
use p_sema::{BufferKind, InvariantGroupKind, MachineKind, SymbolRef, Temperature};
use p_span::{FileId, SourceFile, Span};
use p_syntax::ast::{
    EventRef, FunBody, HandlerRef, Ident, MachineDecl, ProgramFile, RecvCase, StateItem, Stmt,
    TopDecl,
};
use p_syntax::{
    FormatOptions, Token, TokenKind, did_you_mean, format_p_with_projects, lex, parse,
    parse_with_projects,
};

use crate::analysis::{AnalysisSnapshot, WorkspaceState};
use crate::protocol::{
    CodeAction, CompletionItem, DiagnosticRelatedInformation, DocumentSymbol, Hover, Location,
    LspDiagnostic, MarkupContent, Position, PrepareRenameResult, PublishDiagnosticsParams, Range,
    TextEdit, WorkspaceEdit, completion_item_kind, diagnostic_severity, full_document_range,
    offset_to_position, position_to_offset, span_to_range, symbol_kind,
};

// ---- 1. Diagnostics (`textDocument/publishDiagnostics`) ----

/// Computes per-URI `publishDiagnostics` notifications from the latest [`AnalysisSnapshot`],
/// explicitly clearing diagnostics on previously-errored files that are now clean.
pub fn collect_publish_diagnostics(
    workspace: &mut WorkspaceState,
) -> Vec<PublishDiagnosticsParams> {
    let mut grouped: BTreeMap<String, Vec<LspDiagnostic>> = BTreeMap::new();

    // Ensure every previously-published URI is cleared if no longer producing diagnostics.
    for uri in &workspace.published_uris {
        grouped.entry(uri.clone()).or_default();
    }

    if let Some(snap) = &workspace.snapshot {
        for uri in snap.file_to_uri.values() {
            grouped.entry(uri.clone()).or_default();
        }
        if let Some(tu) = &snap.trigger_uri {
            grouped.entry(tu.clone()).or_default();
        }

        for diag in snap.diagnostics.iter().chain(snap.lints.iter()) {
            if let Some((uri, lsp_diag)) = convert_diagnostic(snap, diag) {
                grouped.entry(uri).or_default().push(lsp_diag);
            }
        }
    }

    // Track URIs that still have active diagnostics so future edits clear them when fixed.
    workspace.published_uris = grouped
        .iter()
        .filter(|(_, diags)| !diags.is_empty())
        .map(|(uri, _)| uri.clone())
        .collect();

    grouped
        .into_iter()
        .map(|(uri, diagnostics)| PublishDiagnosticsParams {
            version: workspace.document_version(&uri),
            uri,
            diagnostics,
        })
        .collect()
}

fn convert_diagnostic(
    snap: &AnalysisSnapshot,
    diag: &Diagnostic,
) -> Option<(String, LspDiagnostic)> {
    let sm = &snap.source_map;
    let (uri, range) = match diag.primary_span() {
        Some(sp) => {
            let uri = snap.uri_for_file(sp.file)?.to_string();
            let range = span_to_range(sm, sp)?;
            (uri, range)
        }
        None => {
            let uri = snap.trigger_uri.clone()?;
            let zero = Position {
                line: 0,
                character: 0,
            };
            (
                uri,
                Range {
                    start: zero,
                    end: zero,
                },
            )
        }
    };

    let severity = Some(match diag.severity {
        Severity::Error => diagnostic_severity::ERROR,
        Severity::Warning => diagnostic_severity::WARNING,
        Severity::Note => diagnostic_severity::INFORMATION,
    });

    let mut message = diag.message.clone();
    if let Some(help) = &diag.help {
        message.push_str(&format!("\nhelp: {help}"));
    } else if let Some((_, cand)) = suggest_typo_for_diag(snap, diag) {
        message.push_str(&format!("\nhelp: did you mean '{cand}'?"));
    }

    let related: Vec<DiagnosticRelatedInformation> = diag
        .labels
        .iter()
        .filter(|l| !l.span.is_dummy() && (l.style == LabelStyle::Secondary || l.message.is_some()))
        .filter_map(|l| {
            let msg = l.message.as_ref()?;
            let loc_uri = snap.uri_for_file(l.span.file)?.to_string();
            let loc_range = span_to_range(sm, l.span)?;
            Some(DiagnosticRelatedInformation {
                location: Location {
                    uri: loc_uri,
                    range: loc_range,
                },
                message: msg.clone(),
            })
        })
        .collect();

    Some((
        uri,
        LspDiagnostic {
            range,
            severity,
            code: diag.code.map(String::from),
            source: Some("p4".to_string()),
            message,
            related_information: if related.is_empty() {
                None
            } else {
                Some(related)
            },
        },
    ))
}

// ---- 2. Hover (`textDocument/hover`) ----

pub fn hover(snap: &AnalysisSnapshot, uri: &str, pos: Position) -> Option<Hover> {
    let prog = snap.program.as_ref()?;
    let fid = snap.file_id_for_uri(uri)?;
    let sf = snap.source_map.get(fid)?;
    let offset = position_to_offset(sf, pos);

    if let Some((span, sym)) = prog.index.symbol_at(fid, offset) {
        let canon = canonical_symbol(prog, sym);
        let value = render_symbol_hover(prog, canon);
        return Some(Hover {
            contents: MarkupContent {
                kind: "markdown".to_string(),
                value,
            },
            range: span_to_range(&snap.source_map, span),
        });
    }

    if let Some((span, ty_id)) = prog.index.type_at(fid, offset) {
        let ty = prog.types.get(ty_id);
        if !ty.is_error() {
            let rendered = format_type(ty, prog);
            return Some(Hover {
                contents: MarkupContent {
                    kind: "markdown".to_string(),
                    value: format!("```p\n{rendered}\n```"),
                },
                range: span_to_range(&snap.source_map, span),
            });
        }
    }

    None
}

fn render_symbol_hover(prog: &Program, sym: SymbolRef) -> String {
    match sym {
        SymbolRef::Machine(mid) => {
            let m = &prog.machines[mid.0 as usize];
            let kind = machine_kind_str(m.kind);
            let mut header = format!("{kind} {}", m.name);
            if !m.params.is_empty() {
                header.push_str(&format!("({})", format_params(prog, &m.params)));
            }
            if m.is_monitor() && !m.observes.is_empty() {
                let evs = format_event_list(prog, m.observes.iter().copied());
                header.push_str(&format!(" observes {evs}"));
            }
            if let Some(kind) = m.buffer {
                header.push_str(&format!(" [buffer = {}]", kind.name()));
            }
            let mut extra = Vec::new();
            if m.params.is_empty() && m.payload != PType::Null && !m.payload.is_error() {
                extra.push(format!(
                    "entry payload: `{}`",
                    format_type(&m.payload, prog)
                ));
            }
            if !m.receives.is_empty() {
                extra.push(format!(
                    "receives: `{}`",
                    format_event_list(prog, m.receives.iter().copied())
                ));
            }
            if !m.sends.is_empty() {
                extra.push(format!(
                    "sends: `{}`",
                    format_event_list(prog, m.sends.iter().copied())
                ));
            }
            if !m.states.is_empty() && !m.states[0].is_unnamed() {
                let st_names: Vec<&str> = m.states.iter().map(|s| s.name.as_str()).collect();
                extra.push(format!("states: `{}`", st_names.join(", ")));
            }
            format_md_block(&header, &extra)
        }
        SymbolRef::State(mid, sid) => {
            let m = &prog.machines[mid.0 as usize];
            let st = &m.states[sid.0 as usize];
            let start_kw = if st.is_start { "start " } else { "" };
            let temp_kw = match st.temperature {
                Temperature::Warm => "warm",
                Temperature::Hot => "hot",
                Temperature::Cold => "cold",
            };
            let header = format!("{start_kw}{temp_kw} state {}", st.name);
            let mut extra = vec![format!("in {} `{}`", machine_kind_str(m.kind), m.name)];
            if !st.actions.is_empty() {
                let actions: Vec<&str> = st.actions.iter().map(|a| a.name.as_str()).collect();
                extra.push(format!("actions: `{}`", actions.join(", ")));
            }
            format_md_block(&header, &extra)
        }
        SymbolRef::Event(eid) => {
            let ev = &prog.events[eid.0 as usize];
            let ghost = if ev.is_ghost { "ghost " } else { "" };
            let header = if ev.payload == PType::Null {
                format!("{ghost}event {};", ev.name)
            } else {
                format!(
                    "{ghost}event {}: {};",
                    ev.name,
                    format_type(&ev.payload, prog)
                )
            };
            format_md_block(&header, &[])
        }
        SymbolRef::EventSet(esid) => {
            let es = &prog.event_sets[esid.0 as usize];
            let evs = format_event_list(prog, es.events.iter().copied());
            format_md_block(&format!("eventset {} = {{ {evs} }};", es.name), &[])
        }
        SymbolRef::Fun(fid) => {
            let f = &prog.funs[fid.0 as usize];
            let header = format_fun_signature(prog, fid);
            let mut extra = Vec::new();
            if let Some(mid) = f.owner {
                let m = &prog.machines[mid.0 as usize];
                extra.push(format!(
                    "member of {} `{}`",
                    machine_kind_str(m.kind),
                    m.name
                ));
            }
            format_md_block(&header, &extra)
        }
        SymbolRef::Pure(pid) => {
            let p = &prog.pures[pid.0 as usize];
            let ret = format_type(&p.ret, prog);
            if p.is_const {
                let header = format!("const {}: {ret};", p.name);
                return format_md_block(&header, &[DEFINED_BY_TEST.to_string()]);
            }
            let header = format!("pure {}({}): {ret}", p.name, format_params(prog, &p.params));
            let mut extra = vec!["pure verification function".to_string()];
            extra.extend(p.is_open.then(|| DEFINED_BY_TEST.to_string()));
            format_md_block(&header, &extra)
        }
        SymbolRef::Var(vid) => {
            let v = &prog.vars[vid.0 as usize];
            let owner = v.owner_machine.map(|mid| &prog.machines[mid.0 as usize]);
            let machine_of_param = owner.filter(|m| m.params.contains(&vid));
            let word = match (v.is_ghost, machine_of_param) {
                (_, Some(_)) => "",
                _ if v.role == VarRole::TestParam => "",
                (true, None) => "ghost var ",
                (false, None) => "var ",
            };
            let header = format!("{word}{}: {}", v.name, format_type(&v.ty, prog));
            let role_desc = match v.role {
                VarRole::Field => match owner {
                    Some(m) => {
                        let what = if machine_of_param.is_some() {
                            "parameter"
                        } else {
                            "field"
                        };
                        format!("{what} of {} `{}`", machine_kind_str(m.kind), m.name)
                    }
                    None => "machine field".to_string(),
                },
                VarRole::Param => "parameter".to_string(),
                VarRole::Local => "local variable".to_string(),
                VarRole::GlobalParam => "global parameter".to_string(),
                VarRole::TestParam => match test_of_param(prog, vid) {
                    Some(test) => format!("parameter of test `{}`", test.name),
                    None => "test parameter".to_string(),
                },
                VarRole::QuantBinder => "quantifier binder".to_string(),
            };
            format_md_block(&header, &[role_desc])
        }
        SymbolRef::Enum(eid) => {
            let en = &prog.enums[eid.0 as usize];
            let elems: Vec<&str> = en.elements.iter().map(|e| e.name.as_str()).collect();
            format_md_block(&format!("enum {} {{ {} }}", en.name, elems.join(", ")), &[])
        }
        SymbolRef::EnumElem(eid, elem_id) => {
            let en = &prog.enums[eid.0 as usize];
            let el = &en.elements[elem_id.0 as usize];
            format_md_block(
                &format!("enum {}::{} = {}", en.name, el.name, el.value),
                &[],
            )
        }
        SymbolRef::TypeDef(tid) => {
            let td = &prog.typedefs[tid.0 as usize];
            format_md_block(
                &format!("type {} = {};", td.name, format_type(&td.ty, prog)),
                &[],
            )
        }
        SymbolRef::ForeignType(ftid) => {
            let ft = &prog.foreign_types[ftid.0 as usize];
            format_md_block(&format!("type {};", ft.name), &["foreign type".to_string()])
        }
        SymbolRef::Interface(iid) => {
            let iface = &prog.interfaces[iid.0 as usize];
            let payload = if iface.payload == PType::Null {
                String::new()
            } else {
                format_type(&iface.payload, prog)
            };
            let mut header = format!("interface {}({payload})", iface.name);
            if !iface.receives.is_empty() {
                header.push_str(&format!(
                    " receives {}",
                    format_event_list(prog, iface.receives.iter().copied())
                ));
            }
            header.push(';');
            format_md_block(&header, &[])
        }
        SymbolRef::Module(mod_id) => {
            let m = &prog.modules[mod_id.0 as usize];
            format_md_block(&format!("module {}", m.name), &[])
        }
        SymbolRef::Const(id) => {
            let c = &prog.consts[id.0 as usize];
            let ty = format_type(&c.ty, prog);
            let value = c.value.as_ref().map(|v| constant_text(prog, v));
            let text = value.unwrap_or_else(|| "?".to_string());
            format_md_block(&format!("const {}: {ty} = {text};", c.name), &[])
        }
        SymbolRef::SpecGroup(id) => {
            let group = &prog.spec_groups[id.0 as usize];
            let specs: Vec<&str> = (group.specs.iter())
                .map(|used| prog.machines[used.spec.0 as usize].name.as_str())
                .collect();
            format_md_block(
                &format!("specs {} = {};", group.name, specs.join(", ")),
                &[],
            )
        }
        SymbolRef::Test(tid) => {
            let t = &prog.tests[tid.0 as usize];
            let main_str = t
                .main
                .map(|mid| format!(" [main={}]", prog.machines[mid.0 as usize].name))
                .unwrap_or_default();
            let is_plain = t.main_args.is_none()
                && t.checks.is_empty()
                && t.params.is_empty()
                && t.expect.is_none();
            if is_plain {
                return format_md_block(&format!("test {}{main_str}", t.name), &[]);
            }
            let mut header = format!("test {}", t.name);
            if !t.params.is_empty() {
                header.push_str(&format!("({})", format_params(prog, &t.params)));
            }
            let name = |mid: MachineId| prog.machines[mid.0 as usize].name.as_str();
            let mut extra: Vec<String> = Vec::new();
            extra.extend(t.main.map(|mid| format!("starts with `{}`", name(mid))));
            if !t.checks.is_empty() {
                let mut seen = BTreeSet::new();
                let specs: Vec<&str> = (t.checks.iter())
                    .filter(|used| seen.insert(used.spec))
                    .map(|used| name(used.spec))
                    .collect();
                extra.push(format!("checks `{}`", specs.join("`, `")));
            }
            extra.extend(t.expect.map(|expected| {
                let name = match expected {
                    HirExpected::Invariant(id) => &prog.verif.invariants[id.0 as usize].name,
                    HirExpected::Spec(id) => &prog.machines[id.0 as usize].name,
                };
                format!("expects a violation of `{name}`")
            }));
            format_md_block(&header, &extra)
        }
        SymbolRef::Impl(iid) => {
            let imp = &prog.impls[iid.0 as usize];
            let main_str = imp
                .main
                .map(|mid| format!(" [main={}]", prog.machines[mid.0 as usize].name))
                .unwrap_or_default();
            format_md_block(&format!("implementation {}{main_str}", imp.name), &[])
        }
        SymbolRef::Reachable(id) => {
            let reachable = &prog.verif.reachables[id.0 as usize];
            let test = reachable
                .test
                .map(|test| format!("in test `{}`", prog.tests[test.0 as usize].name));
            let header = format!("reachable {}", reachable.name);
            format_md_block(&header, test.as_slice())
        }
        SymbolRef::Invariant(inv_id) => {
            let inv = &prog.verif.invariants[inv_id.0 as usize];
            let mut extra = Vec::new();
            if let Some(gid) = inv.group {
                let g = &prog.verif.groups[gid.0 as usize];
                let gk = match g.kind {
                    InvariantGroupKind::Lemma => "lemma",
                    InvariantGroupKind::Theorem => "theorem",
                };
                extra.push(format!("in {gk} `{}`", g.name));
            }
            format_md_block(&format!("invariant {}", inv.name), &extra)
        }
        SymbolRef::Group(gid) => {
            let g = &prog.verif.groups[gid.0 as usize];
            let gk = match g.kind {
                InvariantGroupKind::Lemma => "lemma",
                InvariantGroupKind::Theorem => "theorem",
            };
            format_md_block(&format!("{gk} {}", g.name), &[])
        }
    }
}

fn format_fun_signature(prog: &Program, fid: FunId) -> String {
    let f = &prog.funs[fid.0 as usize];
    let foreign = if f.is_foreign { "foreign " } else { "" };
    let ret = if f.ret == PType::Null {
        String::new()
    } else {
        format!(": {}", format_type(&f.ret, prog))
    };
    let creates = f
        .declared_creates
        .map(|iid| format!(" creates {}", prog.interfaces[iid.0 as usize].name))
        .unwrap_or_default();
    format!(
        "{foreign}fun {}({}){ret}{creates}",
        f.name,
        format_params(prog, &f.params)
    )
}

fn test_of_param(prog: &Program, param: VarId) -> Option<&HirTestDecl> {
    prog.tests.iter().find(|t| t.params.contains(&param))
}

fn format_params(prog: &Program, params: &[VarId]) -> String {
    let params: Vec<String> = (params.iter())
        .map(|vid| {
            let v = &prog.vars[vid.0 as usize];
            format!("{}: {}", v.name, format_type(&v.ty, prog))
        })
        .collect();
    params.join(", ")
}

fn format_md_block(code: &str, details: &[String]) -> String {
    let mut out = format!("```p\n{code}\n```");
    if !details.is_empty() {
        out.push_str("\n\n");
        out.push_str(&details.join(" · "));
    }
    out
}

fn format_event_list(prog: &Program, events: impl IntoIterator<Item = p_sema::EventId>) -> String {
    let names: Vec<&str> = events
        .into_iter()
        .filter_map(|eid| prog.events.get(eid.0 as usize).map(|e| e.name.as_str()))
        .collect();
    names.join(", ")
}

fn machine_kind_str(kind: MachineKind) -> &'static str {
    match kind {
        MachineKind::Machine => "machine",
        MachineKind::Spec => "spec",
        MachineKind::Scenario => "scenario",
    }
}

// ---- 3. Go-to-Definition (`textDocument/definition`) ----

pub fn goto_definition(snap: &AnalysisSnapshot, uri: &str, pos: Position) -> Option<Location> {
    let prog = snap.program.as_ref()?;
    let fid = snap.file_id_for_uri(uri)?;
    let sf = snap.source_map.get(fid)?;
    let offset = position_to_offset(sf, pos);

    let (_, sym) = prog.index.symbol_at(fid, offset)?;
    let canon = canonical_symbol(prog, sym);
    let def_span = prog.index.definition_of(canon)?;
    span_to_location(snap, def_span)
}

// ---- 4. Find References (`textDocument/references`) ----

pub fn find_references(
    snap: &AnalysisSnapshot,
    uri: &str,
    pos: Position,
    include_declaration: bool,
) -> Vec<Location> {
    let Some(prog) = snap.program.as_ref() else {
        return Vec::new();
    };
    let Some(fid) = snap.file_id_for_uri(uri) else {
        return Vec::new();
    };
    let Some(sf) = snap.source_map.get(fid) else {
        return Vec::new();
    };
    let offset = position_to_offset(sf, pos);

    let Some((_, sym)) = prog.index.symbol_at(fid, offset) else {
        return Vec::new();
    };
    let spans = collect_symbol_spans(prog, sym, include_declaration);
    spans
        .into_iter()
        .filter_map(|sp| span_to_location(snap, sp))
        .collect()
}

// ---- 5. Workspace Rename (`textDocument/prepareRename` & `textDocument/rename`) ----

pub fn prepare_rename(
    snap: &AnalysisSnapshot,
    uri: &str,
    pos: Position,
) -> Option<PrepareRenameResult> {
    let prog = snap.program.as_ref()?;
    let fid = snap.file_id_for_uri(uri)?;
    let sf = snap.source_map.get(fid)?;
    let offset = position_to_offset(sf, pos);

    let (span, sym) = prog.index.symbol_at(fid, offset)?;
    let canon = canonical_symbol(prog, sym);
    if !is_renameable_symbol(prog, canon) || project_of(snap, canon).is_some() {
        return None;
    }
    let range = span_to_range(&snap.source_map, span)?;
    let placeholder = sf.slice(span).to_string();
    Some(PrepareRenameResult { range, placeholder })
}

pub fn rename(
    snap: &AnalysisSnapshot,
    uri: &str,
    pos: Position,
    new_name: &str,
) -> Result<Option<WorkspaceEdit>, String> {
    if !is_valid_p_identifier(new_name) {
        return Err(format!(
            "'{new_name}' is not a valid non-keyword P identifier"
        ));
    }

    let Some(prog) = snap.program.as_ref() else {
        return Ok(None);
    };
    let Some(fid) = snap.file_id_for_uri(uri) else {
        return Ok(None);
    };
    let Some(sf) = snap.source_map.get(fid) else {
        return Ok(None);
    };
    let offset = position_to_offset(sf, pos);

    let Some((_, sym)) = prog.index.symbol_at(fid, offset) else {
        return Ok(None);
    };
    let canon = canonical_symbol(prog, sym);
    if !is_renameable_symbol(prog, canon) {
        return Err("cannot rename built-in or non-local symbol".to_string());
    }

    // The tests of the other project, which nobody sees from here, can use the name too.
    if let Some(project) = project_of(snap, canon) {
        return Err(format!(
            "this belongs to the project '{project}'; rename it there"
        ));
    }
    if let Some(reason) = prog.projects.taken(new_name) {
        return Err(reason);
    }

    let old_name = symbol_name(prog, canon);
    check_rename_conflict(prog, canon, new_name)?;

    let spans = collect_symbol_spans(prog, canon, true);
    if spans.is_empty() {
        return Ok(None);
    }

    let mut changes: BTreeMap<String, Vec<TextEdit>> = BTreeMap::new();
    for sp in spans {
        let Some(target_sf) = snap.source_map.get(sp.file) else {
            continue;
        };
        if let Some(expected) = old_name
            && target_sf.slice(sp) != expected
        {
            continue;
        }
        let Some(target_uri) = snap.uri_for_file(sp.file) else {
            continue;
        };
        let Some(range) = span_to_range(&snap.source_map, sp) else {
            continue;
        };
        changes
            .entry(target_uri.to_string())
            .or_default()
            .push(TextEdit {
                range,
                new_text: new_name.to_string(),
            });
    }

    Ok(Some(WorkspaceEdit { changes }))
}

fn check_rename_conflict(prog: &Program, sym: SymbolRef, new_name: &str) -> Result<(), String> {
    if symbol_name(prog, sym) == Some(new_name) {
        return Ok(());
    }
    match sym {
        SymbolRef::TypeDef(_)
        | SymbolRef::ForeignType(_)
        | SymbolRef::Enum(_)
        | SymbolRef::EventSet(_)
        | SymbolRef::Interface(_) => {
            check_type_ns_conflict(prog, new_name, sym)?;
        }
        SymbolRef::Machine(mid) => {
            check_type_ns_conflict(prog, new_name, sym)?;
            if check_global_value_ns_conflict(prog, new_name, sym).is_err()
                && verif_exprs_reference_sym(prog, SymbolRef::Machine(mid))
            {
                return Err(format!(
                    "renaming machine '{}' to '{new_name}' would be shadowed by an existing global value in verification expressions",
                    prog.machines[mid.0 as usize].name
                ));
            }
        }
        SymbolRef::Event(_) | SymbolRef::EnumElem(_, _) => {
            check_global_value_ns_conflict(prog, new_name, sym)?;
            check_global_value_capture_in_inner_scopes(prog, sym, new_name)?;
        }
        SymbolRef::State(mid, sid) => {
            let m = &prog.machines[mid.0 as usize];
            if m.state_by_name
                .get(new_name)
                .is_some_and(|&other| other != sid)
            {
                return Err(format!(
                    "state '{new_name}' already exists in {} '{}'",
                    machine_kind_str(m.kind),
                    m.name
                ));
            }
        }
        SymbolRef::Fun(fid) => {
            let f = &prog.funs[fid.0 as usize];
            if let Some(mid) = f.owner {
                let m = &prog.machines[mid.0 as usize];
                if m.fun_by_name
                    .get(new_name)
                    .is_some_and(|&other| other != fid)
                {
                    return Err(format!(
                        "method '{new_name}' already exists in {} '{}'",
                        machine_kind_str(m.kind),
                        m.name
                    ));
                }
                if prog.global_fun_by_name.contains_key(new_name)
                    || prog.pure_by_name.contains_key(new_name)
                {
                    return Err(format!(
                        "renaming method '{}' to '{new_name}' would shadow global function '{new_name}' inside '{}'",
                        f.name, m.name
                    ));
                }
            } else {
                check_global_fun_ns_conflict(prog, new_name, sym)?;
                for m in &prog.machines {
                    if m.fun_by_name.contains_key(new_name)
                        && m.funs
                            .iter()
                            .any(|&mfid| prog.funs[mfid.0 as usize].callees.contains(&fid))
                    {
                        return Err(format!(
                            "renaming global function '{}' to '{new_name}' would be shadowed by method '{new_name}' in '{}'",
                            f.name, m.name
                        ));
                    }
                }
            }
        }
        SymbolRef::Pure(id) if prog.pures[id.0 as usize].is_const => {
            check_constant_rename_conflict(prog, new_name, sym)?;
        }
        SymbolRef::Pure(_) => {
            check_global_fun_ns_conflict(prog, new_name, sym)?;
        }
        SymbolRef::Var(vid) => {
            let v = &prog.vars[vid.0 as usize];
            match v.role {
                VarRole::GlobalParam => {
                    check_global_value_ns_conflict(prog, new_name, sym)?;
                    check_global_value_capture_in_inner_scopes(prog, sym, new_name)?;
                }
                VarRole::TestParam => {
                    check_global_value_ns_conflict(prog, new_name, sym)?;
                    if let Some(test) = test_of_param(prog, vid)
                        && (test.params.iter())
                            .any(|&p| p != vid && prog.vars[p.0 as usize].name == new_name)
                    {
                        return Err(format!(
                            "test '{}' already has a parameter '{new_name}'",
                            test.name
                        ));
                    }
                    if let Some(test) = test_of_param(prog, vid)
                        && (test.defines.iter())
                            .any(|d| fun_declares_var_named(prog, d.fun, new_name, None))
                    {
                        return Err(format!(
                            "a definition in test '{}' already has a variable '{new_name}'",
                            test.name
                        ));
                    }
                }
                VarRole::Field => {
                    if let Some(mid) = v.owner_machine {
                        let m = &prog.machines[mid.0 as usize];
                        if m.var_by_name
                            .get(new_name)
                            .is_some_and(|&other| other != vid)
                        {
                            return Err(format!(
                                "field '{new_name}' already exists in {} '{}'",
                                machine_kind_str(m.kind),
                                m.name
                            ));
                        }
                        check_global_value_ns_conflict(prog, new_name, sym)?;
                        let mut funs = m.funs.clone();
                        for &fid in &m.funs {
                            collect_nested_funs(prog, fid, &mut funs);
                        }
                        for mfid in funs {
                            if fun_declares_var_named(prog, mfid, new_name, Some(vid)) {
                                return Err(format!(
                                    "renaming field '{}' to '{new_name}' would be captured by a local variable or parameter '{new_name}' in '{}'",
                                    v.name, m.name
                                ));
                            }
                        }
                    }
                }
                VarRole::Param | VarRole::Local => {
                    if let Some(fid) = find_owning_fun(prog, vid) {
                        if fun_declares_var_named(prog, fid, new_name, Some(vid)) {
                            return Err(format!(
                                "variable or parameter '{new_name}' is already declared in the same function scope"
                            ));
                        }
                        // Check the `receive` cases and definitions inside this function.
                        let mut nested = Vec::new();
                        collect_nested_funs(prog, fid, &mut nested);
                        for rfid in nested {
                            if fun_declares_var_named(prog, rfid, new_name, Some(vid)) {
                                return Err(format!(
                                    "renaming '{}' to '{new_name}' would be shadowed by a variable or parameter '{new_name}' in a nested receive handler or definition",
                                    v.name
                                ));
                            }
                        }
                        // Check the functions around it when `fid` is a `receive` case or a definition.
                        let mut cur = fid;
                        while matches!(
                            prog.funs[cur.0 as usize].role,
                            FunRole::ReceiveHandler | FunRole::Definition
                        ) {
                            let Some(parent_fid) = find_enclosing_fun(prog, cur) else {
                                break;
                            };
                            if fun_declares_var_named(prog, parent_fid, new_name, Some(vid)) {
                                return Err(format!(
                                    "renaming '{}' to '{new_name}' would shadow enclosing variable or parameter '{new_name}'",
                                    v.name
                                ));
                            }
                            cur = parent_fid;
                        }
                        if let Some(test) =
                            (prog.tests.iter()).find(|t| t.defines.iter().any(|d| d.fun == fid))
                            && (test.params.iter())
                                .any(|p| prog.vars[p.0 as usize].name == new_name)
                        {
                            return Err(format!(
                                "test '{}' already has a parameter '{new_name}'",
                                test.name
                            ));
                        }
                        // Check enclosing machine fields.
                        if let Some(mid) = prog.funs[cur.0 as usize].owner {
                            let m = &prog.machines[mid.0 as usize];
                            if m.var_by_name.contains_key(new_name) {
                                return Err(format!(
                                    "renaming '{}' to '{new_name}' would shadow field '{new_name}' of {} '{}'",
                                    v.name,
                                    machine_kind_str(m.kind),
                                    m.name
                                ));
                            }
                        }
                        // Check enclosing global value namespace.
                        check_global_value_ns_conflict(prog, new_name, sym)?;
                    } else if let Some(pid) = find_owning_pure(prog, vid) {
                        let p = &prog.pures[pid.0 as usize];
                        if p.params
                            .iter()
                            .any(|&pvid| pvid != vid && prog.vars[pvid.0 as usize].name == new_name)
                        {
                            return Err(format!(
                                "parameter '{new_name}' already exists in pure function '{}'",
                                p.name
                            ));
                        }
                        if let Some(body) = &p.body {
                            let mut qvars = Vec::new();
                            collect_expr_quant_binders(body, &mut qvars);
                            if qvars.iter().any(|&qvid| {
                                qvid != vid && prog.vars[qvid.0 as usize].name == new_name
                            }) {
                                return Err(format!(
                                    "renaming parameter '{}' to '{new_name}' conflicts with quantifier binder '{new_name}' in pure function '{}'",
                                    v.name, p.name
                                ));
                            }
                        }
                        check_global_value_ns_conflict(prog, new_name, sym)?;
                    }
                }
                VarRole::QuantBinder => {
                    check_global_value_ns_conflict(prog, new_name, sym)?;
                    check_quant_binder_rename_conflict(prog, vid, new_name)?;
                }
            }
        }
        SymbolRef::Module(id) => {
            if prog
                .module_by_name
                .get(new_name)
                .is_some_and(|&other| other != id)
            {
                return Err(format!("module '{new_name}' already exists"));
            }
        }
        SymbolRef::SpecGroup(_) => check_type_ns_conflict(prog, new_name, sym)?,
        SymbolRef::Const(_) => check_constant_rename_conflict(prog, new_name, sym)?,
        SymbolRef::Test(id) => {
            if prog
                .test_by_name
                .get(new_name)
                .is_some_and(|&other| other != id)
            {
                return Err(format!("test '{new_name}' already exists"));
            }
        }
        SymbolRef::Impl(id) => {
            if prog
                .impl_by_name
                .get(new_name)
                .is_some_and(|&other| other != id)
            {
                return Err(format!("implementation '{new_name}' already exists"));
            }
        }
        SymbolRef::Invariant(_) | SymbolRef::Reachable(_) | SymbolRef::Group(_) => {
            let v = &prog.verif;
            // A `reachable` of a test meets those of the same test and what is outside of tests.
            let test_of = |sym| match sym {
                SymbolRef::Reachable(id) => v.reachables[id.0 as usize].test,
                _ => None,
            };
            let meets = |other: Option<TestId>| match (test_of(sym), other) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            };
            let taken = (v
                .invariants
                .iter()
                .map(|i| (SymbolRef::Invariant(i.id), &i.name)))
            .chain(
                (v.reachables.iter())
                    .filter(|r| meets(r.test))
                    .map(|r| (SymbolRef::Reachable(r.id), &r.name)),
            )
            .chain((v.groups.iter()).map(|g| (SymbolRef::Group(g.id), &g.name)))
            .any(|(other, name)| other != sym && name == new_name)
                || (v.axioms.iter()).any(|a| a.name.as_deref() == Some(new_name));
            if taken {
                return Err(format!(
                    "an invariant, axiom, lemma, theorem or reachable '{new_name}' already exists"
                ));
            }
        }
    }

    Ok(())
}

fn check_constant_rename_conflict(
    prog: &Program,
    new_name: &str,
    sym: SymbolRef,
) -> Result<(), String> {
    check_global_value_ns_conflict(prog, new_name, sym)?;
    // The checked program has values in place of constants, so it does not say where a variable with
    // this name would hide the constant.
    if prog.vars.iter().any(|v| v.name == new_name) {
        return Err(format!("a variable is already called '{new_name}'"));
    }
    Ok(())
}

fn check_type_ns_conflict(prog: &Program, new_name: &str, ignore: SymbolRef) -> Result<(), String> {
    if let Some(&id) = prog.typedef_by_name.get(new_name)
        && ignore != SymbolRef::TypeDef(id)
    {
        return Err(format!("type '{new_name}' is already declared"));
    }
    if let Some(&id) = prog.foreign_type_by_name.get(new_name)
        && ignore != SymbolRef::ForeignType(id)
    {
        return Err(format!("foreign type '{new_name}' is already declared"));
    }
    if let Some(&id) = prog.enum_by_name.get(new_name)
        && ignore != SymbolRef::Enum(id)
    {
        return Err(format!("enum '{new_name}' is already declared"));
    }
    if let Some(&id) = prog.event_set_by_name.get(new_name)
        && ignore != SymbolRef::EventSet(id)
    {
        return Err(format!("eventset '{new_name}' is already declared"));
    }
    if let Some(&id) = prog.interface_by_name.get(new_name) {
        let is_own_implicit = matches!(
            ignore,
            SymbolRef::Machine(mid) if prog.machines[mid.0 as usize].implicit_interface == Some(id)
        );
        if ignore != SymbolRef::Interface(id) && !is_own_implicit {
            return Err(format!("interface '{new_name}' is already declared"));
        }
    }
    if let Some(&id) = prog.machine_by_name.get(new_name)
        && ignore != SymbolRef::Machine(id)
    {
        return Err(format!("machine '{new_name}' is already declared"));
    }
    if let Some(&id) = prog.spec_group_by_name.get(new_name)
        && ignore != SymbolRef::SpecGroup(id)
    {
        return Err(format!("spec group '{new_name}' is already declared"));
    }
    Ok(())
}

fn check_global_value_ns_conflict(
    prog: &Program,
    new_name: &str,
    ignore: SymbolRef,
) -> Result<(), String> {
    if let Some(&id) = prog.event_by_name.get(new_name)
        && ignore != SymbolRef::Event(id)
    {
        return Err(format!("event '{new_name}' is already declared"));
    }
    if let Some(&(eid, elem_id)) = prog.enum_elem_by_name.get(new_name)
        && ignore != SymbolRef::EnumElem(eid, elem_id)
    {
        return Err(format!("enum element '{new_name}' is already declared"));
    }
    if let Some(&vid) = prog.global_param_by_name.get(new_name)
        && ignore != SymbolRef::Var(vid)
    {
        return Err(format!("global param '{new_name}' is already declared"));
    }
    if let Some(&id) = prog.const_by_name.get(new_name)
        && ignore != SymbolRef::Const(id)
    {
        return Err(format!("constant '{new_name}' is already declared"));
    }
    if let Some(&id) = prog.open_const_by_name.get(new_name)
        && ignore != SymbolRef::Pure(id)
    {
        return Err(format!("constant '{new_name}' is already declared"));
    }
    Ok(())
}

fn check_global_fun_ns_conflict(
    prog: &Program,
    new_name: &str,
    ignore: SymbolRef,
) -> Result<(), String> {
    if let Some(&id) = prog.global_fun_by_name.get(new_name)
        && ignore != SymbolRef::Fun(id)
    {
        return Err(format!("global function '{new_name}' is already declared"));
    }
    if let Some(&id) = prog.pure_by_name.get(new_name)
        && ignore != SymbolRef::Pure(id)
    {
        return Err(format!("pure function '{new_name}' is already declared"));
    }
    Ok(())
}

fn find_owning_fun(prog: &Program, vid: VarId) -> Option<FunId> {
    prog.funs
        .iter()
        .find(|f| f.params.contains(&vid) || f.locals.contains(&vid) || f.ret_var == Some(vid))
        .map(|f| f.id)
}

fn find_owning_pure(prog: &Program, vid: VarId) -> Option<PureId> {
    prog.pures
        .iter()
        .find(|p| p.params.contains(&vid))
        .map(|p| p.id)
}

fn fun_declares_var_named(
    prog: &Program,
    fid: FunId,
    name: &str,
    exclude_vid: Option<VarId>,
) -> bool {
    // A `send all` has variables that the program does not see, and they have no place in it.
    let has_name = |vid: VarId| {
        let var = &prog.vars[vid.0 as usize];
        Some(vid) != exclude_vid && var.name == name && !var.span.is_dummy()
    };
    let f = &prog.funs[fid.0 as usize];
    let mut declared = f.params.iter().chain(&f.locals).chain(&f.ret_var);
    if declared.any(|&vid| has_name(vid)) {
        return true;
    }
    let mut qvars = Vec::new();
    for e in f.requires.iter().chain(f.ensures.iter()) {
        collect_expr_quant_binders(e, &mut qvars);
    }
    for s in &f.body {
        collect_stmt_quant_binders(s, &mut qvars);
    }
    qvars.into_iter().any(has_name)
}

fn collect_nested_funs(prog: &Program, fid: FunId, out: &mut Vec<FunId>) {
    fn walk_stmt(prog: &Program, stmt: &HirStmt, out: &mut Vec<FunId>) {
        match stmt {
            HirStmt::Receive { cases, .. } => {
                for c in cases {
                    if !out.contains(&c.handler) {
                        out.push(c.handler);
                        collect_nested_funs(prog, c.handler, out);
                    }
                }
            }
            HirStmt::Define(d) => out.push(d.fun),
            HirStmt::Block(stmts, _) => {
                for s in stmts {
                    walk_stmt(prog, s, out);
                }
            }
            HirStmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                walk_stmt(prog, then_branch, out);
                if let Some(eb) = else_branch {
                    walk_stmt(prog, eb, out);
                }
            }
            HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => {
                walk_stmt(prog, body, out);
            }
            _ => {}
        }
    }

    for s in &prog.funs[fid.0 as usize].body {
        walk_stmt(prog, s, out);
    }
}

fn find_enclosing_fun(prog: &Program, target: FunId) -> Option<FunId> {
    fn contains(stmt: &HirStmt, target: FunId) -> bool {
        match stmt {
            HirStmt::Define(d) => d.fun == target,
            HirStmt::Receive { cases, .. } => cases.iter().any(|c| c.handler == target),
            HirStmt::Block(stmts, _) => stmts.iter().any(|s| contains(s, target)),
            HirStmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                contains(then_branch, target)
                    || else_branch
                        .as_deref()
                        .is_some_and(|eb| contains(eb, target))
            }
            HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => contains(body, target),
            _ => false,
        }
    }

    prog.funs
        .iter()
        .find(|f| f.body.iter().any(|s| contains(s, target)))
        .map(|f| f.id)
}

fn collect_stmt_quant_binders(stmt: &HirStmt, out: &mut Vec<VarId>) {
    stmt.each_expr(&mut |e| collect_expr_quant_binders(e, out));
}

fn collect_expr_quant_binders(expr: &HirExpr, out: &mut Vec<VarId>) {
    match &expr.kind {
        HirExprKind::Quant { binders, .. } => out.extend_from_slice(binders),
        HirExprKind::NewSends { binder, .. } => out.push(*binder),
        HirExprKind::Query(q) => out.extend(q.vars()),
        _ => {}
    }
    for e in expr.children() {
        collect_expr_quant_binders(e, out);
    }
}

fn check_global_value_capture_in_inner_scopes(
    prog: &Program,
    sym: SymbolRef,
    new_name: &str,
) -> Result<(), String> {
    for f in &prog.funs {
        if !fun_references_sym(f, sym) {
            continue;
        }
        if fun_declares_var_named(prog, f.id, new_name, None) {
            return Err(format!(
                "renaming to '{new_name}' would be shadowed by local variable or parameter '{new_name}' in '{}'",
                f.name
            ));
        }
        if let Some(mid) = f.owner
            && prog.machines[mid.0 as usize]
                .var_by_name
                .contains_key(new_name)
        {
            return Err(format!(
                "renaming to '{new_name}' would be shadowed by field '{new_name}' in '{}'",
                prog.machines[mid.0 as usize].name
            ));
        }
    }
    for p in &prog.pures {
        if let Some(body) = &p.body
            && expr_references_sym(body, sym)
        {
            let mut qvars = Vec::new();
            collect_expr_quant_binders(body, &mut qvars);
            if p.params
                .iter()
                .chain(qvars.iter())
                .any(|&vid| prog.vars[vid.0 as usize].name == new_name)
            {
                return Err(format!(
                    "renaming to '{new_name}' would be shadowed by parameter or binder '{new_name}' in pure function '{}'",
                    p.name
                ));
            }
        }
    }
    for e in prog
        .verif
        .invariants
        .iter()
        .map(|i| &i.body)
        .chain(prog.verif.axioms.iter().map(|a| &a.body))
        .chain(prog.verif.inits.iter().map(|i| &i.body))
        .chain(prog.verif.reachables.iter().map(|r| &r.body))
    {
        if expr_references_sym(e, sym) {
            let mut qvars = Vec::new();
            collect_expr_quant_binders(e, &mut qvars);
            if qvars
                .iter()
                .any(|&vid| prog.vars[vid.0 as usize].name == new_name)
            {
                return Err(format!(
                    "renaming to '{new_name}' would be shadowed by quantifier binder '{new_name}'"
                ));
            }
        }
    }
    Ok(())
}

fn check_quant_binder_rename_conflict(
    prog: &Program,
    vid: VarId,
    new_name: &str,
) -> Result<(), String> {
    for f in &prog.funs {
        let mut qvars = Vec::new();
        for e in f.requires.iter().chain(f.ensures.iter()) {
            collect_expr_quant_binders(e, &mut qvars);
        }
        for s in &f.body {
            collect_stmt_quant_binders(s, &mut qvars);
        }
        if qvars.contains(&vid) {
            if fun_declares_var_named(prog, f.id, new_name, Some(vid)) {
                return Err(format!(
                    "renaming quantifier binder to '{new_name}' conflicts with variable '{new_name}' in '{}'",
                    f.name
                ));
            }
            if let Some(mid) = f.owner
                && prog.machines[mid.0 as usize]
                    .var_by_name
                    .contains_key(new_name)
            {
                return Err(format!(
                    "renaming quantifier binder to '{new_name}' shadows field '{new_name}' in '{}'",
                    prog.machines[mid.0 as usize].name
                ));
            }
        }
    }
    for p in &prog.pures {
        if let Some(body) = &p.body {
            let mut qvars = Vec::new();
            collect_expr_quant_binders(body, &mut qvars);
            if qvars.contains(&vid)
                && p.params
                    .iter()
                    .chain(qvars.iter())
                    .any(|&other| other != vid && prog.vars[other.0 as usize].name == new_name)
            {
                return Err(format!(
                    "renaming quantifier binder to '{new_name}' conflicts with parameter or binder in pure function '{}'",
                    p.name
                ));
            }
        }
    }
    for e in prog
        .verif
        .invariants
        .iter()
        .map(|i| &i.body)
        .chain(prog.verif.axioms.iter().map(|a| &a.body))
        .chain(prog.verif.inits.iter().map(|i| &i.body))
        .chain(prog.verif.reachables.iter().map(|r| &r.body))
    {
        let mut qvars = Vec::new();
        collect_expr_quant_binders(e, &mut qvars);
        if qvars.contains(&vid)
            && qvars
                .iter()
                .any(|&other| other != vid && prog.vars[other.0 as usize].name == new_name)
        {
            return Err(format!(
                "renaming quantifier binder to '{new_name}' conflicts with another binder '{new_name}'"
            ));
        }
    }
    Ok(())
}

fn verif_exprs_reference_sym(prog: &Program, sym: SymbolRef) -> bool {
    prog.verif
        .invariants
        .iter()
        .map(|i| &i.body)
        .chain(prog.verif.axioms.iter().map(|a| &a.body))
        .chain(prog.verif.inits.iter().map(|i| &i.body))
        .chain(prog.verif.reachables.iter().map(|r| &r.body))
        .any(|e| expr_references_sym(e, sym))
}

fn fun_references_sym(f: &p_sema::hir::HirFun, sym: SymbolRef) -> bool {
    f.requires
        .iter()
        .chain(f.ensures.iter())
        .any(|e| expr_references_sym(e, sym))
        || f.body.iter().any(|s| stmt_references_sym(s, sym))
}

fn stmt_references_sym(stmt: &HirStmt, sym: SymbolRef) -> bool {
    match stmt {
        HirStmt::Block(stmts, _) => stmts.iter().any(|s| stmt_references_sym(s, sym)),
        HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
            expr_references_sym(cond, sym)
                || msg.as_ref().is_some_and(|m| expr_references_sym(m, sym))
        }
        HirStmt::Print { msg, .. } => expr_references_sym(msg, sym),
        HirStmt::Return { value: Some(v), .. } => expr_references_sym(v, sym),
        HirStmt::Assign { lhs, rhs, .. } => {
            lvalue_references_sym(lhs, sym) || expr_references_sym(rhs, sym)
        }
        HirStmt::Insert {
            lhs, index, value, ..
        } => {
            lvalue_references_sym(lhs, sym)
                || expr_references_sym(index, sym)
                || expr_references_sym(value, sym)
        }
        HirStmt::Add { lhs, value, .. } => {
            lvalue_references_sym(lhs, sym) || expr_references_sym(value, sym)
        }
        HirStmt::Remove { lhs, key, .. } => {
            lvalue_references_sym(lhs, sym) || expr_references_sym(key, sym)
        }
        HirStmt::While {
            cond,
            invariants,
            done_with,
            decreasing,
            body,
            ..
        } => {
            expr_references_sym(cond, sym)
                || invariants
                    .iter()
                    .any(|inv| expr_references_sym(&inv.body, sym))
                || done_with
                    .as_ref()
                    .is_some_and(|e| expr_references_sym(e, sym))
                || decreasing
                    .as_ref()
                    .is_some_and(|e| expr_references_sym(e, sym))
                || stmt_references_sym(body, sym)
        }
        HirStmt::Foreach {
            item,
            collection,
            invariants,
            body,
            ..
        } => {
            sym == SymbolRef::Var(*item)
                || expr_references_sym(collection, sym)
                || invariants
                    .iter()
                    .any(|inv| expr_references_sym(&inv.body, sym))
                || stmt_references_sym(body, sym)
        }
        HirStmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            expr_references_sym(cond, sym)
                || stmt_references_sym(then_branch, sym)
                || else_branch
                    .as_deref()
                    .is_some_and(|eb| stmt_references_sym(eb, sym))
        }
        HirStmt::Ctor { args, .. } | HirStmt::FunCall { args, .. } | HirStmt::Goto { args, .. } => {
            args.iter().any(|a| expr_references_sym(a, sym))
        }
        HirStmt::Raise { event, args, .. } | HirStmt::Announce { event, args, .. } => {
            expr_references_sym(event, sym) || args.iter().any(|a| expr_references_sym(a, sym))
        }
        HirStmt::Send {
            target,
            event,
            args,
            ..
        } => {
            expr_references_sym(target, sym)
                || expr_references_sym(event, sym)
                || args.iter().any(|a| expr_references_sym(a, sym))
        }
        HirStmt::Receive { cases, .. } => cases
            .iter()
            .any(|c| matches!(sym, SymbolRef::Event(eid) if c.events.contains(&eid))),
        HirStmt::Return { value: None, .. }
        | HirStmt::Break(_)
        | HirStmt::Continue(_)
        | HirStmt::Empty(_)
        | HirStmt::Error(_) => false,
        HirStmt::Define(d) => d.captured.iter().any(|e| expr_references_sym(e, sym)),
    }
}

fn lvalue_references_sym(lv: &HirLValue, sym: SymbolRef) -> bool {
    match &lv.kind {
        HirLValueKind::Var(vid) => sym == SymbolRef::Var(*vid),
        HirLValueKind::Index(base, idx) => {
            lvalue_references_sym(base, sym) || expr_references_sym(idx, sym)
        }
        HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
            lvalue_references_sym(base, sym)
        }
        HirLValueKind::Error => false,
    }
}

fn expr_references_sym(expr: &HirExpr, sym: SymbolRef) -> bool {
    use p_sema::hir::IsTarget;
    let here = match &expr.kind {
        HirExprKind::Var(vid) => sym == SymbolRef::Var(*vid),
        HirExprKind::EventRef(eid) => sym == SymbolRef::Event(*eid),
        HirExprKind::EnumElem(eid, elid) => sym == SymbolRef::EnumElem(*eid, *elid),
        HirExprKind::SpecRef(mid) => sym == SymbolRef::Machine(*mid),
        HirExprKind::Is { target, .. } => match target {
            IsTarget::Event(eid) => sym == SymbolRef::Event(*eid),
            IsTarget::Machine(mid) => sym == SymbolRef::Machine(*mid),
            IsTarget::State(mid, sid) => sym == SymbolRef::State(*mid, *sid),
            IsTarget::Unresolved(_) => false,
        },
        _ => false,
    };
    here || (expr.children().into_iter()).any(|e| expr_references_sym(e, sym))
}

/// Validates that `ident` is a legal non-keyword P identifier.
pub fn is_valid_p_identifier(ident: &str) -> bool {
    let mut bytes = ident.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !matches!(first, b'a'..=b'z' | b'A'..=b'Z' | b'_') {
        return false;
    }
    if !bytes.all(|b| matches!(b, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_')) {
        return false;
    }
    TokenKind::keyword(ident).is_none()
}

fn is_renameable_symbol(prog: &Program, sym: SymbolRef) -> bool {
    if matches!(sym, SymbolRef::Event(eid) if eid == EVENT_NULL || eid == EVENT_HALT) {
        return false;
    }
    prog.index.definition_of(sym).is_some()
}

/// The project that declares the symbol, if it is another one.
fn project_of(snap: &AnalysisSnapshot, sym: SymbolRef) -> Option<&str> {
    let prog = snap.program.as_ref()?;
    let file = prog.index.definition_of(sym)?.file;
    if !prog.projects.is_of_other_project(file) {
        return None;
    }
    let path = &snap.source_map.get(file)?.name;
    let mut packages = snap.project.as_ref()?.packages.iter();
    packages.find_map(|p| p.shared_files.contains(path).then_some(p.name.as_str()))
}

fn canonical_symbol(prog: &Program, sym: SymbolRef) -> SymbolRef {
    match sym {
        SymbolRef::Interface(iid) => {
            if let Some(mid) = prog.interfaces[iid.0 as usize].implicit_machine {
                SymbolRef::Machine(mid)
            } else {
                sym
            }
        }
        _ => sym,
    }
}

fn symbol_group(prog: &Program, sym: SymbolRef) -> Vec<SymbolRef> {
    let canon = canonical_symbol(prog, sym);
    match canon {
        SymbolRef::Machine(mid) => {
            let mut out = vec![SymbolRef::Machine(mid)];
            if let Some(iid) = prog.machines[mid.0 as usize].implicit_interface {
                out.push(SymbolRef::Interface(iid));
            }
            out
        }
        other => vec![other],
    }
}

fn collect_symbol_spans(prog: &Program, sym: SymbolRef, include_decl: bool) -> Vec<Span> {
    let group = symbol_group(prog, sym);
    let mut spans = Vec::new();
    for s in group {
        if include_decl && let Some(def_sp) = prog.index.definition_of(s) {
            spans.push(def_sp);
        }
        spans.extend_from_slice(prog.index.references_of(s));
    }
    spans.sort_by_key(|sp| (sp.file.0, sp.start, sp.end));
    spans.dedup();
    spans
}

fn symbol_name(prog: &Program, sym: SymbolRef) -> Option<&str> {
    Some(match sym {
        SymbolRef::TypeDef(id) => prog.typedefs[id.0 as usize].name.as_str(),
        SymbolRef::ForeignType(id) => prog.foreign_types[id.0 as usize].name.as_str(),
        SymbolRef::Enum(id) => prog.enums[id.0 as usize].name.as_str(),
        SymbolRef::EnumElem(eid, elem) => prog.enums[eid.0 as usize].elements[elem.0 as usize]
            .name
            .as_str(),
        SymbolRef::Event(id) => prog.events[id.0 as usize].name.as_str(),
        SymbolRef::EventSet(id) => prog.event_sets[id.0 as usize].name.as_str(),
        SymbolRef::Interface(id) => prog.interfaces[id.0 as usize].name.as_str(),
        SymbolRef::Machine(id) => prog.machines[id.0 as usize].name.as_str(),
        SymbolRef::State(mid, sid) => prog.machines[mid.0 as usize].states[sid.0 as usize]
            .name
            .as_str(),
        SymbolRef::Fun(id) => prog.funs[id.0 as usize].name.as_str(),
        SymbolRef::Pure(id) => prog.pures[id.0 as usize].name.as_str(),
        SymbolRef::Var(id) => prog.vars[id.0 as usize].name.as_str(),
        SymbolRef::Module(id) => prog.modules[id.0 as usize].name.as_str(),
        SymbolRef::SpecGroup(id) => prog.spec_groups[id.0 as usize].name.as_str(),
        SymbolRef::Const(id) => prog.consts[id.0 as usize].name.as_str(),
        SymbolRef::Test(id) => prog.tests[id.0 as usize].name.as_str(),
        SymbolRef::Impl(id) => prog.impls[id.0 as usize].name.as_str(),
        SymbolRef::Invariant(id) => prog.verif.invariants[id.0 as usize].name.as_str(),
        SymbolRef::Reachable(id) => prog.verif.reachables[id.0 as usize].name.as_str(),
        SymbolRef::Group(id) => prog.verif.groups[id.0 as usize].name.as_str(),
    })
}

fn span_to_location(snap: &AnalysisSnapshot, span: Span) -> Option<Location> {
    let uri = snap.uri_for_file(span.file)?.to_string();
    let range = span_to_range(&snap.source_map, span)?;
    Some(Location { uri, range })
}

// ---- 6. Quick-Fixes (`textDocument/codeAction`) ----

pub fn code_actions(snap: &AnalysisSnapshot, uri: &str, range: Range) -> Vec<CodeAction> {
    let Some(fid) = snap.file_id_for_uri(uri) else {
        return Vec::new();
    };
    let Some(sf) = snap.source_map.get(fid) else {
        return Vec::new();
    };

    let mut actions = Vec::new();
    for diag in snap.diagnostics.iter().chain(snap.lints.iter()) {
        let Some(sp) = diag.primary_span() else {
            continue;
        };
        if sp.file != fid {
            continue;
        }
        let Some(diag_range) = span_to_range(&snap.source_map, sp) else {
            continue;
        };
        if !diag_range.overlaps(&range) {
            continue;
        }

        let lsp_diag = convert_diagnostic(snap, diag).map(|(_, d)| d);

        // (a) Typo quick-fix from diagnostic `help`/`message` or `p_syntax::did_you_mean`.
        if let Some((typo, suggestion)) = suggest_typo_for_diag(snap, diag) {
            actions.push(make_single_edit_action(
                format!("Replace '{typo}' with '{suggestion}'"),
                uri,
                diag_range,
                suggestion,
                true,
                lsp_diag.clone(),
            ));
        }

        // (b) `L0102`: scenario start cold state -> hot (or add accepting cold state).
        if diag.code == Some(codes::L_COLD_SCENARIO_START) {
            build_l0102_actions(sf, uri, sp, diag, lsp_diag.clone(), &mut actions);
        }

        // (c) `L0101`: unreachable dead state -> remove or comment out.
        if diag.code == Some(codes::L_DEAD_STATE) {
            build_l0101_actions(sf, uri, sp, diag, lsp_diag.clone(), &mut actions);
        }

        // (d) `L0103`: unreachable handler / post-terminator statement -> add observes or remove/comment.
        if diag.code == Some(codes::L_UNREACHABLE_HANDLER) {
            build_l0103_actions(sf, uri, sp, diag, lsp_diag, &mut actions);
        }
    }

    actions
}

fn suggest_typo_for_diag(snap: &AnalysisSnapshot, diag: &Diagnostic) -> Option<(String, String)> {
    let sp = diag.primary_span()?;
    let sf = snap.source_map.get(sp.file)?;
    let typo = sf.slice(sp).trim();
    if typo.is_empty() {
        return None;
    }

    // 1. Check explicit "did you mean 'X'?" in help or message.
    if let Some(help) = &diag.help
        && let Some(cand) = extract_did_you_mean(help)
    {
        return Some((typo.to_string(), cand.to_string()));
    }
    if let Some(cand) = extract_did_you_mean(&diag.message) {
        return Some((typo.to_string(), cand.to_string()));
    }

    // The help shows the full name of something in another project.
    let mut projects = snap.projects_used_in(sf).into_iter().map(|p| &p.name);
    let full_name = projects.find_map(|project| {
        let full_name = format!("{project}.{typo}");
        let help = format!("write `{full_name}`");
        (diag.help.as_ref() == Some(&help)).then_some(full_name)
    });
    if let Some(full_name) = full_name {
        return Some((typo.to_string(), full_name));
    }

    // 2. Compute suggestion via `p_syntax::did_you_mean` over scoped `Program` declarations.
    let prog = snap.program.as_ref()?;
    let code = diag.code?;
    let scope = find_enclosing_scope_at(sf, sp.start, prog);
    let candidates: Vec<&str> = match code {
        codes::E_UNDEF_EVENT => prog
            .events
            .iter()
            .filter(|e| !e.is_builtin)
            .map(|e| e.name.as_str())
            .collect(),
        codes::E_UNDEF_VAR => {
            let mut c: Vec<&str> = Vec::new();
            for local in &scope.locals {
                c.push(local.as_str());
            }
            if let Some(mid) = scope.machine {
                for &vid in &prog.machines[mid.0 as usize].vars {
                    c.push(prog.vars[vid.0 as usize].name.as_str());
                }
            }
            for &vid in &prog.global_params {
                c.push(prog.vars[vid.0 as usize].name.as_str());
            }
            for e in &prog.events {
                if !e.is_builtin {
                    c.push(e.name.as_str());
                }
            }
            c.extend(prog.enum_elem_by_name.keys().map(|name| name.as_str()));
            if scope.in_verif_top_decl {
                for m in &prog.machines {
                    c.push(m.name.as_str());
                }
            }
            c
        }
        codes::E_UNDEF_TYPE => {
            let mut c: Vec<&str> = vec![
                "int", "bool", "float", "string", "any", "data", "event", "machine", "seq", "set",
                "map", "option",
            ];
            c.extend(prog.typedefs.iter().map(|t| t.name.as_str()));
            c.extend(prog.foreign_types.iter().map(|t| t.name.as_str()));
            c.extend(prog.enums.iter().map(|e| e.name.as_str()));
            c.extend(prog.machines.iter().map(|m| m.name.as_str()));
            c.extend(prog.interfaces.iter().map(|i| i.name.as_str()));
            c.extend(prog.event_sets.iter().map(|e| e.name.as_str()));
            c
        }
        codes::E_UNDEF_FUN => {
            let mut c: Vec<&str> = prog.global_fun_by_name.keys().map(|k| k.as_str()).collect();
            c.extend(prog.pure_by_name.keys().map(|name| name.as_str()));
            if let Some(mid) = scope.machine {
                c.extend(
                    prog.machines[mid.0 as usize]
                        .fun_by_name
                        .keys()
                        .map(|k| k.as_str()),
                );
            }
            c
        }
        codes::E_UNDEF_STATE => {
            let mut c = Vec::new();
            if let Some(mid) = scope.machine {
                for st in &prog.machines[mid.0 as usize].states {
                    c.push(st.name.as_str());
                }
            } else if scope.in_verif_top_decl {
                for m in &prog.machines {
                    for st in &m.states {
                        c.push(st.name.as_str());
                    }
                }
            }
            c
        }
        codes::E_UNDEF_MACHINE => prog.machines.iter().map(|m| m.name.as_str()).collect(),
        codes::E_UNDEF_INTERFACE => prog.interfaces.iter().map(|i| i.name.as_str()).collect(),
        codes::E_UNDEF_MODULE => prog.modules.iter().map(|m| m.name.as_str()).collect(),
        _ => return None,
    };

    let cand = did_you_mean(typo, candidates)?;
    Some((typo.to_string(), cand.to_string()))
}

#[derive(Default)]
struct EnclosingScope {
    machine: Option<MachineId>,
    locals: Vec<String>,
    in_verif_top_decl: bool,
}

fn find_enclosing_scope_at(sf: &SourceFile, offset: u32, prog: &Program) -> EnclosingScope {
    let parsed = parse(sf.id, &sf.text);
    let mut scope = EnclosingScope::default();

    for decl in &parsed.file.decls {
        match decl {
            TopDecl::Machine(m) if span_contains(m.span, offset) => {
                let name = prog.full_name(&m.name);
                scope.machine = prog.machine_by_name.get(&name).copied();
                for f in &m.funs {
                    if span_contains(f.span, offset) {
                        collect_fun_decl_locals(f, offset, &mut scope.locals);
                        return scope;
                    }
                }
                for st in &m.states {
                    if span_contains(st.span, offset) {
                        for item in &st.items {
                            match item {
                                StateItem::Entry(HandlerRef::Anon(a), _)
                                | StateItem::Exit(HandlerRef::Anon(a), _)
                                | StateItem::OnDo {
                                    handler: HandlerRef::Anon(a),
                                    ..
                                }
                                | StateItem::OnGoto {
                                    handler: Some(HandlerRef::Anon(a)),
                                    ..
                                } if span_contains(a.span, offset) => {
                                    collect_anon_handler_locals(a, offset, &mut scope.locals);
                                    return scope;
                                }
                                StateItem::Action(action)
                                    if span_contains(action.handler.span, offset) =>
                                {
                                    collect_anon_handler_locals(
                                        &action.handler,
                                        offset,
                                        &mut scope.locals,
                                    );
                                    return scope;
                                }
                                _ => {}
                            }
                        }
                        return scope;
                    }
                }
                return scope;
            }
            TopDecl::Fun(f) if span_contains(f.span, offset) => {
                collect_fun_decl_locals(f, offset, &mut scope.locals);
                return scope;
            }
            TopDecl::Pure(p) if span_contains(p.span, offset) => {
                for param in &p.params {
                    scope.locals.push(param.name.as_str().to_string());
                }
                return scope;
            }
            TopDecl::Invariant(inv) | TopDecl::Reachable(inv)
                if span_contains(inv.span, offset) =>
            {
                scope.in_verif_top_decl = true;
                return scope;
            }
            TopDecl::Test(t) if span_contains(t.span, offset) => {
                let mut reachables = t.block.iter().flat_map(|b| &b.reachables);
                if reachables.any(|r| span_contains(r.span, offset)) {
                    scope.in_verif_top_decl = true;
                    scope.locals = t
                        .params
                        .iter()
                        .map(|p| p.name.as_str().to_string())
                        .collect();
                }
                return scope;
            }
            TopDecl::InvariantGroup(g) if span_contains(g.span, offset) => {
                scope.in_verif_top_decl = true;
                return scope;
            }
            TopDecl::Axiom(a) if span_contains(a.span, offset) => {
                scope.in_verif_top_decl = true;
                return scope;
            }
            TopDecl::InitCondition(ic) if span_contains(ic.span, offset) => {
                scope.in_verif_top_decl = true;
                return scope;
            }
            _ => {}
        }
    }

    scope
}

fn span_contains(sp: Span, offset: u32) -> bool {
    !sp.is_dummy() && sp.start <= offset && offset <= sp.end
}

fn collect_fun_decl_locals(f: &p_syntax::ast::FunDecl, offset: u32, out: &mut Vec<String>) {
    for p in &f.params {
        out.push(p.name.as_str().to_string());
    }
    if let Some(rp) = &f.ret_param {
        out.push(rp.name.as_str().to_string());
    }
    if let Some(body) = &f.body {
        collect_fun_body_locals(body, offset, out);
    }
}

fn collect_anon_handler_locals(a: &p_syntax::ast::AnonHandler, offset: u32, out: &mut Vec<String>) {
    if let Some(p) = &a.param {
        out.push(p.name.as_str().to_string());
    }
    collect_fun_body_locals(&a.body, offset, out);
}

fn collect_fun_body_locals(body: &FunBody, offset: u32, out: &mut Vec<String>) {
    for vd in &body.vars {
        for name in &vd.names {
            out.push(name.as_str().to_string());
        }
    }
    collect_block_locals(&body.stmts, offset, out);
}

/// A declaration in a block is visible after it, up to the end of the block.
fn collect_block_locals(stmts: &[Stmt], offset: u32, out: &mut Vec<String>) {
    for stmt in stmts {
        match stmt {
            Stmt::Var(vd) if vd.span.end <= offset => {
                out.extend(vd.names.iter().map(|n| n.as_str().to_string()));
            }
            _ => collect_stmt_nested_locals(stmt, offset, out),
        }
    }
}

fn collect_stmt_nested_locals(stmt: &Stmt, offset: u32, out: &mut Vec<String>) {
    if !span_contains(stmt.span(), offset) {
        return;
    }
    match stmt {
        Stmt::Block(stmts, _) => collect_block_locals(stmts, offset, out),
        Stmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            collect_stmt_nested_locals(then_branch, offset, out);
            if let Some(eb) = else_branch {
                collect_stmt_nested_locals(eb, offset, out);
            }
        }
        Stmt::IfVar {
            name,
            then_branch,
            else_branch,
            ..
        } => {
            if span_contains(then_branch.span(), offset) {
                out.push(name.as_str().to_string());
            }
            collect_stmt_nested_locals(then_branch, offset, out);
            if let Some(eb) = else_branch {
                collect_stmt_nested_locals(eb, offset, out);
            }
        }
        Stmt::While { body, .. } | Stmt::Foreach { body, .. } => {
            collect_stmt_nested_locals(body, offset, out);
        }
        Stmt::For { vars, body, .. } => {
            out.extend(vars.iter().map(|v| v.as_str().to_string()));
            collect_stmt_nested_locals(body, offset, out);
        }
        Stmt::Switch { cases, default, .. } => {
            for body in cases.iter().map(|c| &c.body).chain(default.as_deref()) {
                collect_stmt_nested_locals(body, offset, out);
            }
        }
        Stmt::Receive { cases, .. } => {
            for c in cases {
                if span_contains(c.span, offset) {
                    collect_anon_handler_locals(&c.handler, offset, out);
                }
            }
        }
        Stmt::Define(d) => {
            let names = d.params.iter().flatten().map(|p| p.name.as_str());
            out.extend(names.map(str::to_string));
        }
        _ => {}
    }
}

fn extract_did_you_mean(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    let idx = lower.find("did you mean '")?;
    let start = idx + "did you mean '".len();
    let rest = &text[start..];
    let end = rest.find('\'')?;
    let cand = &rest[..end];
    if cand.is_empty() { None } else { Some(cand) }
}

fn build_l0102_actions(
    sf: &SourceFile,
    uri: &str,
    sp: Span,
    diag: &Diagnostic,
    lsp_diag: Option<LspDiagnostic>,
    actions: &mut Vec<CodeAction>,
) {
    if diag.message.contains("start state") {
        // Locate the `cold` token in the state header preceding the state name span.
        let lexed = lex(sf.id, &sf.text);
        let cold_span = lexed
            .tokens
            .iter()
            .rev()
            .find(|t| t.span.end <= sp.start && t.kind == TokenKind::Cold)
            .map(|t| t.span);

        if let Some(cold_sp) = cold_span {
            let cold_range = Range {
                start: offset_to_position(sf, cold_sp.start),
                end: offset_to_position(sf, cold_sp.end),
            };
            actions.push(make_single_edit_action(
                "Change scenario start state temperature from `cold` to `hot`".to_string(),
                uri,
                cold_range,
                "hot".to_string(),
                true,
                lsp_diag,
            ));
        } else {
            // Fallback: insert `hot ` right before `state`.
            if let Some(state_tok) = lexed
                .tokens
                .iter()
                .rev()
                .find(|t| t.span.end <= sp.start && t.kind == TokenKind::State)
            {
                let pos = offset_to_position(sf, state_tok.span.start);
                actions.push(make_single_edit_action(
                    "Mark scenario start state as `hot`".to_string(),
                    uri,
                    Range {
                        start: pos,
                        end: pos,
                    },
                    "hot ".to_string(),
                    true,
                    lsp_diag,
                ));
            }
        }
    } else if diag.message.contains("no accepting cold state") {
        // Insert an accepting `cold state <fresh> {}` before the closing `}` of the scenario.
        let parsed = parse(sf.id, &sf.text);
        for decl in &parsed.file.decls {
            if let TopDecl::Machine(m) = decl
                && m.name.span == sp
                && m.span.end > m.span.start
            {
                let existing: BTreeSet<&str> = m.states.iter().map(|s| s.name.as_str()).collect();
                let mut state_name = "Done".to_string();
                if existing.contains(state_name.as_str()) {
                    let mut suffix = 1usize;
                    loop {
                        let cand = format!("Done{suffix}");
                        if !existing.contains(cand.as_str()) {
                            state_name = cand;
                            break;
                        }
                        suffix += 1;
                    }
                }
                let insert_off = m.span.end.saturating_sub(1);
                let pos = offset_to_position(sf, insert_off);
                actions.push(make_single_edit_action(
                    format!(
                        "Add accepting `cold state {state_name}` to scenario '{}'",
                        m.name.as_str()
                    ),
                    uri,
                    Range {
                        start: pos,
                        end: pos,
                    },
                    format!("\n    cold state {state_name} {{}}\n"),
                    true,
                    lsp_diag,
                ));
                break;
            }
        }
    }
}

fn build_l0101_actions(
    sf: &SourceFile,
    uri: &str,
    sp: Span,
    _diag: &Diagnostic,
    lsp_diag: Option<LspDiagnostic>,
    actions: &mut Vec<CodeAction>,
) {
    let parsed = parse(sf.id, &sf.text);
    let mut full_state_span = sp;
    let mut state_name = sf.slice(sp).to_string();

    for decl in &parsed.file.decls {
        if let TopDecl::Machine(m) = decl {
            for st in &m.states {
                if st.name.span == sp {
                    full_state_span = st.span;
                    state_name = st.name.as_str().to_string();
                }
            }
        }
    }

    let state_range = Range {
        start: offset_to_position(sf, full_state_span.start),
        end: offset_to_position(sf, full_state_span.end),
    };
    actions.push(make_single_edit_action(
        format!("Remove unreachable state '{state_name}'"),
        uri,
        state_range,
        String::new(),
        true,
        lsp_diag.clone(),
    ));

    let commented = comment_out_block(sf, full_state_span);
    actions.push(make_single_edit_action(
        format!("Comment out unreachable state '{state_name}'"),
        uri,
        state_range,
        commented,
        false,
        lsp_diag,
    ));
}

fn build_l0103_actions(
    sf: &SourceFile,
    uri: &str,
    sp: Span,
    diag: &Diagnostic,
    lsp_diag: Option<LspDiagnostic>,
    actions: &mut Vec<CodeAction>,
) {
    let parsed = parse(sf.id, &sf.text);
    let ev_name = extract_first_single_quoted(&diag.message);

    // Case 1: Monitor handler event missing from `observes` list.
    if diag.message.contains("is not in its observes set")
        && let Some(ev) = ev_name
    {
        for decl in &parsed.file.decls {
            if let TopDecl::Machine(m) = decl
                && m.span.start <= sp.start
                && sp.end <= m.span.end
            {
                let (insert_off, insert_text) = if let Some(last_obs) = m.observes.last() {
                    (last_obs.span().end, format!(", {ev}"))
                } else {
                    (m.name.span.end, format!(" observes {ev}"))
                };
                let pos = offset_to_position(sf, insert_off);
                actions.push(make_single_edit_action(
                    format!("Add '{ev}' to `observes` clause of '{}'", m.name.as_str()),
                    uri,
                    Range {
                        start: pos,
                        end: pos,
                    },
                    insert_text,
                    true,
                    lsp_diag.clone(),
                ));
                break;
            }
        }
    }

    // Case 2: Unreachable post-terminator statement.
    let target_range = Range {
        start: offset_to_position(sf, sp.start),
        end: offset_to_position(sf, sp.end),
    };
    if diag.message.contains("unreachable statement") {
        actions.push(make_single_edit_action(
            "Remove unreachable statement".to_string(),
            uri,
            target_range,
            String::new(),
            true,
            lsp_diag.clone(),
        ));
        actions.push(make_single_edit_action(
            "Comment out unreachable statement".to_string(),
            uri,
            target_range,
            comment_out_block(sf, sp),
            false,
            lsp_diag,
        ));
        return;
    }

    // Case 3: State-level handler (`on ... do`, `on ... goto`, `defer ...`, `ignore ...`).
    if let Some(events) = find_state_item_events_at(&parsed.file, sp) {
        if events.len() > 1 {
            if let Some(ev) = ev_name
                && let Some(rem_sp) = remove_event_from_list_span(sf.id, events, ev)
            {
                let rem_range = Range {
                    start: offset_to_position(sf, rem_sp.start),
                    end: offset_to_position(sf, rem_sp.end),
                };
                actions.push(make_single_edit_action(
                    format!("Remove unreachable event '{ev}' from handler"),
                    uri,
                    rem_range,
                    String::new(),
                    false,
                    lsp_diag,
                ));
            }
            return;
        }
        actions.push(make_single_edit_action(
            "Remove unreachable handler".to_string(),
            uri,
            target_range,
            String::new(),
            false,
            lsp_diag.clone(),
        ));
        actions.push(make_single_edit_action(
            "Comment out unreachable handler".to_string(),
            uri,
            target_range,
            comment_out_block(sf, sp),
            false,
            lsp_diag,
        ));
        return;
    }

    // Case 4: `receive { case ... }` case handler.
    if let Some((total_cases, recv_case)) = find_recv_case_at(&parsed.file, sp) {
        if recv_case.events.len() > 1 {
            if let Some(ev) = ev_name
                && let Some(rem_sp) = remove_event_from_list_span(sf.id, &recv_case.events, ev)
            {
                let rem_range = Range {
                    start: offset_to_position(sf, rem_sp.start),
                    end: offset_to_position(sf, rem_sp.end),
                };
                actions.push(make_single_edit_action(
                    format!("Remove unreachable event '{ev}' from receive case"),
                    uri,
                    rem_range,
                    String::new(),
                    false,
                    lsp_diag,
                ));
            }
            return;
        }
        // Only offer deleting/commenting a receive case if at least one other case remains
        // so we NEVER emit a syntactically invalid empty `receive { }`.
        if total_cases > 1 {
            actions.push(make_single_edit_action(
                "Remove unreachable receive case".to_string(),
                uri,
                target_range,
                String::new(),
                false,
                lsp_diag.clone(),
            ));
            actions.push(make_single_edit_action(
                "Comment out unreachable receive case".to_string(),
                uri,
                target_range,
                comment_out_block(sf, sp),
                false,
                lsp_diag,
            ));
        }
        return;
    }

    // Fallback if AST node was not matched directly.
    actions.push(make_single_edit_action(
        "Remove unreachable handler".to_string(),
        uri,
        target_range,
        String::new(),
        false,
        lsp_diag.clone(),
    ));
    actions.push(make_single_edit_action(
        "Comment out unreachable handler".to_string(),
        uri,
        target_range,
        comment_out_block(sf, sp),
        false,
        lsp_diag,
    ));
}

fn find_state_item_events_at(file: &ProgramFile, sp: Span) -> Option<&[EventRef]> {
    for decl in &file.decls {
        if let TopDecl::Machine(m) = decl
            && m.span.start <= sp.start
            && sp.end <= m.span.end
        {
            for st in &m.states {
                for item in &st.items {
                    match item {
                        StateItem::Defer(events, item_sp)
                        | StateItem::Ignore(events, item_sp)
                        | StateItem::OnDo {
                            events,
                            span: item_sp,
                            ..
                        }
                        | StateItem::OnGoto {
                            events,
                            span: item_sp,
                            ..
                        } if *item_sp == sp => {
                            return Some(events.as_slice());
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    None
}

fn find_recv_case_at(file: &ProgramFile, sp: Span) -> Option<(usize, &RecvCase)> {
    fn walk_body(body: &FunBody, sp: Span) -> Option<(usize, &RecvCase)> {
        for stmt in &body.stmts {
            if let Some(found) = walk_stmt(stmt, sp) {
                return Some(found);
            }
        }
        None
    }

    fn walk_stmt(stmt: &Stmt, sp: Span) -> Option<(usize, &RecvCase)> {
        match stmt {
            Stmt::Receive { cases, .. } => {
                for c in cases {
                    if c.span == sp {
                        return Some((cases.len(), c));
                    }
                    if let Some(found) = walk_body(&c.handler.body, sp) {
                        return Some(found);
                    }
                }
                None
            }
            Stmt::Block(stmts, _) => stmts.iter().find_map(|s| walk_stmt(s, sp)),
            Stmt::If {
                then_branch,
                else_branch,
                ..
            }
            | Stmt::IfVar {
                then_branch,
                else_branch,
                ..
            } => walk_stmt(then_branch, sp)
                .or_else(|| else_branch.as_deref().and_then(|eb| walk_stmt(eb, sp))),
            Stmt::While { body, .. } | Stmt::Foreach { body, .. } | Stmt::For { body, .. } => {
                walk_stmt(body, sp)
            }
            Stmt::Switch { cases, default, .. } => (cases.iter().map(|c| &c.body))
                .chain(default.as_deref())
                .find_map(|body| walk_stmt(body, sp)),
            _ => None,
        }
    }

    for decl in &file.decls {
        match decl {
            TopDecl::Fun(f) => {
                if let Some(body) = &f.body
                    && let Some(found) = walk_body(body, sp)
                {
                    return Some(found);
                }
            }
            TopDecl::Machine(m) => {
                for f in &m.funs {
                    if let Some(body) = &f.body
                        && let Some(found) = walk_body(body, sp)
                    {
                        return Some(found);
                    }
                }
                for st in &m.states {
                    for item in &st.items {
                        let anon = match item {
                            StateItem::Entry(HandlerRef::Anon(a), _)
                            | StateItem::Exit(HandlerRef::Anon(a), _)
                            | StateItem::OnDo {
                                handler: HandlerRef::Anon(a),
                                ..
                            }
                            | StateItem::OnGoto {
                                handler: Some(HandlerRef::Anon(a)),
                                ..
                            } => Some(a),
                            StateItem::Action(action) => Some(&action.handler),
                            _ => None,
                        };
                        if let Some(a) = anon
                            && let Some(found) = walk_body(&a.body, sp)
                        {
                            return Some(found);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn remove_event_from_list_span(fid: FileId, events: &[EventRef], ev_name: &str) -> Option<Span> {
    if events.len() < 2 {
        return None;
    }
    let idx = events.iter().position(|e| e.name() == ev_name)?;
    if idx + 1 < events.len() {
        Some(Span::new(
            fid,
            events[idx].span().start,
            events[idx + 1].span().start,
        ))
    } else {
        Some(Span::new(
            fid,
            events[idx - 1].span().end,
            events[idx].span().end,
        ))
    }
}

fn extract_first_single_quoted(msg: &str) -> Option<&str> {
    let start = msg.find('\'')? + 1;
    let rest = &msg[start..];
    let end = rest.find('\'')?;
    let val = &rest[..end];
    if val.is_empty() { None } else { Some(val) }
}

fn comment_out_block(sf: &SourceFile, sp: Span) -> String {
    let snippet = sf.slice(sp);
    let end = (sp.end as usize).min(sf.text.len());
    let rest = &sf.text[end..];
    let rest_of_line = match rest.find(['\r', '\n']) {
        Some(idx) => &rest[..idx],
        None => rest,
    };
    let has_trailing = !rest_of_line.trim().is_empty();

    if has_trailing {
        if !snippet.contains("*/") {
            return format!("/* {snippet} */");
        }
        let line_commented = snippet
            .lines()
            .map(|l| format!("// {l}"))
            .collect::<Vec<_>>()
            .join("\n");
        return format!("{line_commented}\n");
    }

    snippet
        .lines()
        .map(|l| format!("// {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn make_single_edit_action(
    title: String,
    uri: &str,
    range: Range,
    new_text: String,
    is_preferred: bool,
    diag: Option<LspDiagnostic>,
) -> CodeAction {
    let mut changes = BTreeMap::new();
    changes.insert(uri.to_string(), vec![TextEdit { range, new_text }]);
    CodeAction {
        title,
        kind: Some("quickfix".to_string()),
        diagnostics: diag.map(|d| vec![d]),
        is_preferred: if is_preferred { Some(true) } else { None },
        edit: Some(WorkspaceEdit { changes }),
    }
}

// ---- 7. Document Formatting (`textDocument/formatting`) ----

pub fn format_document(text: &str, tab_size: u32, projects: &[String]) -> Vec<TextEdit> {
    let projects: Vec<&str> = projects.iter().map(String::as_str).collect();
    let opts = FormatOptions {
        indent_width: (tab_size as usize).clamp(1, 16),
        ..FormatOptions::default()
    };
    match format_p_with_projects(text, &opts, &projects) {
        Ok(formatted) => vec![TextEdit {
            range: full_document_range(text),
            new_text: formatted,
        }],
        Err(_) => Vec::new(),
    }
}

// ---- 8. Document Symbols (`textDocument/documentSymbol`) ----

pub fn document_symbols(snap: &AnalysisSnapshot, uri: &str) -> Vec<DocumentSymbol> {
    let Some(fid) = snap.file_id_for_uri(uri) else {
        return Vec::new();
    };
    let Some(sf) = snap.source_map.get(fid) else {
        return Vec::new();
    };
    let parsed = parse(fid, &sf.text);
    let prog = snap.program.as_ref();

    let mut symbols = Vec::new();
    for decl in &parsed.file.decls {
        match decl {
            TopDecl::TypeDef(td) => {
                let kind = if td.ty.is_some() {
                    symbol_kind::STRUCT
                } else {
                    symbol_kind::TYPE_PARAMETER
                };
                let detail = prog.and_then(|p| {
                    p.typedef_by_name
                        .get(&td.name.name)
                        .map(|id| format_type(&p.typedefs[id.0 as usize].ty, p))
                });
                if let Some(sym) = make_doc_symbol(
                    sf,
                    td.name.as_str(),
                    detail,
                    kind,
                    td.span,
                    td.name.span,
                    None,
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::Enum(en) => {
                let children: Vec<DocumentSymbol> = en
                    .variants
                    .iter()
                    .filter_map(|v| {
                        make_doc_symbol(
                            sf,
                            v.name.as_str(),
                            v.value.map(|n| n.to_string()),
                            symbol_kind::ENUM_MEMBER,
                            v.span,
                            v.name.span,
                            None,
                        )
                    })
                    .collect();
                if let Some(sym) = make_doc_symbol(
                    sf,
                    en.name.as_str(),
                    Some("enum".to_string()),
                    symbol_kind::ENUM,
                    en.span,
                    en.name.span,
                    if children.is_empty() {
                        None
                    } else {
                        Some(children)
                    },
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::Event(ev) => {
                let detail = prog.and_then(|p| {
                    p.event_by_name.get(&ev.name.name).map(|id| {
                        let e = &p.events[id.0 as usize];
                        if e.payload == PType::Null {
                            "event".to_string()
                        } else {
                            format_type(&e.payload, p)
                        }
                    })
                });
                if let Some(sym) = make_doc_symbol(
                    sf,
                    ev.name.as_str(),
                    detail,
                    symbol_kind::EVENT,
                    ev.span,
                    ev.name.span,
                    None,
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::EventSet(es) => {
                if let Some(sym) = make_doc_symbol(
                    sf,
                    es.name.as_str(),
                    Some("eventset".to_string()),
                    symbol_kind::CONSTANT,
                    es.span,
                    es.name.span,
                    None,
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::Interface(iface) => {
                if let Some(sym) = make_doc_symbol(
                    sf,
                    iface.name.as_str(),
                    Some("interface".to_string()),
                    symbol_kind::INTERFACE,
                    iface.span,
                    iface.name.span,
                    None,
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::Machine(m) => {
                if let Some(sym) = build_machine_symbol(sf, m, prog) {
                    symbols.push(sym);
                }
            }
            TopDecl::Fun(f) => {
                let detail = prog.and_then(|p| {
                    p.global_fun_by_name
                        .get(&f.name.name)
                        .map(|&fid| format_fun_signature(p, fid))
                });
                if let Some(sym) = make_doc_symbol(
                    sf,
                    f.name.as_str(),
                    detail,
                    symbol_kind::FUNCTION,
                    f.span,
                    f.name.span,
                    None,
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::Pure(p) => {
                if let Some(sym) = make_doc_symbol(
                    sf,
                    p.name.as_str(),
                    Some("pure".to_string()),
                    symbol_kind::FUNCTION,
                    p.span,
                    p.name.span,
                    None,
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::NamedModule(m) => {
                if let Some(sym) = make_doc_symbol(
                    sf,
                    m.name.as_str(),
                    Some("module".to_string()),
                    symbol_kind::MODULE,
                    m.span,
                    m.name.span,
                    None,
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::SpecGroup(g) => {
                if let Some(sym) = make_doc_symbol(
                    sf,
                    g.name.as_str(),
                    Some("specs".to_string()),
                    symbol_kind::MODULE,
                    g.span,
                    g.name.span,
                    None,
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::Test(t) => {
                let reachables = t.block.iter().flat_map(|b| &b.reachables);
                let children: Vec<DocumentSymbol> = reachables
                    .filter_map(|r| {
                        make_doc_symbol(
                            sf,
                            r.name.as_str(),
                            Some("reachable".to_string()),
                            symbol_kind::PROPERTY,
                            r.span,
                            r.name.span,
                            None,
                        )
                    })
                    .collect();
                if let Some(sym) = make_doc_symbol(
                    sf,
                    t.name.as_str(),
                    Some("test".to_string()),
                    symbol_kind::MODULE,
                    t.span,
                    t.name.span,
                    (!children.is_empty()).then_some(children),
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::Implementation(imp) => {
                if let Some(sym) = make_doc_symbol(
                    sf,
                    imp.name.as_str(),
                    Some("implementation".to_string()),
                    symbol_kind::MODULE,
                    imp.span,
                    imp.name.span,
                    None,
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::Const(c) => {
                if let Some(sym) = make_doc_symbol(
                    sf,
                    c.name.as_str(),
                    Some("const".to_string()),
                    symbol_kind::CONSTANT,
                    c.span,
                    c.name.span,
                    None,
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::GlobalParam(gp) => {
                for name in &gp.names {
                    if let Some(sym) = make_doc_symbol(
                        sf,
                        name.as_str(),
                        Some("param".to_string()),
                        symbol_kind::VARIABLE,
                        gp.span,
                        name.span,
                        None,
                    ) {
                        symbols.push(sym);
                    }
                }
            }
            TopDecl::Invariant(inv) | TopDecl::Reachable(inv) => {
                let kind = match decl {
                    TopDecl::Reachable(_) => "reachable",
                    _ => "invariant",
                };
                if let Some(sym) = make_doc_symbol(
                    sf,
                    inv.name.as_str(),
                    Some(kind.to_string()),
                    symbol_kind::PROPERTY,
                    inv.span,
                    inv.name.span,
                    None,
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::InvariantGroup(g) => {
                let kind_lbl = match g.kind {
                    InvariantGroupKind::Lemma => "lemma",
                    InvariantGroupKind::Theorem => "theorem",
                };
                let children: Vec<DocumentSymbol> = g
                    .invariants
                    .iter()
                    .filter_map(|inv| {
                        make_doc_symbol(
                            sf,
                            inv.name.as_str(),
                            Some("invariant".to_string()),
                            symbol_kind::PROPERTY,
                            inv.span,
                            inv.name.span,
                            None,
                        )
                    })
                    .collect();
                if let Some(sym) = make_doc_symbol(
                    sf,
                    g.name.as_str(),
                    Some(kind_lbl.to_string()),
                    symbol_kind::NAMESPACE,
                    g.span,
                    g.name.span,
                    if children.is_empty() {
                        None
                    } else {
                        Some(children)
                    },
                ) {
                    symbols.push(sym);
                }
            }
            TopDecl::Axiom(_)
            | TopDecl::InitCondition(_)
            | TopDecl::ProofBlock(_)
            | TopDecl::Import(_)
            | TopDecl::Error(_) => {}
        }
    }
    symbols
}

fn build_machine_symbol(
    sf: &SourceFile,
    m: &MachineDecl,
    prog: Option<&Program>,
) -> Option<DocumentSymbol> {
    let hir_machine = prog.and_then(|p| {
        p.machine_by_name
            .get(&m.name.name)
            .map(|mid| &p.machines[mid.0 as usize])
    });

    let mut children = Vec::new();
    let params = m
        .params
        .iter()
        .map(|p| (std::slice::from_ref(&p.name), p.span));
    let vars = m.vars.iter().map(|vdecl| (&vdecl.names[..], vdecl.span));
    for (names, span) in params.chain(vars) {
        for vname in names {
            let detail = prog.and_then(|p| {
                hir_machine.and_then(|hm| {
                    hm.var_by_name
                        .get(&vname.name)
                        .map(|vid| format_type(&p.vars[vid.0 as usize].ty, p))
                })
            });
            if let Some(sym) = make_doc_symbol(
                sf,
                vname.as_str(),
                detail,
                symbol_kind::FIELD,
                span,
                vname.span,
                None,
            ) {
                children.push(sym);
            }
        }
    }
    for st in m.states.iter().filter(|st| !st.is_unnamed) {
        let start = if st.is_start { "start " } else { "" };
        let temp = match st.temperature {
            Temperature::Warm => "state",
            Temperature::Hot => "hot state",
            Temperature::Cold => "cold state",
        };
        let actions: Vec<DocumentSymbol> = (st.items.iter())
            .filter_map(|item| match item {
                StateItem::Action(action) => make_doc_symbol(
                    sf,
                    action.name.as_str(),
                    Some(
                        if action.is_fair {
                            "fair action"
                        } else {
                            "action"
                        }
                        .to_string(),
                    ),
                    symbol_kind::METHOD,
                    action.span,
                    action.name.span,
                    None,
                ),
                _ => None,
            })
            .collect();
        if let Some(sym) = make_doc_symbol(
            sf,
            st.name.as_str(),
            Some(format!("{start}{temp}")),
            symbol_kind::OBJECT,
            st.span,
            st.name.span,
            (!actions.is_empty()).then_some(actions),
        ) {
            children.push(sym);
        }
    }
    for f in &m.funs {
        let detail = prog.and_then(|p| {
            hir_machine.and_then(|hm| {
                hm.fun_by_name
                    .get(&f.name.name)
                    .map(|&fid| format_fun_signature(p, fid))
            })
        });
        if let Some(sym) = make_doc_symbol(
            sf,
            f.name.as_str(),
            detail,
            symbol_kind::METHOD,
            f.span,
            f.name.span,
            None,
        ) {
            children.push(sym);
        }
    }

    make_doc_symbol(
        sf,
        m.name.as_str(),
        Some(machine_kind_str(m.kind).to_string()),
        symbol_kind::CLASS,
        m.span,
        m.name.span,
        if children.is_empty() {
            None
        } else {
            Some(children)
        },
    )
}

fn make_doc_symbol(
    sf: &SourceFile,
    name: &str,
    detail: Option<String>,
    kind: u32,
    full_span: Span,
    name_span: Span,
    children: Option<Vec<DocumentSymbol>>,
) -> Option<DocumentSymbol> {
    if name.is_empty() || name_span.is_dummy() {
        return None;
    }
    let enclosing = if !full_span.is_dummy()
        && full_span.file == name_span.file
        && full_span.start <= name_span.start
        && name_span.end <= full_span.end
    {
        full_span
    } else {
        name_span
    };
    let range = Range {
        start: offset_to_position(sf, enclosing.start),
        end: offset_to_position(sf, enclosing.end),
    };
    let selection_range = Range {
        start: offset_to_position(sf, name_span.start),
        end: offset_to_position(sf, name_span.end),
    };
    Some(DocumentSymbol {
        name: name.to_string(),
        detail,
        kind,
        range,
        selection_range,
        children,
    })
}

/// What the hover text says about a constant or a `pure` function without a body.
const DEFINED_BY_TEST: &str = "a test or its driver defines it";

// ---- 9. Basic Completion (`textDocument/completion`) ----

const P_KEYWORDS: &[&str] = &[
    "action",
    "all",
    "announce",
    "any",
    "as",
    "assert",
    "assume",
    "axiom",
    "before",
    "bool",
    "break",
    "case",
    "check",
    "choose",
    "cold",
    "const",
    "continue",
    "cover",
    "creates",
    "data",
    "default",
    "defer",
    "define",
    "do",
    "else",
    "entry",
    "enum",
    "event",
    "eventset",
    "exists",
    "exit",
    "fair",
    "false",
    "float",
    "for",
    "forall",
    "foreach",
    "expect",
    "format",
    "fun",
    "ghost",
    "goto",
    "halt",
    "hot",
    "idle",
    "if",
    "ignore",
    "implementation",
    "import",
    "in",
    "init",
    "int",
    "interface",
    "invariant",
    "keys",
    "lemma",
    "machine",
    "main",
    "map",
    "module",
    "new",
    "none",
    "null",
    "observes",
    "on",
    "option",
    "param",
    "print",
    "proof",
    "prove",
    "pure",
    "raise",
    "reachable",
    "receive",
    "receives",
    "replace",
    "return",
    "scenario",
    "send",
    "sends",
    "sentBy",
    "seq",
    "set",
    "sizeof",
    "spec",
    "specs",
    "start",
    "state",
    "string",
    "switch",
    "system",
    "targets",
    "test",
    "theorem",
    "this",
    "true",
    "type",
    "values",
    "var",
    "violation",
    "when",
    "where",
    "while",
];

/// The tokens before `offset`, without the word that is being typed there.
fn tokens_before(sf: &SourceFile, offset: u32) -> Vec<Token> {
    let mut before: Vec<_> = (lex(sf.id, &sf.text).tokens.into_iter())
        .take_while(|t| t.span.end <= offset)
        .filter(|t| t.kind != TokenKind::Eof)
        .collect();
    if (before.last()).is_some_and(|t| t.kind == TokenKind::Ident && t.span.end == offset) {
        before.pop();
    }
    before
}

/// What fits after `common.`, after `import` and inside of `import common.{ }`.
fn names_of_projects(
    snap: &AnalysisSnapshot,
    sf: &SourceFile,
    offset: u32,
) -> Option<Vec<CompletionItem>> {
    let used = snap.projects_used_in(sf);
    let before = tokens_before(sf, offset);
    let text = |t: &Token| sf.text.get(t.span.start as usize..t.span.end as usize);
    let texts: Vec<&str> = before.iter().filter_map(text).collect();
    let project = match texts[..] {
        [.., "import"] if !used.is_empty() => {
            let items = used.iter().map(|p| project_item(&p.name));
            return Some(items.collect());
        }
        // In `x.common.`, `common` is a field.
        [.., ".", _, "."] => return None,
        [.., project, "."] => project,
        _ => {
            let open = texts.iter().rposition(|&t| t == "{" || t == "}")?;
            match texts[..=open] {
                [.., "import", project, ".", "{"] => project,
                _ => return None,
            }
        }
    };
    let package = used.into_iter().find(|p| p.name == project)?;
    let others: Vec<&str> = package.dependencies().collect();
    let mut items = Vec::new();
    for file in snap.source_map.files() {
        if !package.shared_files.contains(&file.name) {
            continue;
        }
        for decl in parse_with_projects(file.id, &file.text, &others).file.decls {
            items.extend(declared_items(&decl, project));
        }
    }
    items.sort_by(|a, b| (&a.label, a.kind).cmp(&(&b.label, b.kind)));
    items.dedup_by(|a, b| (&a.label, a.kind) == (&b.label, b.kind));
    Some(items)
}

fn project_item(name: &str) -> CompletionItem {
    CompletionItem {
        label: name.to_string(),
        kind: Some(completion_item_kind::MODULE),
        detail: Some("project".to_string()),
    }
}

/// What the users of `project` can name in this declaration.
fn declared_items(decl: &TopDecl, project: &str) -> Vec<CompletionItem> {
    use completion_item_kind as kinds;
    let item = |name: &Ident, kind: u32, what: &str| CompletionItem {
        label: name.as_str().to_string(),
        kind: Some(kind),
        detail: Some(format!("{what} of {project}")),
    };
    let one = |name: &Ident, kind: u32, what: &str| vec![item(name, kind, what)];
    match decl {
        TopDecl::TypeDef(d) => one(&d.name, kinds::STRUCT, "type"),
        TopDecl::Enum(d) => {
            let values = d.variants.iter().map(|v| {
                let what = format!("value of {}", d.name.as_str());
                item(&v.name, kinds::ENUM_MEMBER, &what)
            });
            let mut items = one(&d.name, kinds::ENUM, "enum");
            items.extend(values);
            items
        }
        TopDecl::Event(d) => one(&d.name, kinds::EVENT, "event"),
        TopDecl::EventSet(d) => one(&d.name, kinds::CONSTANT, "eventset"),
        TopDecl::Interface(d) => one(&d.name, kinds::INTERFACE, "interface"),
        TopDecl::Machine(d) => one(&d.name, kinds::CLASS, machine_kind_str(d.kind)),
        TopDecl::Fun(d) => one(&d.name, kinds::FUNCTION, "function"),
        TopDecl::Pure(d) => one(&d.name, kinds::FUNCTION, "pure function"),
        TopDecl::Const(d) => one(&d.name, kinds::CONSTANT, "constant"),
        TopDecl::NamedModule(d) => one(&d.name, kinds::MODULE, "module"),
        TopDecl::SpecGroup(d) => one(&d.name, kinds::MODULE, "specs"),
        TopDecl::Invariant(d) => one(&d.name, kinds::PROPERTY, "invariant"),
        TopDecl::InvariantGroup(d) => {
            let group = (&d.name, "lemma");
            let members = d.invariants.iter().map(|i| (&i.name, "invariant"));
            let names = std::iter::once(group).chain(members);
            names
                .map(|(name, what)| item(name, kinds::PROPERTY, what))
                .collect()
        }
        TopDecl::Axiom(d) => {
            let name = d.name.iter();
            name.map(|name| item(name, kinds::PROPERTY, "axiom"))
                .collect()
        }
        TopDecl::GlobalParam(d) => {
            let names = d.names.iter();
            names
                .map(|name| item(name, kinds::VARIABLE, "param"))
                .collect()
        }
        // Only the project itself uses these.
        TopDecl::Import(_)
        | TopDecl::Test(_)
        | TopDecl::Implementation(_)
        | TopDecl::Reachable(_)
        | TopDecl::ProofBlock(_)
        | TopDecl::InitCondition(_)
        | TopDecl::Error(_) => Vec::new(),
    }
}

/// The words that fit at `offset`, if it is inside the annotation of a machine:
/// `machine M [buffer = queue]`.
fn buffer_annotation_words(sf: &SourceFile, offset: u32) -> Option<Vec<&'static str>> {
    let before = tokens_before(sf, offset);
    let kinds: Vec<TokenKind> = before.iter().map(|t| t.kind).collect();
    use TokenKind::{Eq, Ident, LBrack, Machine};
    if kinds.ends_with(&[Machine, Ident, LBrack]) {
        Some(vec!["buffer"])
    } else if kinds.ends_with(&[Machine, Ident, LBrack, Ident, Eq]) {
        Some(BufferKind::ALL.iter().map(|kind| kind.name()).collect())
    } else {
        None
    }
}

/// The name `M` if an argument of `new M(...)`, `main M(...)` or `check M(...)` can start at
/// `offset`.
fn machine_with_arguments(sf: &SourceFile, offset: u32) -> Option<&str> {
    let before = tokens_before(sf, offset);
    use TokenKind::{
        Comma, Ident, LBrace, LBrack, LParen, Main, New, RBrace, RBrack, RParen, Semi,
    };
    let text = |span: Span| sf.text.get(span.start as usize..span.end as usize);
    if !matches!(before.last()?.kind, LParen | Comma) {
        return None;
    }
    let mut closed = 0usize;
    let open = before.iter().rposition(|t| match t.kind {
        RParen | RBrack | RBrace => {
            closed += 1;
            false
        }
        LParen | LBrack | LBrace if closed > 0 => {
            closed -= 1;
            false
        }
        LParen | LBrack | LBrace => true,
        _ => false,
    })?;
    let [before_name @ .., name, paren] = &before[..=open] else {
        return None;
    };
    if (name.kind, paren.kind) != (Ident, LParen) {
        return None;
    }
    // `check A(1), B(2), ...` or `specs G = A(1), B(2), ...`: any of the specs.
    let in_check = || {
        let mut depth = 0usize;
        let mut tokens = before_name.iter().rev();
        let start = tokens.find(|t| {
            match t.kind {
                RParen | RBrack | RBrace => depth += 1,
                LParen | LBrack | LBrace if depth > 0 => depth -= 1,
                Comma | Semi | LParen | LBrack | LBrace | New | Main => {
                    return depth == 0 && t.kind != Comma;
                }
                Ident => {
                    return depth == 0 && matches!(text(t.span), Some("check" | "specs"));
                }
                _ => {}
            }
            false
        });
        start.is_some_and(|t| t.kind == Ident)
    };
    let named = matches!(before_name.last()?.kind, New | Main) || in_check();
    named.then(|| text(name.span)).flatten()
}

pub fn completions(snap: &AnalysisSnapshot, uri: &str, pos: Position) -> Vec<CompletionItem> {
    let file = (snap.file_id_for_uri(uri)).and_then(|fid| snap.source_map.get(fid));
    if let Some(words) =
        file.and_then(|sf| buffer_annotation_words(sf, position_to_offset(sf, pos)))
    {
        let item = |word: &str| CompletionItem {
            label: word.to_string(),
            kind: Some(completion_item_kind::KEYWORD),
            detail: Some("message buffer".to_string()),
        };
        return words.into_iter().map(item).collect();
    }
    if let Some(sf) = file
        && let Some(names) = names_of_projects(snap, sf, position_to_offset(sf, pos))
    {
        return names;
    }

    let mut items: Vec<CompletionItem> = Vec::new();
    let mut seen: BTreeSet<(String, u32)> = BTreeSet::new();

    let projects = snap.program.as_ref().map(|prog| &prog.projects);
    let visible = |project: &str| {
        let used = projects.zip(file).map(|(p, sf)| p.visible_from(sf.id));
        used.into_iter().flatten().any(|p| p == project)
    };
    let mut push_item = |label: String, kind: u32, detail: Option<String>| {
        let (project, short) = split_project(&label);
        // Projects used by another project are not visible here.
        if label.is_empty() || project.is_some_and(|p| !visible(p)) {
            return;
        }
        let is_imported = projects
            .zip(file)
            .is_some_and(|(p, sf)| p.is_imported(sf.id, &label));
        let short = is_imported.then(|| short.to_string());
        for label in short.into_iter().chain([label]) {
            if seen.insert((label.clone(), kind)) {
                items.push(CompletionItem {
                    label,
                    kind: Some(kind),
                    detail: detail.clone(),
                });
            }
        }
    };

    if let Some(name) = file.and_then(|sf| machine_with_arguments(sf, position_to_offset(sf, pos)))
    {
        // There is no program after `new M(a = 1, `, which does not parse yet.
        for sf in snap.source_map.files() {
            for decl in parse(sf.id, &sf.text).file.decls {
                let TopDecl::Machine(m) = decl else { continue };
                for p in m.params.iter().filter(|_| m.name.as_str() == name) {
                    let ty = p.ty.span();
                    let ty = sf.text.get(ty.start as usize..ty.end as usize);
                    push_item(
                        format!("{} =", p.name.as_str()),
                        completion_item_kind::PROPERTY,
                        ty.map(|ty| format!("{name}: {ty}")),
                    );
                }
            }
        }
    }

    if let Some(prog) = snap.program.as_ref() {
        // Determine enclosing machine if cursor lies inside one in this file.
        let enclosing_machine: Option<MachineId> = snap
            .file_id_for_uri(uri)
            .and_then(|fid| snap.source_map.get(fid).map(|sf| (fid, sf)))
            .and_then(|(fid, sf)| {
                let offset = position_to_offset(sf, pos);
                find_enclosing_machine(sf, fid, offset, prog)
            });

        if let Some(mid) = enclosing_machine {
            let m = &prog.machines[mid.0 as usize];
            for &vid in &m.vars {
                let v = &prog.vars[vid.0 as usize];
                push_item(
                    v.name.to_string(),
                    completion_item_kind::FIELD,
                    Some(format_type(&v.ty, prog)),
                );
            }
            for st in m.states.iter().filter(|st| !st.is_unnamed()) {
                push_item(
                    st.name.to_string(),
                    completion_item_kind::CONSTANT,
                    Some(format!("state of {}", m.name)),
                );
            }
            for &fid in &m.funs {
                let f = &prog.funs[fid.0 as usize];
                if !f.is_anon {
                    push_item(
                        f.name.to_string(),
                        completion_item_kind::METHOD,
                        Some(format_fun_signature(prog, fid)),
                    );
                }
            }
        }

        // Global symbols across the entire project.
        for m in &prog.machines {
            push_item(
                m.name.to_string(),
                completion_item_kind::CLASS,
                Some(machine_kind_str(m.kind).to_string()),
            );
        }
        for ev in &prog.events {
            if !ev.is_builtin {
                let detail = if ev.payload == PType::Null {
                    "event".to_string()
                } else {
                    format!("event: {}", format_type(&ev.payload, prog))
                };
                push_item(
                    ev.name.to_string(),
                    completion_item_kind::EVENT,
                    Some(detail),
                );
            }
        }
        for es in &prog.event_sets {
            push_item(
                es.name.to_string(),
                completion_item_kind::CONSTANT,
                Some("eventset".to_string()),
            );
        }
        for iface in &prog.interfaces {
            if iface.implicit_machine.is_none() {
                push_item(
                    iface.name.to_string(),
                    completion_item_kind::INTERFACE,
                    Some("interface".to_string()),
                );
            }
        }
        for en in &prog.enums {
            push_item(
                en.name.to_string(),
                completion_item_kind::ENUM,
                Some("enum".to_string()),
            );
            let project = split_project(&en.name).0;
            for el in &en.elements {
                let name = match project {
                    Some(project) => format!("{project}.{}", el.name),
                    None => el.name.to_string(),
                };
                push_item(
                    name,
                    completion_item_kind::ENUM_MEMBER,
                    Some(format!("{}::{}", en.name, el.name)),
                );
            }
        }
        for td in &prog.typedefs {
            push_item(
                td.name.to_string(),
                completion_item_kind::STRUCT,
                Some(format_type(&td.ty, prog)),
            );
        }
        for ft in &prog.foreign_types {
            push_item(
                ft.name.to_string(),
                completion_item_kind::STRUCT,
                Some("foreign type".to_string()),
            );
        }
        for &fid in prog.global_fun_by_name.values() {
            let f = &prog.funs[fid.0 as usize];
            push_item(
                f.name.to_string(),
                completion_item_kind::FUNCTION,
                Some(format_fun_signature(prog, fid)),
            );
        }
        for p in &prog.pures {
            let ty = format_type(&p.ret, prog);
            let (kind, detail) = match p.is_const {
                true => (completion_item_kind::CONSTANT, ty),
                false => (completion_item_kind::FUNCTION, format!("pure -> {ty}")),
            };
            push_item(p.name.to_string(), kind, Some(detail));
        }
        for group in &prog.spec_groups {
            push_item(
                group.name.to_string(),
                completion_item_kind::MODULE,
                Some("specs".to_string()),
            );
        }
        for c in &prog.consts {
            push_item(
                c.name.to_string(),
                completion_item_kind::CONSTANT,
                Some(format_type(&c.ty, prog)),
            );
        }
        for m in &prog.modules {
            push_item(
                m.name.to_string(),
                completion_item_kind::MODULE,
                Some("module".to_string()),
            );
        }
        for &vid in &prog.global_params {
            let v = &prog.vars[vid.0 as usize];
            push_item(
                v.name.to_string(),
                completion_item_kind::VARIABLE,
                Some(format_type(&v.ty, prog)),
            );
        }
    }

    for project in file.iter().flat_map(|sf| snap.projects_used_in(sf)) {
        push_item(
            project.name.clone(),
            completion_item_kind::MODULE,
            Some("project".to_string()),
        );
    }
    for &kw in P_KEYWORDS {
        push_item(
            kw.to_string(),
            completion_item_kind::KEYWORD,
            Some("keyword".to_string()),
        );
    }

    // Keep deterministic ordering by label then kind.
    items.sort_by(|a, b| a.label.cmp(&b.label).then(a.kind.cmp(&b.kind)));
    items
}

fn find_enclosing_machine(
    sf: &SourceFile,
    fid: FileId,
    offset: u32,
    prog: &Program,
) -> Option<MachineId> {
    let parsed = parse(fid, &sf.text);
    for decl in &parsed.file.decls {
        if let TopDecl::Machine(m) = decl
            && m.span.start <= offset
            && offset <= m.span.end
        {
            return prog.machine_by_name.get(&prog.full_name(&m.name)).copied();
        }
    }
    None
}
