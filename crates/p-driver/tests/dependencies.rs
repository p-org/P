//! One project uses another: which names it can write, what they stand for, and what of the other
//! project counts in `p check`, `p fmt` and the exports. Names in every place of a program are also
//! compared in `p-test-harness`: `split_projects` splits all models of the repository.

use p_checker::{CheckReport, Verdict};
use p_driver::{CompileOptions, MemHost, compile, format_p_stdin, run_cli};
use p_plean_emit::{EmitOptions, emit_protocol_lean};

const COMMON: &str = "\
type tTimeout = (id: int, why: Reason);
enum Reason { ELAPSED, CANCELLED }
event eStart: int;
event eTimeout: tTimeout;
event eCancel;
const LIMIT = 3;
pure double(n: int): int = n + n;
fun Next(n: int): int { return n + 1; }
machine Timer(user: machine) {
    start state Waiting {
        on eStart do (id: int) {
            if (id < LIMIT) { send user, eTimeout, (id = Next(id), why = ELAPSED); }
            else { send user, eTimeout, (id = id, why = CANCELLED); }
        }
        ignore eCancel;
    }
}
spec Rising observes eTimeout {
    var last: int;
    start state S {
        on eTimeout do (t: tTimeout) {
            assert t.id > last, format(\"{0} after {1}\", t.id, last);
            last = t.id;
        }
    }
}
";

/// `app` declares its own `Timer`, `eStart` and `Reason`.
const APP: &str = "\
event eStart;
enum Reason { ELAPSED }
machine Timer { start state S { on eStart do { } } }
machine Main {
    var timer: common.Timer;
    var got: seq[common.tTimeout];
    start state Init {
        entry {
            timer = new common.Timer(this);
            send timer, common.eStart, common.LIMIT - 1;
            send new Timer(), eStart;
        }
        on common.eTimeout do (t: common.tTimeout) {
            got += (0, t);
            assert t == (id = common.Next(2), why = common.ELAPSED);
            assert t.why != common.Reason.CANCELLED && ELAPSED == Reason.ELAPSED;
            assert common.double(t.id) == 6;
            send timer, common.eCancel;
        }
    }
}
test tc { system { Main, Timer, common.Timer }; main Main; check common.Rising; }
";

/// Files by their folders: `common` and what `app` needs to use it.
fn repository<'a>(common: &'a str, app: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("/repo/common/p.toml", "[project]\nname = \"common\"\n"),
        ("/repo/common/src/Common.p", common),
        (
            "/repo/app/p.toml",
            "[project]\nname = \"app\"\n[dependencies]\ncommon = { path = \"../common\" }\n",
        ),
        ("/repo/app/src/App.p", app),
    ]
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

/// The errors and warnings, each with the text that it is about, and the help.
fn messages(files: &[(&str, &str)]) -> Vec<String> {
    let host = host(files);
    let output = compile(&host, &CompileOptions::default());
    let said = |d: &p_diag::Diagnostic| {
        let place = d.primary_span();
        let place = place.map(|s| output.source_map.file(s.file).slice(s).replace('\n', " "));
        let mut text = d.code.map(|c| format!("{c} ")).unwrap_or_default();
        if let Some(place) = place {
            text += &format!("[{place}] ");
        }
        text += &d.message;
        if let Some(help) = &d.help {
            text += &format!(" ({help})");
        }
        text
    };
    let all = output.diagnostics.iter().chain(&output.lints);
    all.map(said).collect()
}

#[track_caller]
fn assert_messages(files: &[(&str, &str)], expected: &[&str]) {
    assert_eq!(messages(files), expected);
}

#[track_caller]
fn assert_reports(host: &mut MemHost, args: &[&str], rc: i32) -> Vec<CheckReport> {
    let args = [&["check", "--json"], args].concat();
    assert_eq!(p(host, &args), rc, "{}{}", host.stdout, host.stderr);
    let mut document: serde_json::Value = serde_json::from_str(&host.stdout).unwrap();
    serde_json::from_value(document["reports"].take()).unwrap()
}

// ---- Names -------------------------------------------------------------------------------------

#[test]
fn both_projects_can_have_the_same_names() {
    assert_messages(&repository(COMMON, APP), &[]);
    let mut host = host(&repository(COMMON, APP));
    for args in [&["-s", "50"][..], &["--mode", "pex"]] {
        let reports = assert_reports(&mut host, args, 0);
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].project.as_deref(), Some("app"));
        assert_eq!(reports[0].verdict, Verdict::Pass);
    }
}

#[test]
fn an_import_gives_short_names_in_its_file() {
    let app = "\
import common.{eTimeout, tTimeout, ELAPSED, Next, LIMIT, double, Rising};
import common.{Timer};
machine Main {
    var timer: Timer;
    start state Init {
        entry {
            timer = new Timer(this);
            send timer, common.eStart, LIMIT - 1;
        }
        on eTimeout do (t: tTimeout) { assert t == (id = Next(2), why = ELAPSED) && double(1) == 2; }
    }
}
test tc { system { Main, Timer }; main Main; check Rising; }
";
    let mut files = repository(COMMON, app);
    assert_messages(&files, &[]);
    assert_eq!(p(&mut host(&files), &["check", "-s", "20"]), 0);
    // Another file of the same project still writes `common.`.
    files.push(("/repo/app/src/B.p", "fun F(): int { return LIMIT; }\n"));
    let expected = "E0102 [LIMIT] undefined identifier 'LIMIT' (write `common.LIMIT`)";
    assert_messages(&files, &[expected]);
    // The place of the import in the file does not matter.
    let late = "event eA: Reason;\nimport common.{Reason};\n";
    assert_messages(&repository(COMMON, late), &[]);
}

#[test]
fn wrong_imports_are_explained() {
    for (app, expected) in [
        (
            "import comon.{Timer};",
            &["E0102 [comon] unknown project 'comon' (did you mean 'common'?)"][..],
        ),
        (
            "import other.{Timer};",
            &[
                "E0102 [other] unknown project 'other' ('other' is not in the [dependencies] of the \
               p.toml)",
            ],
        ),
        (
            "import common.{Tmer, Nothing};",
            &[
                "E0102 [Tmer] the project 'common' has no 'Tmer' (did you mean 'Timer'?)",
                "E0102 [Nothing] the project 'common' has no 'Nothing'",
            ],
        ),
        (
            "import common.{eStart};\nevent eStart;",
            &[
                "E0101 [eStart] this project has a 'eStart' of its own (write `common.eStart` for \
               the other one)",
            ],
        ),
        (
            "import common.{ELAPSED};\nenum Mine { ELAPSED }",
            &[
                "E0101 [ELAPSED] this project has a 'ELAPSED' of its own (write `common.ELAPSED` \
               for the other one)",
            ],
        ),
        (
            "import common.{Timer, Timer};",
            &["E0101 [Timer] 'Timer' is imported twice"],
        ),
        (
            "import common;",
            &[
                "E0010 [;] expected '.{' after 'import common' (write `import common.{Name};`, or \
               write `common.Name` where you need it)",
            ],
        ),
        (
            "import common.Timer;",
            &[
                "E0010 [;] expected '.{' after 'import common' (write `import common.{Timer};`, or \
               write `common.Timer` where you need it)",
            ],
        ),
    ] {
        assert_messages(&repository(COMMON, app), expected);
    }
}

#[test]
fn the_name_of_a_project_is_taken() {
    let taken = |part: &str| {
        format!(
            "E0101 [{part}] 'common' is another project, so nothing else can have this name (it is \
             in the [dependencies] of the p.toml)"
        )
    };
    for app in [
        "event common;",
        "machine common { start state S { } }",
        "machine M { var common: int; start state S { } }",
        "machine M { start state common { } }",
        "fun F(common: int) { }",
        "fun F() { var common = 5; print format(\"{0}\", common); }",
        "enum Color { common }",
    ] {
        assert_messages(&repository(COMMON, app), &[&taken("common")]);
    }
    // Something new cannot get a name in the other project.
    let new = "event common.eNew;";
    assert_messages(&repository(COMMON, new), &[&taken("common.eNew")]);
    // A field of a record is no name of its own.
    let field = "type In = (a: int);\ntype Row = (common: In);\n\
                 fun F(r: Row): int { return r.common.a; }\n";
    assert_messages(&repository(COMMON, field), &[]);
}

#[test]
fn an_unknown_name_gets_a_hint() {
    for (app, expected) in [
        (
            "machine M { var t: Timer; start state S { } }",
            "E0104 [Timer] undefined type 'Timer' (write `common.Timer`)",
        ),
        (
            "machine M { var t: common.Tmer; start state S { } }",
            "E0104 [common.Tmer] undefined type 'common.Tmer' (did you mean 'common.Timer'?)",
        ),
        (
            "machine M { var t: comon.Timer; start state S { } }",
            "E0104 [comon.Timer] undefined type 'comon.Timer' (did you mean 'common.Timer'?)",
        ),
        (
            "machine M { start state S { defer eTimeout; } }",
            "E0103 [eTimeout] undefined event 'eTimeout' (write `common.eTimeout`)",
        ),
    ] {
        assert_messages(&repository(COMMON, app), &[expected]);
    }
    let common = "\
event eGo: int;
event eStop;
eventset Both = { eGo, eStop };
pure limit(): int;
const top: int;
param size: int;
fun Next(n: int): int { return n + 1; }
machine Worker { start state S { ignore eGo, eStop; } }
module Parts = { Worker };
interface IWorker(int) receives eGo;
spec Small observes eGo { start state S { } }
specs Group = Small;
invariant good: true;
";
    let run = |code: &str| format!("machine Main {{ start state S {{ entry {{ {code} }} }} }}\n");
    let test = |rest: &str| format!("{}test t {{ {rest} }}\n", run(""));
    let system = |rest: &str| test(&format!("system {{ Main }}; main Main; {rest};"));
    for (app, name) in [
        (run("print format(\"{0}\", Next(1));"), "Next"),
        (run("new Worker();"), "Worker"),
        (run("new IWorker(1);"), "IWorker"),
        (run("print format(\"{0}\", size);"), "size"),
        (test("system Parts; main Main;"), "Parts"),
        (test("system { Main }; main Worker;"), "Worker"),
        (test("system { Worker }; main Main;"), "Worker"),
        (system("check Small"), "Small"),
        (system("check Group"), "Group"),
        (system("expect violation good"), "good"),
        (system("define limit() = 3"), "limit"),
        (system("define top = 3"), "top"),
        ("spec S observes Both { start state X { } }".into(), "Both"),
        ("Proof { prove good; }".into(), "good"),
        ("invariant i: limit() > 3;".into(), "limit"),
    ] {
        let found = messages(&repository(common, &app));
        let help = format!("(write `common.{name}`)");
        assert!(found[0].contains(&format!("[{name}]")), "{app}: {found:?}");
        assert!(found[0].ends_with(&help), "{app}: {found:?}");
        // With the full name or an import, the same program has no error, or none about this.
        let import = format!("import common.{{{name}}};\n{app}");
        let found = messages(&repository(common, &import));
        assert!(
            !found.iter().any(|m| m.contains("write `")),
            "{import}: {found:?}"
        );
    }
    // The name exists, but there is something else wrong with it.
    for wrong in [
        run("Worker();"),
        run("new Worker(); eGo(1);"),
        test("system replace Worker with Main in { Main }; main Main;"),
    ] {
        let app = format!("import common.{{Worker, eGo}};\n{wrong}");
        let found = messages(&repository(common, &app));
        assert!(found[0].starts_with("E010"), "{app}: {found:?}");
        assert!(!found[0].contains("common"), "{app}: {found:?}");
    }
    // Names inside of the other project get hints without its name.
    let wrong = "event eGo;\nmachine M { start state S { on eGa do { } } }\n";
    assert_messages(
        &repository(wrong, "event eApp;"),
        &["E0103 [eGa] undefined event 'eGa' (did you mean 'eGo'?)"],
    );
}

/// `app` uses `lib`, and `lib` uses `base`.
fn chain<'a>(base: &'a str, lib: &'a str, app: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("/repo/base/p.toml", "[project]\nname = \"base\"\n"),
        ("/repo/base/src/Base.p", base),
        (
            "/repo/lib/p.toml",
            "[project]\nname = \"lib\"\n[dependencies]\nbase = { path = \"../base\" }\n",
        ),
        ("/repo/lib/src/Lib.p", lib),
        (
            "/repo/app/p.toml",
            "[project]\nname = \"app\"\n[dependencies]\nlib = { path = \"../lib\" }\n",
        ),
        ("/repo/app/src/App.p", app),
    ]
}

const BASE: &str = "event eTick: int;\ntype Count = int;\nfun One(): Count { return 1; }\n";

const LIB: &str = "\
import base.{eTick};
type Count = base.Count;
event eTick2: Count;
machine Ticker(user: machine) {
    start state S { entry { send user, eTick, base.One(); send user, eTick2, 2; } }
}
";

#[test]
fn only_listed_projects_are_visible() {
    let app = "machine Main { start state S { on base.eTick do (n: int) { } } }\n";
    assert_messages(
        &chain(BASE, LIB, app),
        &[
            "E0103 [base.eTick] undefined event 'base.eTick' ('base' is not in the [dependencies] \
           of the p.toml)",
        ],
    );
    // An import is for one file, so `lib` does not pass the name on.
    let through = "machine Main { start state S { on lib.eTick do (n: int) { } } }\n";
    assert_messages(
        &chain(BASE, LIB, through),
        &["E0103 [lib.eTick] undefined event 'lib.eTick' (did you mean 'lib.eTick2'?)"],
    );
    let uses = "\
machine Main {
    start state S {
        entry { new lib.Ticker(this); }
        on base.eTick do (n: lib.Count) { assert n == base.One(); }
        on lib.eTick2 do (n: base.Count) { assert n == 2; }
    }
}
test tc { system { Main, lib.Ticker }; main Main; }
";
    let mut files = chain(BASE, LIB, uses);
    files[4].1 = "[project]\nname = \"app\"\n[dependencies]\nlib = { path = \"../lib\" }\n\
                  base = { path = \"../base\" }\n";
    // Both ways lead to the same project, so there is one `eTick`.
    assert_messages(&files, &[]);
    assert_eq!(p(&mut host(&files), &["check", "-s", "20"]), 0);
}

// ---- Which files count ---------------------------------------------------------------------------

#[test]
fn users_get_src_and_spec_but_no_tests() {
    let app = "event eA: common.InSrc;\nevent eB: common.InSpec;\nevent eC: common.InTest;\n";
    let mut files = repository("type InSrc = int;\n", app);
    files.push(("/repo/common/spec/deep/Spec.p", "type InSpec = int;\n"));
    // A mistake in a test of the other project is not even seen.
    files.push((
        "/repo/common/test/Test.p",
        "type InTest = int; what is this",
    ));
    assert_messages(
        &files,
        &["E0104 [common.InTest] undefined type 'common.InTest'"],
    );
}

#[test]
fn nothing_but_tests_uses_the_names_of_tests() {
    let shared = "event eUsed: InTest;\n";
    let mut files = repository(COMMON, shared);
    files.push((
        "/repo/app/test/T.p",
        "type InTest = int;\nevent eTest: InTest;\n",
    ));
    files.push(("/repo/app/test/U.p", "event eOther: InTest;\n"));
    let expected = "E0112 [InTest] this name is declared in test/ (other projects use src/ and \
                    spec/ without test/; move the declaration)";
    assert_messages(&files, &[expected]);
    // The same in a `spec/` folder, and tests can use everything.
    files[3].1 = "type Own = int;\n";
    files.push((
        "/repo/app/spec/S.p",
        "spec S observes eTest { start state A { } }\n",
    ));
    files.push(("/repo/app/test/V.p", "event eOwn: Own;\n"));
    let found = messages(&files);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("E0112 [eTest]"), "{found:?}");
}

#[test]
fn what_checks_the_other_project_is_left_out() {
    let common = "\
event eA;
machine M { start state S { entry { send this, eA; } on eA do { } } }
spec Fails observes eA { start state S { on eA do { assert false; } } }
invariant alwaysOne: exists (m: M) :: true;
invariant wrong: forall (m: M) :: false;
axiom fine: 1 < 2;
reachable never: forall (m: M) :: false;
test tcCommon { system { M }; main M; check Fails; }
implementation Impl [main=M]: { M };
";
    let app = "machine Main { start state S { entry { new common.M(); } } }
test tcApp { system { common.M }; main Main; }
";
    let mut host = host(&repository(common, app));
    let reports = assert_reports(&mut host, &["-s", "3"], 0);
    let names: Vec<_> = reports.iter().map(|r| r.test_case.as_str()).collect();
    assert_eq!(names, ["tcApp"]);
    assert_eq!(p(&mut host, &["check", "--list-tests"]), 0);
    assert!(!host.stdout.contains("tcCommon"), "{}", host.stdout);
    // The invariants say something about the machines, whoever uses them.
    let reports = assert_reports(&mut host, &["-s", "3", "--invariants"], 1);
    let bug = reports[0].bug.as_ref().expect("a violated invariant");
    assert!(bug.message.contains("'common.wrong'"), "{}", bug.message);
    let properties: Vec<_> = reports[0].properties.iter().map(|p| &*p.name).collect();
    assert!(properties.contains(&"common.fine"), "{properties:?}");
    assert!(
        !properties.iter().any(|name| name.contains("never")),
        "{properties:?}"
    );
}

/// `app` cannot do anything about them, and they are errors in `common`.
#[test]
fn mistakes_in_what_does_not_count_are_not_shown() {
    let app = "machine Main { start state S { entry { new common.M(); } } }\n";
    let machine = "machine M { start state S { } }\n";
    for wrong in [
        "test tc { system { Missing }; main M; }",
        "implementation Impl [main=Missing]: { M };",
        "reachable r: missing > 1;",
        "Proof { prove missing; }",
    ] {
        let common = format!("{machine}{wrong}\n");
        assert_messages(&repository(&common, app), &[]);
        let mut host = host(&repository(&common, app));
        host.cwd = "/repo/common".to_string();
        assert_eq!(p(&mut host, &["compile"]), 1, "{wrong}");
    }
    // Mistakes in what counts are shown.
    let wrong = "invariant i: missing > 1;\n";
    let found = messages(&repository(&(machine.to_string() + wrong), app));
    assert!(found[0].starts_with("E0102 [missing]"), "{found:?}");
}

/// A test names what it wants from the other project.
#[test]
fn a_test_can_use_specs_modules_and_definitions_of_another_project() {
    let common = "\
event eGo: int;
pure limit(): int;
const top: int;
machine Abstract { start state S { on eGo do (n: int) { } } }
machine Concrete { start state S { on eGo do (n: int) { assert n <= limit() && n <= top; } } }
module Parts = { Abstract };
spec Small observes eGo { start state S { on eGo do (n: int) { assert n < 5, \"too large\"; } } }
spec Positive observes eGo { start state S { on eGo do (n: int) { assert n > 0; } } }
specs Both = Small, Positive;
invariant noTen: forall (e: eGo) :: e.payload != 10;
";
    let app = |test: &str| {
        format!(
            "machine Main(n: int) {{ start state S {{ entry {{ send new common.Abstract(), \
             common.eGo, n; }} }} }}\n{test}\n"
        )
    };
    for (test, passes) in [
        (
            "test t { system common.Parts; main Main(3); check common.Both; }",
            true,
        ),
        (
            "test t { system common.Parts; main Main(-3); check common.Both; }",
            false,
        ),
        (
            "test t { system common.Parts; main Main(7); check common.Positive; }",
            true,
        ),
        (
            "test t { system common.Parts; main Main(7); check common.Small; \
             expect violation common.Small; }",
            true,
        ),
        (
            "test t { system common.Parts; main Main(10); expect violation common.noTen; }",
            true,
        ),
        (
            "test t { system replace common.Abstract with common.Concrete in common.Parts; \
             main Main(4); define common.limit() = 4; define common.top = 9; }",
            true,
        ),
        (
            "test t { system replace common.Abstract with common.Concrete in common.Parts; \
             main Main(5); define common.limit() = 4; define common.top = 9; }",
            false,
        ),
    ] {
        let app = app(test);
        let mut host = host(&repository(common, &app));
        let rc = p(&mut host, &["check", "-s", "5"]);
        assert_eq!(
            rc,
            i32::from(!passes),
            "{test}\n{}{}",
            host.stdout,
            host.stderr
        );
    }
}

/// The tests of `common` are there to find mistakes in `common`.
#[test]
fn mutation_testing_changes_only_the_own_project() {
    let app = "machine Main { start state S { entry { send new common.M(), common.eGo, 1; } } }
test tc { system { common.M }; main Main; }
";
    let mutants = |handler: &str| {
        let common = format!(
            "event eGo: int;\nfun F(n: int): int {{ return n + 1; }}\n\
             machine M {{ start state S {{ on eGo do (n: int) {{ {handler} }} }} }}\n"
        );
        let mut host = host(&repository(&common, app));
        p(&mut host, &["check", "--mutation", "--json"]);
        let said: serde_json::Value = serde_json::from_str(&host.stdout).unwrap();
        said["reports"][0]["total_mutants"]
            .as_u64()
            .expect("a number of mutants")
    };
    let own = mutants("");
    assert!(own > 0);
    assert_eq!(mutants("if (F(n) > 1) { send this, halt; }"), own);
}

/// The names in the condition of a test, where the test can have a parameter with such a name.
#[test]
fn the_parameters_of_a_test() {
    let common = "param size: int;\nconst most = 2;\nfun Next(n: int): int { return n + 1; }\n";
    let tests = |rest: &str| {
        let app = format!("{rest}\nmachine Main {{ start state S {{ }} }}\n");
        let mut host = host(&repository(common, &app));
        let rc = p(&mut host, &["check", "--list-tests"]);
        assert_eq!(rc, 0, "{rest}: {}{}", host.stdout, host.stderr);
        host.stdout.lines().map(str::to_string).collect::<Vec<_>>()
    };
    let block = "{ system { Main }; main Main; }";
    let own = "import common.{Next};\ntest t(Next: int in [1, 2, 3]) where Next > common.most";
    assert_eq!(tests(&format!("{own} {block}")), ["t_Next_3"]);
    let old = "test param (common.size in [1, 2, 3]) assume (!(common.size == 1 || \
               common.size > common.most)) t [main=Main]: { Main };";
    assert_eq!(tests(old), ["t_common.size_2"]);
    let short = old.replace("common.", "");
    let short = format!("import common.{{size, most}};\n{short}");
    assert_eq!(tests(&short), ["t_common.size_2"]);
    // The parameter also goes to the driver.
    let driver = "import common.{Next};\nmachine Driver(n: int) { start state S { entry { assert n == 3; } } }\n\
                  test t(Next: int in [2, 3]) where !(Next < 3) { system { Driver }; main Driver(Next); }";
    let mut host = host(&repository(common, driver));
    assert_eq!(
        p(&mut host, &["check", "-s", "3"]),
        0,
        "{}{}",
        host.stdout,
        host.stderr
    );
    let taken = "import common.{size};\ntest t(size: int in [1]) { system { Main }; main Main; }";
    let app = format!("{taken}\nmachine Main {{ start state S {{ }} }}\n");
    let found = messages(&repository(common, &app));
    let expected =
        "E0101 [size] test parameter 'size' conflicts with global param of the same name";
    assert_eq!(found, [expected]);
}

/// Specs run in a test that checks them. A program without a test runs all its own.
#[test]
fn specs_of_another_project_do_not_run_by_themselves() {
    let common =
        "event eA;\nspec Never observes eA { start state S { on eA do { assert false; } } }\n";
    let app =
        "machine Main { start state S { entry { send this, common.eA; } on common.eA do { } } }\n";
    let mut host = host(&repository(common, app));
    assert_eq!(p(&mut host, &["check", "-s", "3"]), 0, "{}", host.stdout);
}

#[test]
fn a_warning_about_another_project_is_not_shown() {
    let unused = "\
event eNever;
machine M { start state S { on eNever do { } } }
test tcCommon { system { M }; main M; }
";
    let app = "machine Main { start state S { entry { new common.M(); } } }
test tc { system { common.M }; main Main; }
";
    assert_messages(&repository(unused, app), &[]);
    // `common` itself has it.
    let mut host = host(&repository(unused, app));
    host.cwd = "/repo/common".to_string();
    assert_eq!(p(&mut host, &["compile", "--json"]), 0);
    assert!(host.stdout.contains("'eNever'"), "{}", host.stdout);
}

/// A warning about specs is about those of the project itself.
#[test]
fn nobody_has_to_check_the_specs_of_another_project() {
    let common = "event eA;\nspec One observes eA { start state S { } }\n\
                  spec Two observes eA { start state S { } }\n";
    let app = "machine Main { start state S { entry { announce common.eA; } } }\n\
               test tcNone { system { Main }; main Main; }\n";
    let with_check = "test tcOne { system { Main }; main Main; check common.One; }\n";
    assert_messages(&repository(common, app), &[]);
    // `common.Two` is in no test. That would be a warning about a spec of `app`.
    assert_messages(&repository(common, &(app.to_string() + with_check)), &[]);
    let own = "spec Own observes common.eA { start state S { } }\n";
    let found = messages(&repository(common, &[app, own].concat()));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("test 'tcNone' checks no spec"),
        "{found:?}"
    );
    let found = messages(&repository(common, &[app, own, with_check].concat()));
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found[0].contains("test 'tcNone' checks no spec"),
        "{found:?}"
    );
    assert!(found[1].contains("no test checks spec 'Own'"), "{found:?}");
}

// ---- The projects themselves -------------------------------------------------------------------

#[test]
fn wrong_dependencies_are_explained() {
    let with = |dependency: &str, more: &[(&'static str, &str)]| {
        let toml = format!("[project]\nname = \"app\"\n[dependencies]\n{dependency}\n");
        let mut files = repository("type T = int;", "event eA;");
        files[2].1 = &toml;
        files.extend(more.iter().map(|&(path, text)| (path, text)));
        messages(&files)
    };
    let one = |dependency: &str, expected: &str| {
        assert_eq!(with(dependency, &[]), [expected], "{dependency}");
    };
    one(
        "common = { path = \"../comon\" }",
        "P0002 [\"../comon\"] no p.toml in '/repo/comon'",
    );
    one(
        "common = { path = \"/repo/common\" }",
        "P0007 [\"/repo/common\"] '/repo/common' is only right on this computer (write the path \
         from the folder of this file, such as `../common`)",
    );
    one(
        "timer = { path = \"../common\" }",
        "P0007 [timer] the project in '../common' is called 'common' (write `common = { path = \
         \"../common\" }`)",
    );
    one(
        "app = { path = \".\" }",
        "P0007 [app] the project 'app' depends on itself",
    );
    let a = "[project]\nname = \"a\"\n[dependencies]\nb = { path = \"../b\" }\n";
    let b = "[project]\nname = \"b\"\n[dependencies]\na = { path = \"../a\" }\n";
    let cycle = [
        ("/repo/a/p.toml", a),
        ("/repo/a/src/A.p", ""),
        ("/repo/b/p.toml", b),
        ("/repo/b/src/B.p", ""),
    ];
    assert_eq!(
        with("a = { path = \"../a\" }", &cycle),
        [
            "P0007 [a] these projects depend on each other: a -> b -> a (move what both need into a \
          third project)"
        ]
    );
    let empty = [("/repo/empty/p.toml", "[project]\nname = \"empty\"\n")];
    assert_eq!(
        with("empty = { path = \"../empty\" }", &empty),
        ["P0007 [empty] the project 'empty' has no .p file in src/ or spec/"]
    );
    let list = [("/repo/all/p.toml", "[workspace]\nprojects = [\"x\"]\n")];
    assert_eq!(
        with("all = { path = \"../all\" }", &list),
        [
            "P0002 '/repo/all/p.toml' only lists other projects (check them all with `p check --all`, \
          or name the folder of one of them)"
        ]
    );
    let broken = [("/repo/broken/p.toml", "[project]\nname = 5\n")];
    assert_eq!(
        with("broken = { path = \"../broken\" }", &broken),
        ["P0005 [5] 'name' has to be a text in quotes"]
    );
    // `other` lists a second project that is called `common`.
    let other =
        "[project]\nname = \"other\"\n[dependencies]\ncommon = { path = \"../more/common\" }\n";
    let same = [
        ("/repo/other/p.toml", other),
        ("/repo/other/src/O.p", ""),
        ("/repo/more/common/p.toml", "[project]\nname = \"common\"\n"),
        ("/repo/more/common/src/C.p", ""),
    ];
    let both = "common = { path = \"../common\" }\nother = { path = \"../other\" }";
    assert_eq!(
        with(both, &same),
        [
            "P0007 [common] two projects have the name 'common': '/repo/common' and \
          '/repo/more/common'"
        ]
    );
    let word = [
        ("/repo/state/p.toml", "[project]\nname = \"state\"\n"),
        ("/repo/state/src/S.p", ""),
    ];
    assert_eq!(
        with("state = { path = \"../state\" }", &word),
        ["P0005 [\"state\"] 'state' is a word of P, so it cannot be the name of a project"]
    );
    for folder in ["src", "spec", "test"] {
        let toml = format!("/repo/app/{folder}/in/p.toml");
        let file = format!("/repo/app/{folder}/in/src/In.p");
        let list = |name: &str| format!("{name} = {{ path = \"{folder}/in\" }}");
        let inside = |line: &str| {
            let app = format!("[project]\nname = \"app\"\n[dependencies]\n{line}\n");
            messages(&[
                ("/repo/app/p.toml", &app),
                ("/repo/app/src/App.p", "event eA;"),
                (&toml, "[project]\nname = \"in\"\n"),
                (&file, ""),
            ])
        };
        let expected = format!(
            "P0007 [other] the project in '{folder}/in' is called 'in' (write `{}`)",
            list("in")
        );
        assert_eq!(inside(&list("other")), [expected]);
        let expected = format!(
            "P0007 [in] '{file}' belongs to 'in' and to another project (put the folders of \
             projects next to each other)"
        );
        assert_eq!(inside(&list("in")), [expected]);
    }
}

#[test]
fn rust_code_of_another_project_is_refused() {
    let mut files = repository("type T = int;\n", "event eA: common.T;\n");
    files.push(("/repo/common/foreign/hash.rs", "pub fn hash() {}\n"));
    assert_messages(
        &files,
        &[
            "P0007 [common] the project 'common' has Rust code: '/repo/common/foreign/hash.rs' (Rust \
           code only works in the project itself, not in a dependency)",
        ],
    );
    let mut host = host(&files);
    assert_eq!(
        p(&mut host, &["compile", "--ignore-foreign-files"]),
        0,
        "{}",
        host.stderr
    );
    host.cwd = "/repo/common".to_string();
    assert_eq!(p(&mut host, &["compile"]), 0, "{}", host.stderr);
}

#[test]
fn the_settings_of_another_project_do_not_count() {
    let app = "machine Main { start state S { } }\ntest tc { system { Main }; main Main; }\n";
    let mut files = repository("type T = int;\n", app);
    files[0].1 = "[project]\nname = \"common\"\n[check]\nschedules = 7\n";
    let reports = assert_reports(&mut host(&files), &["--seed", "1"], 0);
    assert_ne!(reports[0].schedules_explored, 7);
    files[2].1 = "[project]\nname = \"app\"\n[dependencies]\ncommon = { path = \"../common\" }\n\
                  [check]\nschedules = 3\n";
    let reports = assert_reports(&mut host(&files), &["--seed", "1"], 0);
    assert_eq!(reports[0].schedules_explored, 3);
}

#[test]
fn all_projects_of_a_repository_can_use_each_other() {
    let common = "machine M { start state S { } }\ntest tcCommon { system { M }; main M; }\n";
    let app = "machine Main { start state S { entry { new common.M(); } } }
test tcApp { system { common.M }; main Main; }
";
    let mut files = repository(common, app);
    files.push((
        "/repo/p.toml",
        "[workspace]\nprojects = [\"common\", \"app\"]\n",
    ));
    let mut host = host(&files);
    host.cwd = "/repo".to_string();
    let reports = assert_reports(&mut host, &["--all", "-s", "3"], 0);
    let names: Vec<_> = (reports.iter())
        .map(|r| (r.project.as_deref().unwrap(), r.test_case.as_str()))
        .collect();
    assert_eq!(names, [("common", "tcCommon"), ("app", "tcApp")]);
}

// ---- Other commands ----------------------------------------------------------------------------

#[test]
fn a_trace_has_the_full_names() {
    let app = "machine Main {
    start state S {
        entry { send new common.Timer(this), common.eStart, 1; }
        on common.eTimeout do (t: common.tTimeout) { assert t.why == common.CANCELLED; }
    }
}
test tc { system { Main, common.Timer }; main Main; }
";
    let mut host = host(&repository(COMMON, app));
    let reports = assert_reports(&mut host, &["-s", "3", "--seed", "1"], 1);
    let bug = reports[0].bug.as_ref().expect("a failed assert");
    let trace = serde_json::to_string(bug).unwrap();
    for name in ["common.Timer(", "common.eStart", "common.eTimeout"] {
        assert!(trace.contains(name), "{name}: {trace}");
    }
    assert!(!trace.contains("app."), "{trace}");
}

#[test]
fn formatting_keeps_to_the_own_project() {
    let common = "type   Row = (a: int);\n";
    let app = "import common . { Row } ;\nfun F(x: any): int {\nreturn (x as common.Row).a;\n}\n\
               fun G(x: any): common.Row { return x as common.Row; }\n";
    let formatted = "import common.{Row};\n\nfun F(x: any): int {\n    return (x as common.Row).a;\n}\n\
                     \nfun G(x: any): common.Row {\n    return x as common.Row;\n}\n";
    let mut host = host(&repository(common, app));
    assert_eq!(p(&mut host, &["fmt"]), 0, "{}", host.stderr);
    assert_eq!(host.files["/repo/app/src/App.p"], formatted);
    assert_eq!(host.files["/repo/common/src/Common.p"], common);
    assert_eq!(p(&mut host, &["fmt", "--check"]), 0, "{}", host.stderr);
    // A file belongs to the project that it is in, wherever the command runs.
    host.cwd = "/".to_string();
    host.add_file("/repo/app/src/App.p", app);
    host.add_file("/repo/app/test/T.p", app);
    let files = ["/repo/app/src/App.p", "/repo/app/test/T.p"];
    let rc = p(&mut host, &["fmt", files[0], files[1]]);
    assert_eq!(rc, 0, "{}", host.stderr);
    assert_eq!(files.map(|file| &*host.files[file]), [formatted; 2]);
    // In a file outside of `src/`, `spec/` and `test/`, `Row.a` is a field.
    let loose = "fun F(x: any): int {\n    return (x as common).Row;\n}\n";
    host.add_file(
        "/repo/app/notes/L.p",
        "fun F(x: any): int { return x as common.Row; }",
    );
    assert_eq!(
        p(&mut host, &["fmt", "/repo/app/notes/L.p"]),
        0,
        "{}",
        host.stderr
    );
    assert_eq!(host.files["/repo/app/notes/L.p"], loose);
    // Without the names of the projects, formatting could change the meaning.
    host.add_file("/repo/app/p.toml", "[project]\nname = 5\n");
    assert_eq!(p(&mut host, &["fmt", "/repo/app/src/App.p"]), 1);
    assert!(
        host.stderr.contains("'name' has to be a text"),
        "{}",
        host.stderr
    );
}

/// An editor sends its text to `p fmt --stdin`, which has the project of the current folder.
#[test]
fn formatting_text_without_a_file() {
    let text = "fun F(x: any): common.Row { return x as common.Row; }\n";
    let formatted = "fun F(x: any): common.Row {\n    return x as common.Row;\n}\n";
    let mut host = host(&repository("type Row = int;\n", ""));
    host.cwd = "/repo/app/src".to_string();
    assert_eq!(format_p_stdin(text, &["--stdin".to_string()], &mut host), 0);
    assert_eq!(host.stdout, formatted);
    host.add_file("/repo/app/p.toml", "[project]\nname = 5\n");
    assert_eq!(format_p_stdin(text, &["--stdin".to_string()], &mut host), 1);
    assert!(
        host.stderr.contains("'name' has to be a text"),
        "{}",
        host.stderr
    );
    // Without a project, there is nothing to ask.
    host.cwd = "/".to_string();
    host.stdout.clear();
    let text = "event  eA ;\n";
    assert_eq!(format_p_stdin(text, &["--stdin".to_string()], &mut host), 0);
    assert_eq!(host.stdout, "event eA;\n");
}

/// Exported code has `_` where P has `.`, also next to an own name that looks like this.
#[test]
fn exported_names_are_identifiers() {
    let common = "machine Timer { start state S { } }\npure double(n: int): int = n + n;\n";
    let app = "machine common_Timer { start state S { entry { new common.Timer(); } } }
fun common_double(n: int): int { return common.double(n); }
machine Main { start state S { entry { new common_Timer(); assert common_double(1) == 2; } } }
test tc { system { common_Timer, common.Timer }; main Main; }
";
    let mut host = host(&repository(common, app));
    assert_eq!(
        p(&mut host, &["export", "--rust", "-o", "/out"]),
        0,
        "{}",
        host.stderr
    );
    let machines = &host.files["/out/src/machines.rs"];
    for name in ["pub struct Common_Timer {", "pub struct Common_Timer_1 {"] {
        assert_eq!(machines.matches(name).count(), 1, "{name}");
    }
    // Lean proofs use the names, so none of them gets a number.
    let lean = |host: &MemHost| {
        let output = compile(host, &CompileOptions::default());
        let core = output.core_ir.expect("the program has no errors");
        let lean = emit_protocol_lean(&output.source_map, &core, &EmitOptions::default());
        let errors = lean.diagnostics.into_iter().map(|d| d.message);
        (errors.collect::<Vec<_>>(), lean.protocol_lean)
    };
    let expected = [
        "'common.Timer' and 'common_Timer' have the same name in Lean",
        "'common_double' and 'common.double' have the same name in Lean",
    ];
    let (mut errors, _) = lean(&host);
    errors.retain(|e| e.contains("same name"));
    errors.sort();
    assert_eq!(errors, expected);
    let app = "machine Main { start state S { entry { new common.Timer(); } } }
invariant small: common.double(1) == 2;
test tc { system { common.Timer }; main Main; }
";
    host.add_file("/repo/app/src/App.p", app);
    // Functions of two machines can have the same name.
    let two = "machine A { start state S { } fun F() { } }
machine B { start state S { } fun F() { } }
";
    host.add_file("/repo/app/src/Two.p", two);
    let (errors, lean) = lean(&host);
    assert_eq!(errors, [""; 0]);
    for part in [
        "machine common_Timer {",
        "function common_double (n : Int)",
        "(common_double 1)",
    ] {
        assert!(lean.contains(part), "{part}: {lean}");
    }
}
