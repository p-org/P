//! `std`, the library that comes with `p`: who can use it, which of its files a program gets, and
//! what the messages, the formatter and the exports make of its names. What its machines do is
//! tested by `Tst/runtime/std_*.p`.

use std::collections::BTreeSet;

use p_driver::library::LIBRARY;
use p_driver::{CompileOptions, CompileOutput, MemHost, compile, format_p_stdin, run_cli};
use p_sema::projects::names_declared_in;
use p_span::FileId;
use p_syntax::{FormatOptions, format_p};

/// Uses each name of `Timer.p`.
const ALARM: &str = "\
import std.{Timer, StartTimer};

machine Main {
    var timer: Timer;

    start state S {
        entry {
            timer = new Timer(this);
            StartTimer(timer);
        }
        on std.eTimeOut do (which: Timer) {
            assert which == timer;
            std.CancelTimer(timer);
        }
    }
}

test tc {
    system { std.Timer };
    main Main;
}
";

const TOML: &str = "[project]\nname = \"app\"\n";

/// A machine that keeps a value of this type.
fn field(ty: &str) -> String {
    format!("machine M {{ var x: {ty}; start state S {{ }} }}")
}

fn host(files: &[(&str, &str)]) -> MemHost {
    let mut host = MemHost::new();
    host.cwd = "/repo/app".to_string();
    for (path, text) in files {
        host.add_file(path, *text);
    }
    host
}

fn p(host: &mut MemHost, args: &[&str]) -> i32 {
    host.stdout.clear();
    host.stderr.clear();
    run_cli(args.iter().map(|a| a.to_string()), host)
}

/// Compiles one file without a project.
fn compile_file(text: &str) -> CompileOutput {
    let opts = CompileOptions {
        pfiles: vec!["/repo/app/Main.p".to_string()],
        ..Default::default()
    };
    compile(&host(&[("/repo/app/Main.p", text)]), &opts)
}

fn compile_project(files: &[(&str, &str)]) -> CompileOutput {
    compile(&host(files), &CompileOptions::default())
}

/// The errors and warnings, each with the text that it is about, and the help.
fn messages(output: &CompileOutput) -> Vec<String> {
    let all = output.diagnostics.iter().chain(&output.lints);
    all.map(|d| {
        let place = d.primary_span();
        let place = place.map(|s| output.source_map.file(s.file).slice(s));
        let mut text = d.code.map(|c| format!("{c} ")).unwrap_or_default();
        text += &place.map(|p| format!("[{p}] ")).unwrap_or_default();
        text += &d.message;
        text += &d
            .help
            .as_ref()
            .map(|h| format!(" ({h})"))
            .unwrap_or_default();
        text
    })
    .collect()
}

fn files_of(output: &CompileOutput) -> Vec<&str> {
    let files = output.source_map.files().iter();
    files.map(|file| file.name.as_str()).collect()
}

#[track_caller]
fn assert_clean(output: &CompileOutput) {
    assert_eq!(messages(output), Vec::<String>::new());
    assert!(output.core_ir.is_some());
}

/// Each file stands alone, so that a program can get one without the others.
#[test]
fn each_file_of_the_library_is_clean() {
    let mut names = BTreeSet::new();
    for file in &LIBRARY {
        assert_clean(&compile_file(file.text));
        let formatted = format_p(file.text, &FormatOptions::default()).unwrap();
        assert_eq!(formatted, file.text, "{}", file.path);
        assert!(file.path.starts_with("<std>/") && file.path.ends_with(".p"));
        for name in names_declared_in(p_syntax::parse(FileId(0), file.text).file) {
            assert!(names.insert(name.clone()), "two files declare {name}");
        }
    }
    let expected = [
        "CancelTimer",
        "FailureInjector",
        "StartTimer",
        "Timer",
        "eCancelTimer",
        "eNodeFailed",
        "eStartTimer",
        "eTimeOut",
    ];
    assert_eq!(Vec::from_iter(names), expected);
}

#[test]
fn every_kind_of_program_can_use_it() {
    assert_clean(&compile_file(ALARM));
    assert_clean(&compile_project(&[
        ("/repo/app/p.toml", TOML),
        ("/repo/app/src/Main.p", ALARM),
    ]));
    let pproj = "<Project><ProjectName>app</ProjectName><InputFiles><PFile>./src/</PFile></InputFiles></Project>";
    assert_clean(&compile_project(&[
        ("/repo/app/app.pproj", pproj),
        ("/repo/app/src/Main.p", ALARM),
    ]));
    // In a file for tests, and without a word about it in the files for others.
    let tests = [
        ("/repo/app/p.toml", TOML),
        ("/repo/app/src/Node.p", "machine Node { start state S { } }"),
        ("/repo/app/test/Alarm.p", ALARM),
    ];
    assert_clean(&compile_project(&tests));
}

#[test]
fn the_example_in_the_documentation_works() {
    let page = include_str!("../../../Docs/p4-rust/PROJECTS.md");
    let start = page.find("import std.").expect("the example");
    let example = page[start..].split("```").next().unwrap();
    assert_clean(&compile_file(example));
    let mut host = host(&[("/repo/app/Main.p", example)]);
    let code = p(&mut host, &["check", "Main.p", "--max-steps", "200"]);
    assert_eq!(code, 0, "{}{}", host.stdout, host.stderr);
}

/// Two projects that use `std.Timer` mean the same machine.
#[test]
fn projects_share_it() {
    let toml = "[project]\nname = \"app\"\n[dependencies]\ncommon = { path = \"../common\" }\n";
    let common = "fun Restart(timer: std.Timer) {\n    std.CancelTimer(timer);\n    std.StartTimer(timer);\n}\n";
    let app = ALARM.replace("std.CancelTimer(", "common.Restart(");
    let files = [
        ("/repo/common/p.toml", "[project]\nname = \"common\"\n"),
        ("/repo/common/src/Common.p", common),
        ("/repo/app/p.toml", toml),
        ("/repo/app/src/App.p", &app),
    ];
    let output = compile_project(&files);
    assert_clean(&output);
    let library = files_of(&output);
    let library = library.iter().filter(|name| name.starts_with("<std>"));
    assert_eq!(library.count(), 1);
    let mut host = host(&files);
    assert_eq!(p(&mut host, &["check", "-s", "20"]), 0, "{}", host.stdout);
}

/// Reports and exports do not show machines that nobody asked for.
#[test]
fn a_program_gets_only_the_files_that_it_uses() {
    let main = "/repo/app/Main.p";
    let library_files = |text: &str| -> Vec<String> {
        let output = compile_file(text);
        let files = files_of(&output);
        assert_eq!(files[0], main);
        files[1..].iter().map(|file| file.to_string()).collect()
    };
    let (injector, timer) = ("<std>/FailureInjector.p", "<std>/Timer.p");
    for text in [
        &field("std.Timer"),
        &field("map[int, seq[std.Timer]]"),
        "import std.{Timer};",
        "import std.{eTimeOut, StartTimer};",
        "fun f(t: machine) { send t, std.eStartTimer; }",
        "fun f(t: machine) { print f\"{t == default(std.Timer)}\"; }",
    ] {
        assert_eq!(library_files(text), [timer], "{text}");
    }
    assert_eq!(library_files("import std.{FailureInjector};"), [injector]);
    for text in [
        "import std.{Timer, eNodeFailed};",
        "import std.{Timer};\nimport std.{eNodeFailed};",
        "spec S observes std.eNodeFailed, std.eTimeOut { start state S { } }",
    ] {
        assert_eq!(library_files(text), [injector, timer], "{text}");
    }
    for text in [
        "// std.Timer\nevent eA;",
        "fun f() { print \"std.Timer\"; }",
        "fun f() { print f\"std.Timer {1}\"; }",
        "fun f(x: (std: (Timer: int))): int { return x.std.Timer; }",
        "import std.{Tmer};",
        "import std.{};",
        &field("std.Tmer"),
        &field("Timer"),
        "machine M { var x: std.",
        "import std.{",
        "std",
    ] {
        assert_eq!(library_files(text), Vec::<String>::new(), "{text}");
    }
}

/// A program can have its own `Timer` next to that of the library.
#[test]
fn own_names_are_other_names() {
    let text = "\
event eTimeOut;
machine Timer { start state S { } }
machine Main {
    start state S {
        entry {
            new Timer();
            std.StartTimer(new std.Timer(this));
        }
        on std.eTimeOut do (which: std.Timer) { raise eTimeOut; }
        ignore eTimeOut;
    }
}
test tc { system { Timer, std.Timer }; main Main; }
";
    assert_clean(&compile_file(text));
    let mixed = text.replace("which: std.Timer", "which: Timer");
    let found = messages(&compile_file(&mixed));
    assert!(found[0].contains("std.Timer"), "{found:?}");
}

#[test]
fn a_wrong_name_gets_a_hint() {
    for (text, expected) in [
        (
            field("Timer"),
            "E0104 [Timer] undefined type 'Timer' (write `std.Timer`)",
        ),
        (
            field("std.Tmer"),
            "E0104 [std.Tmer] undefined type 'std.Tmer' (did you mean 'std.Timer'?)",
        ),
        (
            field("sdt.Timer"),
            "E0104 [sdt.Timer] undefined type 'sdt.Timer' (did you mean 'std.Timer'?)",
        ),
        (
            "import std.{Tmer};".to_string(),
            "E0102 [Tmer] the project 'std' has no 'Tmer' (did you mean 'Timer'?)",
        ),
        (
            "import sdt.{Timer};".to_string(),
            "E0102 [sdt] unknown project 'sdt' (did you mean 'std'?)",
        ),
        (
            "event std;".to_string(),
            "E0101 [std] 'std' is the library of p, so nothing else can have this name (`std.Timer` is a timer, for example)",
        ),
        (
            "fun f(m: machine) { send m, eStartTimer; }".to_string(),
            "E0102 [eStartTimer] undefined identifier 'eStartTimer' (write `std.eStartTimer`)",
        ),
    ] {
        assert_eq!(messages(&compile_file(&text)), [expected], "{text}");
    }
    // With the file of another name loaded, the hint is the same.
    let text = format!("import std.{{eNodeFailed}};\n{}", field("Timer"));
    let expected = "E0104 [Timer] undefined type 'Timer' (write `std.Timer`)";
    assert_eq!(messages(&compile_file(&text)), [expected]);
    // Nor is there a hint for what has nothing to do with the library.
    for name in ["Lock", "eGo.eNo", "lock.Timer"] {
        let expected = format!("E0104 [{name}] undefined type '{name}'");
        assert_eq!(messages(&compile_file(&field(name))), [expected]);
    }
}

#[test]
fn no_project_can_be_called_std() {
    let named = "[project]\nname = \"std\"\n";
    let files = [("/repo/app/p.toml", named), ("/repo/app/src/A.p", "")];
    let taken =
        "P0005 [\"std\"] 'std' is the library that comes with p, so no project can have this name";
    assert_eq!(messages(&compile_project(&files)), [taken]);

    let toml = format!("{TOML}[dependencies]\nstd = {{ path = \"../std\" }}\n");
    let files = [
        ("/repo/app/p.toml", toml.as_str()),
        ("/repo/app/src/A.p", ""),
        ("/repo/std/p.toml", named),
    ];
    let listed =
        "P0005 [std] 'std' comes with p, and every project can use it (leave out this line)";
    assert_eq!(messages(&compile_project(&files)), [listed]);

    let mut host = host(&[]);
    assert_eq!(p(&mut host, &["new", "teams/std"]), 2);
    let taken = "error: 'std' is the library that comes with p, so no project can have this name\n";
    assert_eq!(host.stderr, taken);
    assert!(host.files.is_empty());
}

/// A bug inside of the library has a place that says whose code it is.
#[test]
fn a_bug_in_the_library_has_a_place() {
    let text = "\
machine Main {
    start state S {
        entry { std.StartTimer(default(std.Timer)); }
    }
}
test tc { system { std.Timer }; main Main; }
";
    let mut host = host(&[("/repo/app/Main.p", text)]);
    assert_eq!(p(&mut host, &["check", "Main.p"]), 1);
    let line = LIBRARY[1].text.lines();
    let line = line.take_while(|l| !l.contains("send timer, eStartTimer"));
    let place = format!("<std>/Timer.p:{}:", line.count() + 1);
    assert!(host.stdout.contains(&place), "{}", host.stdout);
}

#[test]
fn the_formatter_knows_it() {
    // Without `std`, `x as std.Timer` would be a field of `x as std`.
    let messy = "fun F(x:any):std . Timer{return x as std . Timer;}";
    let expected = "\
fun F(x: any): std.Timer {
    return x as std.Timer;
}
";
    let mut host = host(&[
        ("/repo/app/p.toml", TOML),
        ("/repo/app/src/M.p", messy),
        ("/loose/M.p", messy),
    ]);
    for path in ["/repo/app/src/M.p", "/loose/M.p"] {
        assert_eq!(p(&mut host, &["fmt", path]), 0, "{}", host.stderr);
        assert_eq!(host.files[path], expected);
    }
    host.stdout.clear();
    assert_eq!(format_p_stdin(messy, &[], &mut host), 0);
    assert_eq!(host.stdout, expected);
}

/// Mutation testing and coverage ask how good the own tests are, so they look at the own code.
#[test]
fn only_the_own_code_is_measured() {
    let report = |text: &str, options: &[&str]| -> serde_json::Value {
        let mut host = host(&[("/repo/app/Main.p", text)]);
        let args = [&["check", "Main.p", "--json", "-s", "20"], options].concat();
        p(&mut host, &args);
        serde_json::from_str::<serde_json::Value>(&host.stdout).unwrap()["reports"][0].clone()
    };
    let with_branch = "if (which != timer) { print \"other\"; } std.CancelTimer(timer);";
    let text = ALARM.replace("std.CancelTimer(timer);", with_branch);
    let coverage = &report(&text, &[])["coverage"];
    assert_eq!(coverage["branches_pct"], 50.0, "{coverage}");
    // `Timer` ignores a second start, which never comes here.
    for nothing in ["uncovered_handlers", "uncovered_states"] {
        assert_eq!(coverage[nothing], serde_json::json!([]));
    }
    let unused = ALARM.replace(
        "        on std.eTimeOut",
        "        on std.eNodeFailed do { }\n        on std.eTimeOut",
    );
    let coverage = &report(&unused, &[])["coverage"];
    let uncovered = serde_json::json!(["Main.S.std.eNodeFailed"]);
    assert_eq!(coverage["uncovered_handlers"], uncovered);

    // The injector has conditions and numbers to change, but only if somebody owns it.
    let main = "machine Main { start state S { entry {
            new std.FailureInjector(default(set[machine]), 0);
        } } }
test tc { system { std.FailureInjector }; main Main; }
";
    let statements = |text: &str| report(text, &[])["coverage"]["statements_pct"].as_f64();
    let mutants = |text: &str| report(text, &["--mutation"])["total_mutants"].as_u64();
    assert_eq!(statements(main), Some(100.0));
    assert_eq!(mutants(main), Some(0));
    let own = format!("{}{}", LIBRARY[0].text, main.replace("std.", ""));
    assert!(mutants(&own) > Some(0));
    assert!(statements(&own) < Some(100.0));
}

#[test]
fn it_can_be_exported_to_rust() {
    let mut host = host(&[("/repo/app/Main.p", ALARM)]);
    let code = p(&mut host, &["export", "--rust", "Main.p", "-o", "/out"]);
    assert_eq!(code, 0, "{}", host.stderr);
    let rust: String = host.files.values().map(String::as_str).collect();
    assert!(rust.contains("pub struct Std_Timer"));
    assert!(!rust.contains("FailureInjector"));
}
