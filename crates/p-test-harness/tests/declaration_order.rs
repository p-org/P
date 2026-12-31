#![forbid(unsafe_code)]
//! The order of the declarations in a program does not matter.
//!
//! Every program of the repository that compiles is turned around, so that its last declaration
//! comes first. It has to compile again, with the same warnings.

use std::collections::BTreeMap;

use p_diag::Diagnostic;
use p_span::FileId;
use p_syntax::parse;
use p_test_harness::runner::compile_in_mem;

use programs::programs;

#[path = "support/programs.rs"]
mod programs;

/// Two tests share a system here. Which machines nobody creates is said once, at the first test.
const SAID_AT_THE_FIRST_TEST: &str = "modules_unused_parts.p";

/// The program with its declarations in the opposite order. A comment stays with the declaration
/// before it.
fn turned_around(source: &str) -> String {
    let program = parse(FileId(0), source).file;
    let starts: Vec<usize> = (program.decls.iter())
        .map(|d| d.span().start as usize)
        .collect();
    let ends = starts.iter().copied().skip(1).chain([source.len()]);
    let mut parts: Vec<&str> = (starts.iter().zip(ends))
        .map(|(&start, end)| &source[start..end])
        .collect();
    parts.reverse();
    parts.join("\n")
}

/// How often there is each message.
fn count(messages: &[Diagnostic]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for d in messages {
        *counts
            .entry(format!("{:?} {}", d.code, d.message))
            .or_insert(0) += 1;
    }
    counts
}

#[test]
fn turning_a_program_around_changes_nothing() {
    let mut compared = 0;
    let mut wrong = Vec::new();
    for (path, source) in programs() {
        if path.ends_with(SAID_AT_THE_FIRST_TEST) {
            continue;
        }
        let original = compile_in_mem("order.p", &source, false, true);
        if original.core_ir.is_none() {
            continue;
        }
        compared += 1;
        let turned = turned_around(&source);
        let output = compile_in_mem("order.p", &turned, false, true);
        let (before, after) = (count(&original.diagnostics), count(&output.diagnostics));
        if output.core_ir.is_none() || before != after {
            let differences: Vec<String> = (before.iter())
                .filter(|(m, n)| after.get(*m) != Some(n))
                .map(|(m, n)| format!("    only before, {n} times: {m}"))
                .chain(
                    (after.iter())
                        .filter(|(m, n)| before.get(*m) != Some(n))
                        .map(|(m, n)| format!("    only turned around, {n} times: {m}")),
                )
                .take(6)
                .collect();
            wrong.push(format!("{}\n{}", path.display(), differences.join("\n")));
        }
    }
    println!("{compared} programs compared");
    assert!(compared > 800, "{compared}");
    assert!(
        wrong.is_empty(),
        "{} programs:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
