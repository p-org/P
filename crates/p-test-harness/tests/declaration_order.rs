#![forbid(unsafe_code)]
//! The order of the declarations in a program does not matter.
//!
//! Every program of the repository that compiles is turned around, so that its last declaration
//! comes first. It has to compile again, with the same warnings.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use p_diag::Diagnostic;
use p_span::{FileId, Span};
use p_syntax::ast::TopDecl;
use p_syntax::parse;
use p_test_harness::runner::compile_in_mem;

/// Two tests share a system here. Which machines nobody creates is said once, at the first test.
const SAID_AT_THE_FIRST_TEST: &str = "modules_unused_parts.p";

fn start_of(decl: &TopDecl) -> u32 {
    let span: Span = match decl {
        TopDecl::TypeDef(d) => d.span,
        TopDecl::Enum(d) => d.span,
        TopDecl::Event(d) => d.span,
        TopDecl::EventSet(d) => d.span,
        TopDecl::Interface(d) => d.span,
        TopDecl::Machine(d) => d.span,
        TopDecl::Fun(d) => d.span,
        TopDecl::Pure(d) => d.span,
        TopDecl::NamedModule(d) => d.span,
        TopDecl::SpecGroup(d) => d.span,
        TopDecl::Test(d) => d.span,
        TopDecl::Implementation(d) => d.span,
        TopDecl::GlobalParam(d) => d.span,
        TopDecl::Const(d) => d.span,
        TopDecl::Invariant(d) | TopDecl::Reachable(d) => d.span,
        TopDecl::InvariantGroup(d) => d.span,
        TopDecl::Axiom(d) => d.span,
        TopDecl::InitCondition(d) => d.span,
        TopDecl::ProofBlock(d) => d.span,
        TopDecl::Error(span) => *span,
    };
    span.start
}

/// The program with its declarations in the opposite order. A comment stays with the declaration
/// before it.
fn turned_around(source: &str) -> String {
    let program = parse(FileId(0), source).file;
    let starts: Vec<usize> = (program.decls.iter())
        .map(|d| start_of(d) as usize)
        .collect();
    let ends = starts.iter().copied().skip(1).chain([source.len()]);
    let mut parts: Vec<&str> = (starts.iter().zip(ends))
        .map(|(&start, end)| &source[start..end])
        .collect();
    parts.reverse();
    parts.join("\n")
}

fn files(dir: &Path, extension: &str, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            files(&path, extension, found);
        } else if path.extension().is_some_and(|e| e == extension) {
            found.push(path);
        }
    }
}

/// Every `.p` file, and for every project all files of its folder together.
fn programs() -> Vec<(PathBuf, String)> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (mut single, mut projects) = (Vec::new(), Vec::new());
    for dir in ["Tst", "Tutorial"] {
        files(&repo.join(dir), "p", &mut single);
        files(&repo.join(dir), "pproj", &mut projects);
    }
    let read = |path: &Path| String::from_utf8_lossy(&fs::read(path).unwrap()).into_owned();
    let mut all: Vec<(PathBuf, String)> = Vec::new();
    for project in projects {
        let mut parts = Vec::new();
        files(project.parent().unwrap(), "p", &mut parts);
        let texts: Vec<String> = parts.iter().map(|p| read(p)).collect();
        all.push((project, texts.join("\n")));
    }
    all.extend(single.into_iter().map(|path| {
        let text = read(&path);
        (path, text)
    }));
    all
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
