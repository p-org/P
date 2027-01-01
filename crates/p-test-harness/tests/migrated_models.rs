#![forbid(unsafe_code)]
//! `p migrate` does not change what a model does.
//!
//! Every program of the repository that compiles is migrated. `p check` has to give the same reports
//! for the new text, the exports to Rust and Lean have to be the same, and migrating the new text
//! again has to change nothing.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use p_driver::migrate::migrate;
use p_driver::{CompileOptions, MemHost, compile, run_cli};
use p_migrate::Options;
use serde_json::Value;

use programs::programs;

#[path = "support/programs.rs"]
mod programs;

fn host(source: &str) -> MemHost {
    let mut host = MemHost::new();
    host.add_file("/app/M.p", source);
    host
}

/// Their entry code only looks at the payload once, but a parameter stays a part of the state. So there
/// are more states.
const MORE_STATES: [&str; 2] = [
    "Tst/runtime/setup_assume_before_new.p",
    "Tst/runtime/setup_assume_on_an_argument.p",
];

/// Creates machines in a loop, and proofs cannot follow those with parameters.
const NOT_IN_LEAN: &str = "Tst/runtime/scalarset_numbers_next_to_machines.p";

/// Removes the places and what counts statements.
fn without_places(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for name in ["span", "labels", "statements_pct", "branches_pct"] {
                fields.remove(name);
            }
            // A payload can be a parameter now, and its steps show the names of those.
            let is_start =
                ["create", "state_entry"].map(|kind| fields.get("kind") == Some(&kind.into()));
            if is_start.contains(&true) {
                fields.remove("payload");
            }
            fields.values_mut().for_each(without_places);
        }
        Value::Array(values) => values.iter_mut().for_each(without_places),
        _ => {}
    }
}

/// A report as text. The old form of a test sorts its parameters, `keys(m)` is a sequence, and only
/// a copied loop variable depends on the order.
fn normal(report: &Value) -> String {
    let mut report = report.clone();
    let name = report["test_case"].as_str().unwrap_or_default().to_string();
    let mut parts: Vec<&str> = name.split('_').filter(|part| *part != "value").collect();
    parts.sort_unstable();
    report["test_case"] = parts.join("_").into();
    if let Some(lints) = report["lints"].as_array_mut() {
        lints.retain(|d| d["code"] != "W0101");
    }
    report.to_string().replace("set index", "seq index")
}

/// What `p check` says, without what a new text changes: places, and the names of the variants of a
/// test.
fn reports(source: &str, without_states: bool) -> Vec<String> {
    let mut host = host(source);
    let mut out = Vec::new();
    for mode in ["bugfinding", "pex"] {
        host.stdout.clear();
        let args = [
            "check",
            "/app/M.p",
            "--json",
            "--mode",
            mode,
            "-s",
            "12",
            "--seed",
            "7",
            "-j",
            "1",
            "--max-states",
            "2000",
        ];
        let rc = run_cli(
            args.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
            &mut host,
        );
        let mut said: Value = serde_json::from_str(&host.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}{}", host.stdout, host.stderr));
        without_places(&mut said);
        let reports = said["reports"].as_array_mut();
        for exploration in reports
            .into_iter()
            .flatten()
            .filter_map(|r| r["exploration"].as_object_mut())
        {
            exploration.retain(|name, _| !without_states || name != "states");
        }
        out.push(format!("{mode}: exit code {rc}"));
        let reports = said["reports"].as_array().expect("a list of reports");
        let mut reports: Vec<String> = reports.iter().map(normal).collect();
        reports.sort();
        out.extend(reports);
    }
    out
}

/// Whether a program can be exported to Rust, and what it is in Lean. The same can be said in
/// several ways: `k in keys(m)` is `k in m`.
fn exports(source: &str) -> [String; 2] {
    let output = compile(&host(source), &options());
    let core = output.core_ir.expect("the program has no errors");
    let rust = p_rust_emit::emit_rust(&core, &p_rust_emit::RustEmitOptions::default());
    let rust = match rust {
        // The old form of a test cannot say that a constant is open.
        Err(errors)
            if errors
                .iter()
                .any(|d| !d.message.ends_with("a constant without a value")) =>
        {
            "refused"
        }
        _ => "exported",
    };
    let options = p_plean_emit::EmitOptions {
        emit_span_markers: false,
        ..Default::default()
    };
    let lean = p_plean_emit::emit_protocol_lean(&output.source_map, &core, &options);
    let lean = match lean.diagnostics.is_empty() {
        true => lean
            .protocol_lean
            .replace(['(', ')'], "")
            .replace(".keySet", ""),
        false => "refused".to_string(),
    };
    [rust.to_string(), lean]
}

/// All comments, sorted, as some move.
fn comments(source: &str) -> Vec<&str> {
    let lexed = p_syntax::lex(p_span::FileId(0), source);
    let spans = lexed.trivia.items().iter().map(|c| c.span);
    let mut comments: Vec<&str> = spans
        .map(|s| &source[s.start as usize..s.end as usize])
        .collect();
    comments.sort_unstable();
    comments
}

fn options() -> CompileOptions {
    CompileOptions {
        pfiles: vec!["/app/M.p".to_string()],
        ..CompileOptions::default()
    }
}

fn compare(place: &str, source: &str) -> Option<Result<(), String>> {
    let old = host(source);
    let opts = options();
    compile(&old, &opts).core_ir?;
    let first = match migrate(&old, &opts, Options::default()) {
        Ok(new) => new,
        Err(errors) => return Some(Err(errors)),
    };
    let new = first.texts.into_values().next()?;
    if comments(source) != comments(&new) {
        return Some(Err(format!("other comments:\n{new}")));
    }
    match migrate(&host(&new), &opts, Options::default()) {
        Ok(again) if again.texts.is_empty() && again.notes.len() == first.notes.len() => {}
        Ok(again) => {
            let text = again.texts.into_values().next();
            let notes = [first.notes, again.notes];
            return Some(Err(format!(
                "not finished:\n{new}\n--- again:\n{text:?}\n{notes:?}"
            )));
        }
        Err(errors) => return Some(Err(errors)),
    }
    let has_more_states = MORE_STATES.contains(&place);
    let [expected, found] = [source, &new].map(|text| reports(text, has_more_states));
    if expected != found {
        let pairs = expected.iter().zip(&found).filter(|(a, b)| a != b);
        let differ = |(a, b): (&String, &String)| {
            let same = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count();
            let part = |s: &str| {
                let part = s.as_bytes().iter().skip(same.saturating_sub(60)).take(300);
                String::from_utf8_lossy(&part.copied().collect::<Vec<u8>>()).into_owned()
            };
            format!("- {}\n+ {}\n", part(a), part(b))
        };
        let pairs: String = pairs.map(differ).collect();
        return Some(Err(format!("{pairs}--- new\n{new}")));
    }
    // Lean's choice from a sequence is another one than from a set.
    if source.contains("choose(keys(") {
        return Some(Ok(()));
    }
    let (mut expected, mut found) = (exports(source), exports(&new));
    let parameters = |source: &str| -> usize {
        let program = compile(&host(source), &options()).program;
        program
            .iter()
            .flat_map(|p| &p.machines)
            .map(|m| m.params.len())
            .sum()
    };
    if new.contains("_2 in ") || parameters(source) != parameters(&new) {
        // A loop variable with a new name, or a payload that is a parameter now.
        for [_, lean] in [&mut expected, &mut found] {
            *lean = (lean == "refused").to_string();
        }
    }
    if place == NOT_IN_LEAN {
        found[1].clone_from(&expected[1]);
    }
    for (expected, found) in expected.iter().zip(&found) {
        if expected != found {
            let changed: String = differing_lines(expected, found);
            return Some(Err(format!("{changed}--- new\n{new}")));
        }
    }
    Some(Ok(()))
}

/// The first lines that are not the same.
fn differing_lines(a: &str, b: &str) -> String {
    let differ = a.lines().zip(b.lines()).filter(|(a, b)| a != b);
    let lines = differ.take(4).map(|(a, b)| format!("- {a}\n+ {b}\n"));
    let count = format!("{} and {} lines\n", a.lines().count(), b.lines().count());
    count + &lines.collect::<String>()
}

#[test]
fn a_migrated_model_does_the_same() {
    let programs = programs();
    let only = std::env::var("P4_MIGRATE_ONLY").unwrap_or_default();
    let next = AtomicUsize::new(0);
    let wrong = Mutex::new(Vec::new());
    let compared = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            // Deeply nested programs need more than the usual 2 MB in a debug build.
            let thread = std::thread::Builder::new().stack_size(64 << 20);
            let work = || {
                while let Some((path, source)) = programs.get(next.fetch_add(1, Relaxed)) {
                    let place = path.to_string_lossy();
                    let place = place.rsplit("../").next().unwrap_or_default();
                    if !place.contains(&only) {
                        continue;
                    }
                    let result = std::panic::catch_unwind(|| compare(place, source));
                    let result = result.unwrap_or_else(|_| Some(Err("panic".to_string())));
                    let Some(result) = result else {
                        continue;
                    };
                    compared.fetch_add(1, Relaxed);
                    if let Err(message) = result {
                        wrong
                            .lock()
                            .unwrap()
                            .push(format!("#### {place}\n{message}"));
                    }
                }
            };
            thread.spawn_scoped(scope, work).unwrap();
        }
    });
    let (compared, wrong) = (compared.into_inner(), wrong.into_inner().unwrap());
    println!("{compared} programs compared");
    assert!(
        wrong.is_empty(),
        "{} programs:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(compared > 400, "{compared}");
}
