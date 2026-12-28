//! Pure Mermaid `sequenceDiagram` renderer over canonical [`ExecutionTrace`].

use std::collections::BTreeMap;
use std::fmt::Write;

use p_checker::ExecutionTrace;

/// Renders an [`ExecutionTrace`] as a valid Mermaid `sequenceDiagram`.
pub fn render_mermaid_sequence(trace: &ExecutionTrace) -> String {
    let mut participants: Vec<String> = Vec::new();
    let mut alias_map: BTreeMap<String, String> = BTreeMap::new();

    let mut register = |name: &str| -> String {
        if let Some(a) = alias_map.get(name) {
            return a.clone();
        }
        let alias = format!("M{}", participants.len());
        participants.push(name.to_string());
        alias_map.insert(name.to_string(), alias.clone());
        alias
    };

    // First pass: register all participants in deterministic order of appearance.
    for step in &trace.steps {
        if !step.machine.is_empty() {
            let _ = register(&step.machine);
        }
        if let Some(target) = &step.target
            && !target.is_empty()
        {
            let _ = register(target);
        }
    }

    let mut out = String::new();
    let _ = writeln!(out, "sequenceDiagram");
    for (idx, label) in participants.iter().enumerate() {
        let _ = writeln!(out, "    participant M{idx} as {}", sanitize_label(label));
    }

    for step in &trace.steps {
        let src = alias_map
            .get(&step.machine)
            .cloned()
            .unwrap_or_else(|| "M0".to_string());
        match step.kind.as_str() {
            "create" | "create_monitor" => {
                let tag = if step.kind == "create_monitor" {
                    "monitor created"
                } else {
                    "created"
                };
                let _ = writeln!(out, "    Note over {src}: {tag}");
            }
            "state_entry" | "goto" => {
                if let Some(st) = &step.state {
                    let _ = writeln!(out, "    Note over {src}: {}", sanitize_label(st));
                }
            }
            "send" => {
                let dst = step
                    .target
                    .as_ref()
                    .and_then(|t| alias_map.get(t))
                    .cloned()
                    .unwrap_or_else(|| src.clone());
                let ev = step.event.as_deref().unwrap_or("event");
                let label = match &step.payload {
                    Some(p) => format!("{}({})", sanitize_label(ev), sanitize_payload(p)),
                    None => sanitize_label(ev),
                };
                let _ = writeln!(out, "    {src}->>{dst}: {label}");
            }
            "announce" => {
                let ev = step.event.as_deref().unwrap_or("event");
                let label = match &step.payload {
                    Some(p) => {
                        format!("announce {}({})", sanitize_label(ev), sanitize_payload(p))
                    }
                    None => format!("announce {}", sanitize_label(ev)),
                };
                let _ = writeln!(out, "    {src}-->>{src}: {label}");
            }
            "monitor_transition" => {
                let ev = step.event.as_deref().unwrap_or("event");
                let st = step.state.as_deref().unwrap_or("?");
                let _ = writeln!(
                    out,
                    "    Note over {src}: {} -> {}",
                    sanitize_label(ev),
                    sanitize_label(st)
                );
            }
            "raise" => {
                let ev = step.event.as_deref().unwrap_or("event");
                let _ = writeln!(out, "    {src}->>{src}: raise {}", sanitize_label(ev));
            }
            "choose" => {
                let chosen = step.payload.as_deref().unwrap_or("?");
                let _ = writeln!(
                    out,
                    "    Note over {src}: choose {}",
                    sanitize_payload(chosen)
                );
            }
            "halt" => {
                let _ = writeln!(out, "    Note over {src}: halt");
            }
            "error" => {
                let msg = step.detail.as_deref().unwrap_or("runtime error");
                let _ = writeln!(out, "    Note over {src}: ERROR {}", sanitize_payload(msg));
            }
            _ => {}
        }
    }

    out
}

fn sanitize_label(s: &str) -> String {
    s.replace(['\r', '\n', ';', '#'], " ").trim().to_string()
}

fn sanitize_payload(s: &str) -> String {
    let cleaned = s.replace(['\r', '\n', ';', '#', ':'], " ");
    let trimmed = cleaned.trim();
    const MAX_LEN: usize = 64;
    if trimmed.chars().count() > MAX_LEN {
        let truncated: String = trimmed.chars().take(MAX_LEN).collect();
        format!("{truncated}...")
    } else {
        trimmed.to_string()
    }
}
