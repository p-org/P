//! LSP 3.17 language intelligence powered strictly by read-only `p-sema::SemanticIndex`,
//! `p-sema::Program`, `p-lint`, and `p-syntax::fmt`.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, LabelStyle, Severity, codes};
use p_sema::hir::{EVENT_HALT, EVENT_NULL, FunId, MachineId, Program, VarRole};
use p_sema::ty::{PType, format_type};
use p_sema::{InvariantGroupKind, MachineKind, SymbolRef, Temperature};
use p_span::{FileId, SourceFile, Span};
use p_syntax::ast::{MachineDecl, TopDecl};
use p_syntax::{FormatOptions, TokenKind, did_you_mean, format_p, lex, parse};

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
            if m.is_monitor() && !m.observes.is_empty() {
                let evs = format_event_list(prog, m.observes.iter().copied());
                header.push_str(&format!(" observes {evs}"));
            }
            let mut extra = Vec::new();
            if m.payload != PType::Null && !m.payload.is_error() {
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
            if !m.states.is_empty() {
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
            let detail = format!("in {} `{}`", machine_kind_str(m.kind), m.name);
            format_md_block(&header, &[detail])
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
            let params: Vec<String> = p
                .params
                .iter()
                .map(|vid| {
                    let v = &prog.vars[vid.0 as usize];
                    format!("{}: {}", v.name, format_type(&v.ty, prog))
                })
                .collect();
            let header = format!(
                "pure {}({}): {}",
                p.name,
                params.join(", "),
                format_type(&p.ret, prog)
            );
            format_md_block(&header, &["pure verification function".to_string()])
        }
        SymbolRef::Var(vid) => {
            let v = &prog.vars[vid.0 as usize];
            let ghost = if v.is_ghost { "ghost " } else { "" };
            let header = format!("{ghost}var {}: {}", v.name, format_type(&v.ty, prog));
            let role_desc = match v.role {
                VarRole::Field => match v.owner_machine {
                    Some(mid) => {
                        let m = &prog.machines[mid.0 as usize];
                        format!("field of {} `{}`", machine_kind_str(m.kind), m.name)
                    }
                    None => "machine field".to_string(),
                },
                VarRole::Param => "parameter".to_string(),
                VarRole::Local => "local variable".to_string(),
                VarRole::GlobalParam => "global parameter".to_string(),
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
        SymbolRef::Test(tid) => {
            let t = &prog.tests[tid.0 as usize];
            let main_str = t
                .main
                .map(|mid| format!(" [main={}]", prog.machines[mid.0 as usize].name))
                .unwrap_or_default();
            format_md_block(&format!("test {}{main_str}", t.name), &[])
        }
        SymbolRef::Impl(iid) => {
            let imp = &prog.impls[iid.0 as usize];
            let main_str = imp
                .main
                .map(|mid| format!(" [main={}]", prog.machines[mid.0 as usize].name))
                .unwrap_or_default();
            format_md_block(&format!("implementation {}{main_str}", imp.name), &[])
        }
        SymbolRef::Invariant(inv_id) => {
            let inv = &prog.verif.invariants[inv_id.0 as usize];
            let mut extra = Vec::new();
            if let Some(gid) = inv.group {
                let g = &prog.verif.groups[gid.0 as usize];
                let gk = match g.kind {
                    InvariantGroupKind::Lemma => "Lemma",
                    InvariantGroupKind::Theorem => "Theorem",
                };
                extra.push(format!("in {gk} `{}`", g.name));
            }
            format_md_block(&format!("invariant {}", inv.name), &extra)
        }
        SymbolRef::Group(gid) => {
            let g = &prog.verif.groups[gid.0 as usize];
            let gk = match g.kind {
                InvariantGroupKind::Lemma => "Lemma",
                InvariantGroupKind::Theorem => "Theorem",
            };
            format_md_block(&format!("{gk} {}", g.name), &[])
        }
    }
}

fn format_fun_signature(prog: &Program, fid: FunId) -> String {
    let f = &prog.funs[fid.0 as usize];
    let foreign = if f.is_foreign { "foreign " } else { "" };
    let params: Vec<String> = f
        .params
        .iter()
        .map(|vid| {
            let v = &prog.vars[vid.0 as usize];
            format!("{}: {}", v.name, format_type(&v.ty, prog))
        })
        .collect();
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
        params.join(", ")
    )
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
    if !is_renameable_symbol(prog, canon) {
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

    let old_name = symbol_name(prog, canon);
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
        SymbolRef::Test(id) => prog.tests[id.0 as usize].name.as_str(),
        SymbolRef::Impl(id) => prog.impls[id.0 as usize].name.as_str(),
        SymbolRef::Invariant(id) => prog.verif.invariants[id.0 as usize].name.as_str(),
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

    // 2. Compute suggestion via `p_syntax::did_you_mean` over `Program` declarations.
    let prog = snap.program.as_ref()?;
    let code = diag.code?;
    let candidates: Vec<&str> = match code {
        codes::E_UNDEF_EVENT => prog
            .events
            .iter()
            .filter(|e| !e.is_builtin)
            .map(|e| e.name.as_str())
            .collect(),
        codes::E_UNDEF_VAR => {
            let mut c: Vec<&str> = Vec::new();
            for v in &prog.vars {
                c.push(v.name.as_str());
            }
            for e in &prog.events {
                if !e.is_builtin {
                    c.push(e.name.as_str());
                }
            }
            for en in &prog.enums {
                for el in &en.elements {
                    c.push(el.name.as_str());
                }
            }
            for m in &prog.machines {
                c.push(m.name.as_str());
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
            let mut c: Vec<&str> = prog
                .funs
                .iter()
                .filter(|f| !f.is_anon && !f.name.is_empty())
                .map(|f| f.name.as_str())
                .collect();
            c.extend(prog.pures.iter().map(|p| p.name.as_str()));
            c
        }
        codes::E_UNDEF_STATE => {
            let mut c = Vec::new();
            for m in &prog.machines {
                for st in &m.states {
                    c.push(st.name.as_str());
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
        // Insert an accepting `cold state Done {}` before the closing `}` of the scenario.
        let parsed = parse(sf.id, &sf.text);
        for decl in &parsed.file.decls {
            if let TopDecl::Machine(m) = decl
                && m.name.span == sp
                && m.span.end > m.span.start
            {
                let insert_off = m.span.end.saturating_sub(1);
                let pos = offset_to_position(sf, insert_off);
                actions.push(make_single_edit_action(
                    format!(
                        "Add accepting `cold state` to scenario '{}'",
                        m.name.as_str()
                    ),
                    uri,
                    Range {
                        start: pos,
                        end: pos,
                    },
                    "\n    cold state Done {}\n".to_string(),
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

    let commented = comment_out_block(sf.slice(full_state_span));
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
    // Case 1: Monitor handler event missing from `observes` list.
    if diag.message.contains("is not in its observes set")
        && let Some(ev_name) = extract_first_single_quoted(&diag.message)
    {
        let parsed = parse(sf.id, &sf.text);
        for decl in &parsed.file.decls {
            if let TopDecl::Machine(m) = decl
                && m.span.start <= sp.start
                && sp.end <= m.span.end
            {
                let (insert_off, insert_text) = if let Some(last_obs) = m.observes.last() {
                    (last_obs.span().end, format!(", {ev_name}"))
                } else {
                    (m.name.span.end, format!(" observes {ev_name}"))
                };
                let pos = offset_to_position(sf, insert_off);
                actions.push(make_single_edit_action(
                    format!(
                        "Add '{ev_name}' to `observes` clause of '{}'",
                        m.name.as_str()
                    ),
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

    // Case 2: Remove or comment out the unreachable handler / dead statement.
    let target_range = Range {
        start: offset_to_position(sf, sp.start),
        end: offset_to_position(sf, sp.end),
    };
    let is_stmt = diag.message.contains("unreachable statement");
    let remove_title = if is_stmt {
        "Remove unreachable statement".to_string()
    } else {
        "Remove unreachable handler".to_string()
    };
    let comment_title = if is_stmt {
        "Comment out unreachable statement".to_string()
    } else {
        "Comment out unreachable handler".to_string()
    };

    actions.push(make_single_edit_action(
        remove_title,
        uri,
        target_range,
        String::new(),
        is_stmt,
        lsp_diag.clone(),
    ));
    actions.push(make_single_edit_action(
        comment_title,
        uri,
        target_range,
        comment_out_block(sf.slice(sp)),
        false,
        lsp_diag,
    ));
}

fn extract_first_single_quoted(msg: &str) -> Option<&str> {
    let start = msg.find('\'')? + 1;
    let rest = &msg[start..];
    let end = rest.find('\'')?;
    let val = &rest[..end];
    if val.is_empty() { None } else { Some(val) }
}

fn comment_out_block(snippet: &str) -> String {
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

pub fn format_document(text: &str, tab_size: u32) -> Vec<TextEdit> {
    let opts = FormatOptions {
        indent_width: (tab_size as usize).clamp(1, 16),
        ..FormatOptions::default()
    };
    match format_p(text, &opts) {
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
            TopDecl::Test(t) => {
                if let Some(sym) = make_doc_symbol(
                    sf,
                    t.name.as_str(),
                    Some("test".to_string()),
                    symbol_kind::MODULE,
                    t.span,
                    t.name.span,
                    None,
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
            TopDecl::Invariant(inv) => {
                if let Some(sym) = make_doc_symbol(
                    sf,
                    inv.name.as_str(),
                    Some("invariant".to_string()),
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
                    InvariantGroupKind::Lemma => "Lemma",
                    InvariantGroupKind::Theorem => "Theorem",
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
    for vdecl in &m.vars {
        for vname in &vdecl.names {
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
                vdecl.span,
                vname.span,
                None,
            ) {
                children.push(sym);
            }
        }
    }
    for st in &m.states {
        let start = if st.is_start { "start " } else { "" };
        let temp = match st.temperature {
            Temperature::Warm => "state",
            Temperature::Hot => "hot state",
            Temperature::Cold => "cold state",
        };
        if let Some(sym) = make_doc_symbol(
            sf,
            st.name.as_str(),
            Some(format!("{start}{temp}")),
            symbol_kind::OBJECT,
            st.span,
            st.name.span,
            None,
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

// ---- 9. Basic Completion (`textDocument/completion`) ----

const P_KEYWORDS: &[&str] = &[
    "announce",
    "any",
    "as",
    "assert",
    "assume",
    "bool",
    "break",
    "case",
    "choose",
    "cold",
    "continue",
    "creates",
    "data",
    "default",
    "defer",
    "do",
    "else",
    "entry",
    "enum",
    "event",
    "eventset",
    "exists",
    "exit",
    "false",
    "float",
    "forall",
    "foreach",
    "format",
    "fun",
    "ghost",
    "goto",
    "halt",
    "hot",
    "if",
    "ignore",
    "implementation",
    "in",
    "int",
    "interface",
    "invariant",
    "keys",
    "machine",
    "map",
    "module",
    "new",
    "null",
    "observes",
    "on",
    "option",
    "param",
    "print",
    "pure",
    "raise",
    "receive",
    "receives",
    "return",
    "scenario",
    "send",
    "sends",
    "seq",
    "set",
    "sizeof",
    "spec",
    "start",
    "state",
    "string",
    "test",
    "this",
    "true",
    "type",
    "values",
    "var",
    "while",
];

pub fn completions(snap: &AnalysisSnapshot, uri: &str, pos: Position) -> Vec<CompletionItem> {
    let mut items: Vec<CompletionItem> = Vec::new();
    let mut seen: BTreeSet<(String, u32)> = BTreeSet::new();

    let mut push_item = |label: String, kind: u32, detail: Option<String>| {
        if !label.is_empty() && seen.insert((label.clone(), kind)) {
            items.push(CompletionItem {
                label,
                kind: Some(kind),
                detail,
            });
        }
    };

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
            for st in &m.states {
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
            for el in &en.elements {
                push_item(
                    el.name.to_string(),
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
            push_item(
                p.name.to_string(),
                completion_item_kind::FUNCTION,
                Some(format!("pure -> {}", format_type(&p.ret, prog))),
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
            return prog.machine_by_name.get(&m.name.name).copied();
        }
    }
    None
}
