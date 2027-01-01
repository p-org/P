#![forbid(unsafe_code)]
//! A name means the same from inside of its project and from outside.
//!
//! Every program of the repository that compiles is split at random into a project `common` and one
//! that uses it. What moves to `common` gets the prefix `common.` where the other project uses it.
//! `p check` has to give the same reports as for the whole program, and the exports to Rust and Lean
//! have to be the same. Both projects can use the library.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use p_diag::Diagnostic;
use p_driver::{CompileOptions, CompileOutput, MemHost, compile, run_cli};
use p_sema::{Program, SymbolRef};
use p_span::{FileId, Span};
use p_syntax::ast::{MachineKind, TopDecl};
use serde_json::Value;

use programs::programs;

#[path = "support/programs.rs"]
mod programs;

const APP: &str = "[project]\nname = \"app\"\n[dependencies]\ncommon = { path = \"../common\" }\n";

/// A program as one file, and what `p check` says about it.
fn whole(source: &str) -> MemHost {
    let mut host = MemHost::new();
    host.add_file("/app/M.p", source);
    host
}

struct Declarations<'a> {
    file: FileId,
    source: &'a str,
    decls: Vec<TopDecl>,
    program: Program,
}

impl Declarations<'_> {
    fn text(&self, span: Span) -> &str {
        &self.source[span.start as usize..span.end as usize]
    }

    /// The declaration that a place is in.
    fn at(&self, span: Span) -> Option<usize> {
        let is_inside = |d: &TopDecl| d.span().start <= span.start && span.end <= d.span().end;
        self.decls.iter().position(is_inside)
    }

    /// Each use of a name that is declared outside of machines: where it is, and the declaration.
    fn uses(&self) -> Vec<(Span, usize)> {
        let index = &self.program.index;
        let mut uses: Vec<(Span, usize)> = (index.span_to_symbol.iter())
            .filter_map(|&(used, symbol)| {
                let declared = match symbol {
                    // `new M()` names the machine.
                    SymbolRef::Interface(id) => self.program.interfaces[id.0 as usize].span,
                    _ => index.definition_of(symbol)?,
                };
                let is_name = match symbol {
                    SymbolRef::State(..) => false,
                    SymbolRef::Var(var) => self.program.global_params.contains(&var),
                    SymbolRef::Fun(fun) => self.program.funs[fun.0 as usize].owner.is_none(),
                    _ => true,
                };
                // Not what the library declares or uses, which is in other files.
                if [used, declared].iter().any(|place| place.file != self.file) {
                    return None;
                }
                // `L.safe` and `L_safe` name the invariant `safe` of `lemma L`.
                let is_use = used != declared && self.text(used).ends_with(self.text(declared));
                (is_name && is_use).then_some((used, self.at(declared)?))
            })
            .collect();
        uses.sort_by_key(|(used, _)| used.start);
        uses.dedup();
        uses
    }

    fn is_main(&self, decl: usize) -> bool {
        matches!(&self.decls[decl], TopDecl::Machine(m) if m.name.as_str() == "Main")
    }

    /// The names that something in `decl` or the declaration itself has.
    fn names_in(&self, decl: &TopDecl) -> Vec<&str> {
        let is_inside = |s: &Span| {
            s.file == self.file && decl.span().start <= s.start && s.end <= decl.span().end
        };
        let symbols = self.program.index.span_to_symbol.iter();
        (symbols.filter(|(used, _)| is_inside(used)))
            .filter(|&&(used, symbol)| self.program.index.definition_of(symbol) == Some(used))
            .map(|&(used, _)| self.text(used))
            .collect()
    }

    /// What can move to `common`: some declarations, and all that these need.
    fn closed(&self, wanted: impl Fn(usize) -> bool) -> BTreeSet<usize> {
        let stays = |i: usize| match &self.decls[i] {
            TopDecl::Test(_)
            | TopDecl::Implementation(_)
            | TopDecl::Reachable(_)
            | TopDecl::Import(_)
            | TopDecl::ProofBlock(_) => true,
            // An old program without a test starts with the machine `Main` and runs all its specs,
            // but not those of another project.
            TopDecl::Machine(m) if self.program.tests.is_empty() => {
                m.kind != MachineKind::Machine || self.is_main(i)
            }
            _ => false,
        };
        let mut moved: BTreeSet<usize> = (0..self.decls.len())
            .filter(|&i| wanted(i) && !stays(i))
            .collect();
        let uses = self.uses();
        loop {
            let before = moved.len();
            for (used, declared) in &uses {
                if self.at(*used).is_some_and(|user| moved.contains(&user)) {
                    moved.insert(*declared);
                }
            }
            if moved.len() == before {
                return moved;
            }
        }
    }

    /// The texts of the two projects. The user of `common` imports some of its names, and writes
    /// `common.` before the others.
    fn split(&self, moved: &BTreeSet<usize>, is_imported: impl Fn(&str) -> bool) -> [String; 2] {
        let (mut common, mut app) = (String::new(), String::new());
        let mut imports = BTreeSet::new();
        let uses = self.uses();
        let stays = (self.decls.iter().enumerate()).filter(|(i, _)| !moved.contains(i));
        let own: BTreeSet<&str> = stays.flat_map(|(_, decl)| self.names_in(decl)).collect();
        let names: BTreeSet<&str> = self.decls.iter().flat_map(|d| self.names_in(d)).collect();
        for (i, decl) in self.decls.iter().enumerate() {
            let span = decl.span();
            if matches!(decl, TopDecl::Import(_)) {
                common += self.text(span);
                common += "\n";
            }
            if moved.contains(&i) {
                common += self.text(span);
                common += "\n";
                continue;
            }
            let mut at = span.start as usize;
            for (used, declared) in &uses {
                let start = used.start as usize;
                let is_inside = at <= start && used.end <= span.end;
                // In `Color.RED`, only `Color` gets the prefix.
                let is_part = self.source[..start].trim_end().ends_with('.');
                if !is_inside || !moved.contains(declared) || is_part {
                    continue;
                }
                let name = self.text(*used);
                // Only a declared name can be imported, so not `L_safe`.
                let can_import = names.contains(name) && !own.contains(name);
                if can_import && is_imported(name) {
                    imports.insert(name);
                } else {
                    app += &self.source[at..start];
                    app += "common.";
                    at = start;
                }
            }
            app += &self.source[at..span.end as usize];
            app += "\n";
        }
        if !imports.is_empty() {
            let names: Vec<&str> = imports.into_iter().collect();
            app = format!("import common.{{{}}};\n{app}", names.join(", "));
        }
        [common, app]
    }
}

/// How often there is each word in the exported code, in small letters: a Rust type starts with a
/// capital. The parts of the code have another order, and the numbers in names follow that order.
fn exported(output: &CompileOutput) -> [Result<BTreeMap<String, usize>, Vec<String>>; 2] {
    let core = output.core_ir.as_ref().expect("the program has no errors");
    let words = |text: String| {
        let mut words = BTreeMap::new();
        let is_other = |c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.';
        for word in text.split(is_other) {
            let word = word.replace(|c: char| c.is_ascii_digit(), "");
            let word = word.to_ascii_lowercase().replace("common_", "");
            let word = word.replace("common.", "");
            *words
                .entry(word.trim_matches(['_', '.']).to_string())
                .or_insert(0) += 1;
        }
        words.remove("");
        // The first machine or event that has a record decides about its name.
        words.retain(|word, _| {
            let is_record = word.ends_with("payload") || word.starts_with("t_");
            !is_record && !["precord", "type", "pub"].contains(&&**word)
        });
        words
    };
    let failed = |errors: Vec<Diagnostic>| {
        let mut errors: Vec<_> = errors
            .iter()
            .map(|d| d.message.replace("common.", ""))
            .collect();
        errors.sort();
        errors
    };
    let rust = p_rust_emit::emit_rust(core, &p_rust_emit::RustEmitOptions::default());
    let rust = rust.map(|rust| words(rust.types_rs + &rust.machines_rs + &rust.monitors_rs));
    let options = p_plean_emit::EmitOptions {
        emit_span_markers: false,
        ..Default::default()
    };
    let lean = p_plean_emit::emit_protocol_lean(&output.source_map, core, &options);
    let lean = match lean.diagnostics.is_empty() {
        true => Ok(words(lean.protocol_lean)),
        false => Err(lean.diagnostics),
    };
    [rust.map_err(failed), lean.map_err(failed)]
}

/// What `p check` says about each test, without the names of projects and places, and without the
/// numbers of machines: specs start in the order of their declarations. `hidden`: the warnings that
/// are left out.
fn verdicts(host: &mut MemHost, what: &str, hidden: impl Fn(&Value) -> bool) -> (i32, Vec<String>) {
    host.stdout.clear();
    host.stderr.clear();
    let args = [
        "check", what, "--json", "-s", "10", "--seed", "7", "-j", "1",
    ];
    let rc = run_cli(args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), host);
    let said: Value = serde_json::from_str(&host.stdout).expect("a report");
    let reports = said["reports"].as_array().expect("a list of reports");
    let without_numbers = |text: &Value| {
        let text = text.as_str().unwrap_or_default().replace("common.", "");
        let mut parts = text.split('(');
        let mut out = parts.next().unwrap_or_default().to_string();
        for part in parts {
            out += "(";
            out += part.trim_start_matches(|c: char| c.is_ascii_digit());
        }
        out
    };
    let mut said: Vec<String> = (reports.iter())
        .map(|report| {
            let (bug, lints) = (&report["bug"], report["lints"].as_array());
            let lints = lints.into_iter().flatten();
            let lints = lints.filter(|d| d["severity"] == "error" || !hidden(d));
            let mut lints: Vec<String> = lints.map(|d| without_numbers(&d["message"])).collect();
            lints.sort();
            let (test, verdict) = (&report["test_case"], &report["verdict"]);
            let (category, message) = (&bug["category"], without_numbers(&bug["message"]));
            // An old test names its cases after the parameters.
            let test = test.to_string().replace("common.", "");
            format!("{test} {verdict} {category} {message} {lints:?}")
        })
        .collect();
    said.sort();
    (rc, said)
}

/// Splits a program and compares. `None` if it does not compile, or if nothing can move.
fn compare(source: &str, mut random: u64) -> Option<Result<(), String>> {
    let mut host = whole(source);
    let file = CompileOptions {
        pfiles: vec!["/app/M.p".to_string()],
        ..CompileOptions::default()
    };
    let mut output = compile(&host, &file);
    output.core_ir.as_ref()?;
    let file = &output.source_map.files()[0];
    let whole = Declarations {
        file: file.id,
        source: &file.text,
        decls: p_syntax::parse(file.id, &file.text).file.decls,
        program: output.program.take()?,
    };
    random ^= random >> 7;
    random ^= random << 17;
    let moved = whole.closed(|i| random >> (i % 64) & 1 == 1);
    let is_imported = |name: &str| (random >> (name.len() % 64) ^ name.len() as u64) & 1 == 1;
    let [common, app] = whole.split(&moved, is_imported);
    let is_without_start =
        whole.program.tests.is_empty() && moved.iter().any(|&i| whole.is_main(i));
    if moved.is_empty() || is_without_start {
        return None;
    }
    let has_spec = whole.decls.iter().enumerate().any(|(i, decl)| {
        let is_spec = matches!(decl, TopDecl::Machine(m) if m.kind == MachineKind::Spec);
        is_spec && !moved.contains(&i)
    });
    // Nobody can do anything about a warning in another project, or has to check its specs.
    let is_hidden = |warning: &Value| {
        let message = warning["message"].as_str().expect("a message");
        if !has_spec && message.ends_with("checks no spec") {
            return true;
        }
        let part = |name: &str| warning["span"][name].as_u64().expect("a number") as usize;
        let lines = whole.source.split_inclusive('\n');
        let start = lines.take(part("line") - 1).map(str::len).sum::<usize>();
        let start = (start + part("col") - 1) as u32;
        let mut moved = moved.iter().map(|&i| whole.decls[i].span());
        moved.any(|s| s.start <= start && start < s.end)
    };
    let expected = verdicts(&mut host, "/app/M.p", is_hidden);
    let exports = exported(&output);
    let mut host = MemHost::new();
    host.add_file("/app/p.toml", APP);
    host.add_file("/app/src/A.p", &app);
    host.add_file("/common/p.toml", "[project]\nname = \"common\"\n");
    host.add_file("/common/src/C.p", &common);
    let project = CompileOptions {
        pproj: Some("/app".to_string()),
        ..CompileOptions::default()
    };
    let split = compile(&host, &project);
    if split.core_ir.is_none() {
        let errors = split.diagnostics.iter().take(3);
        let errors = errors.map(|d| d.render_pretty(&split.source_map));
        return Some(Err(errors.collect()));
    }
    let found = verdicts(&mut host, "/app", |_| false);
    for (expected, found) in exports.into_iter().zip(exported(&split)) {
        // A field `Timer` hides an own machine `Timer`, but not `common.Timer`.
        let is_hidden = |e: &String| e.contains("has the same name as");
        if expected != found && !expected.as_ref().is_err_and(|e| e.iter().any(is_hidden)) {
            let of = |side: Result<BTreeMap<String, usize>, Vec<String>>| match side {
                Ok(words) => words.into_iter().map(|(w, n)| format!("{n} {w}")).collect(),
                Err(errors) => errors.into_iter().collect::<BTreeSet<String>>(),
            };
            let (whole, split) = (of(expected), of(found));
            return Some(Err(format!(
                "  only exported for the whole program: {:?}\n  only for the split one: {:?}\n--- common\n{common}\n--- app\n{app}",
                whole.difference(&split).collect::<Vec<_>>(),
                split.difference(&whole).collect::<Vec<_>>()
            )));
        }
    }
    let same = || {
        format!("  whole: {expected:?}\n  split: {found:?}\n--- common\n{common}\n--- app\n{app}")
    };
    Some((found == expected).then_some(()).ok_or_else(same))
}

#[test]
fn moving_declarations_to_another_project_changes_nothing() {
    let programs = programs();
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
                    let seed = place.bytes().fold(0x2545_F491_4F6C_DD1D_u64, |seed, byte| {
                        (seed ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
                    });
                    let Some(result) = compare(source, seed) else {
                        continue;
                    };
                    compared.fetch_add(1, Relaxed);
                    if let Err(message) = result {
                        wrong.lock().unwrap().push(format!("{place}\n{message}"));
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
    assert!(compared > 700, "{compared}");
}
