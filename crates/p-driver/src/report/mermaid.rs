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
    let mut needs_system = false;
    for step in &trace.steps {
        if !step.machine.is_empty() {
            let _ = register(&step.machine);
        } else {
            needs_system = true;
        }
        if let Some(target) = &step.target
            && !target.is_empty()
        {
            let _ = register(target);
        }
    }
    let system_alias = if needs_system {
        Some(register("System"))
    } else {
        None
    };

    let mut out = String::new();
    let _ = writeln!(out, "sequenceDiagram");
    for (idx, label) in participants.iter().enumerate() {
        let _ = writeln!(
            out,
            "    participant M{idx} as {}",
            sanitize_mermaid_label(label)
        );
    }

    for step in &trace.steps {
        let src = if step.machine.is_empty() {
            system_alias.clone().unwrap_or_else(|| "System".to_string())
        } else {
            alias_map
                .get(&step.machine)
                .cloned()
                .unwrap_or_else(|| "System".to_string())
        };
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
                    let _ = writeln!(out, "    Note over {src}: {}", sanitize_mermaid_label(st));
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
                    Some(p) => format!(
                        "{}({})",
                        sanitize_mermaid_label(ev),
                        sanitize_mermaid_payload(p)
                    ),
                    None => sanitize_mermaid_label(ev),
                };
                let _ = writeln!(out, "    {src}->>{dst}: {label}");
            }
            "announce" => {
                let ev = step.event.as_deref().unwrap_or("event");
                let label = match &step.payload {
                    Some(p) => format!(
                        "announce {}({})",
                        sanitize_mermaid_label(ev),
                        sanitize_mermaid_payload(p)
                    ),
                    None => format!("announce {}", sanitize_mermaid_label(ev)),
                };
                let _ = writeln!(out, "    {src}-->>{src}: {label}");
            }
            "monitor_transition" => {
                let ev = step.event.as_deref().unwrap_or("event");
                let st = step.state.as_deref().unwrap_or("?");
                let _ = writeln!(
                    out,
                    "    Note over {src}: {} -> {}",
                    sanitize_mermaid_label(ev),
                    sanitize_mermaid_label(st)
                );
            }
            "raise" => {
                let ev = step.event.as_deref().unwrap_or("event");
                let _ = writeln!(
                    out,
                    "    {src}->>{src}: raise {}",
                    sanitize_mermaid_label(ev)
                );
            }
            "choose" => {
                let chosen = step.payload.as_deref().unwrap_or("?");
                let _ = writeln!(
                    out,
                    "    Note over {src}: choose {}",
                    sanitize_mermaid_payload(chosen)
                );
            }
            "halt" => {
                let _ = writeln!(out, "    Note over {src}: halt");
            }
            "error" => {
                let msg = step.detail.as_deref().unwrap_or("runtime error");
                let _ = writeln!(
                    out,
                    "    Note over {src}: ERROR {}",
                    sanitize_mermaid_payload(msg)
                );
            }
            _ => {}
        }
    }

    out
}

/// Sanitizes an arbitrary string so it cannot inject Mermaid directives (`%%`), HTML tags,
/// line breaks (`\n`, `\r`, `\u{2028}`, `\u{2029}`), or syntax delimiters into a diagram.
pub fn sanitize_mermaid_label(s: &str) -> String {
    let mut cleaned = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\r' | '\n' | '\u{2028}' | '\u{2029}' | ';' | '#' | ':' | '<' | '>' | '&' => {
                cleaned.push(' ');
            }
            c if c.is_control() => cleaned.push(' '),
            c => cleaned.push(c),
        }
    }
    while cleaned.contains("%%") {
        cleaned = cleaned.replace("%%", "% %");
    }
    cleaned.trim().to_string()
}

fn sanitize_mermaid_payload(s: &str) -> String {
    let cleaned = sanitize_mermaid_label(s);
    const MAX_LEN: usize = 64;
    if cleaned.chars().count() > MAX_LEN {
        let truncated: String = cleaned.chars().take(MAX_LEN).collect();
        format!("{truncated}...")
    } else {
        cleaned
    }
}
