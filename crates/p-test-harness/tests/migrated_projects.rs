#![forbid(unsafe_code)]
//! `p migrate` turns a `.pproj` into a `p.toml`, and the model does the same as before.
//!
//! Every `.pproj` of the repository that compiles is migrated in memory, with all files around it.
//! `p check` has to give the same verdicts, and its traces have to be the same but for the names of
//! projects.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use p_driver::{CompileOptions, MemHost, compile, run_cli};
use serde_json::Value;

const FOLDERS: [&str; 4] = [
    "Tutorial",
    "Tst/PortfolioTests",
    "Tst/P4Tests",
    "Tst/ObserveFixtures",
];

fn repository() -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    folder.canonicalize().expect("the repository")
}

/// All files with P code, C# or Java code or a project, by their paths from the repository.
fn add_files(host: &mut MemHost, root: &Path, folder: &Path, projects: &mut Vec<String>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder)
        .expect("a folder")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            add_files(host, root, &path, projects);
            continue;
        }
        let end = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if ["p", "rs", "cs", "java", "pproj"].contains(&end) {
            let place = format!("/{}", path.strip_prefix(root).expect("a path").display());
            host.add_file(&place, std::fs::read_to_string(&path).unwrap_or_default());
            if end == "pproj" {
                projects.push(place);
            }
        }
    }
}

fn run(host: &mut MemHost, args: &[&str]) -> i32 {
    host.stdout.clear();
    host.stderr.clear();
    run_cli(args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), host)
}

/// The verdict of each test and the length of its trace, without the names of projects.
fn reports(host: &mut MemHost, project: &str, names: &[String]) -> BTreeMap<String, String> {
    let args = [
        "check",
        project,
        "--json",
        "-s",
        "6",
        "--seed",
        "7",
        "-j",
        "1",
        "--ignore-foreign-files",
    ];
    run(host, &args);
    let said: Value = serde_json::from_str(&host.stdout).expect("a report");
    let reports = said["reports"].as_array().expect("a list of reports");
    let plain = |text: String| {
        let without = |text: String, name: &String| text.replace(&format!("{name}."), "");
        names.iter().fold(text, without)
    };
    let reports = reports.iter().map(|report| {
        // The old form of a test sorts its parameters.
        let name = report["test_case"].as_str().unwrap_or_default();
        let mut parts: Vec<&str> = name.split('_').filter(|part| *part != "value").collect();
        parts.sort_unstable();
        let bug = &report["bug"];
        let steps = report["trace"].as_array().map_or(0, Vec::len);
        let told = format!(
            "{} {} {} {steps} steps",
            report["verdict"], bug["category"], bug["message"]
        );
        (parts.join("_"), plain(told))
    });
    reports.collect()
}

/// What became of a project.
enum Found {
    /// It has errors.
    Nothing,
    Same,
    /// It is still a `.pproj`, with what `p migrate` said.
    Stays(String),
    Other(String),
}

fn compare(host: &MemHost, project: &str) -> Found {
    let copy = || {
        let mut copy = MemHost::new();
        copy.files.clone_from(&host.files);
        copy.dirs.clone_from(&host.dirs);
        copy
    };
    let options = CompileOptions {
        pproj: Some(project.to_string()),
        ignore_foreign_files: true,
        ..CompileOptions::default()
    };
    if !compile(host, &options).ok {
        return Found::Nothing;
    }
    let expected = reports(&mut copy(), project, &[]);
    let mut new = copy();
    let rc = run(&mut new, &["migrate", project]);
    let said = std::mem::take(&mut new.stderr);
    if rc != 0 {
        return Found::Other(said);
    }
    let folder = project.rsplit_once('/').expect("a path").0;
    let Some(toml) = new.files.get(&format!("{folder}/p.toml")) else {
        return Found::Stays(said);
    };
    if new.files.contains_key(project) {
        return Found::Other("both project files".to_string());
    }
    let names = toml.lines().filter_map(|line| line.split_once(" = { path"));
    let names: Vec<String> = names.map(|(name, _)| name.to_string()).collect();
    let found = reports(&mut new, folder, &names);
    if found == expected {
        return Found::Same;
    }
    Found::Other(format!("- {expected:#?}\n+ {found:#?}\n{}", new.stderr))
}

#[test]
fn every_old_project_becomes_a_new_one() {
    let root = repository();
    let mut host = MemHost::new();
    let mut projects = Vec::new();
    for folder in FOLDERS {
        add_files(&mut host, &root, &root.join(folder), &mut projects);
    }
    let next = AtomicUsize::new(0);
    let all = Mutex::new((0, Vec::new(), Vec::new()));
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            // Deeply nested programs need more than the usual 2 MB in a debug build.
            let thread = std::thread::Builder::new().stack_size(64 << 20);
            let work = || {
                while let Some(project) = projects.get(next.fetch_add(1, Relaxed)) {
                    let found = compare(&host, project);
                    let mut all = all.lock().unwrap();
                    match found {
                        Found::Nothing => {}
                        Found::Same => all.0 += 1,
                        Found::Stays(why) => all.1.push(format!("{project}: {why}")),
                        Found::Other(what) => all.2.push(format!("{project}\n{what}")),
                    }
                }
            };
            thread.spawn_scoped(scope, work).unwrap();
        }
    });
    let (same, stay, other) = all.into_inner().unwrap();
    println!("{same} projects do the same");
    assert!(other.is_empty(), "{}", other.join("\n"));
    assert!(stay.is_empty(), "{}", stay.join("\n"));
    assert!(same > 20, "{same}");
}
