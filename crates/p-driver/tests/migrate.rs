//! `p migrate`: which files it writes, and what it says. What becomes of each old form is tested in
//! `p-migrate`, and that a model still does the same in `p-test-harness`.

use p_driver::{Host, MemHost, run_cli};

const OLD: &str = "event e;\nmachine Main { start state S { on null do { } ignore e; } }\n\
                   test tc [main=Main]: { Main };\n";
const NEW: &str = "event e;\nmachine Main [buffer = queue] { start state S { on idle do { } ignore \
                   e; } }\ntest tc {\n  system { Main };\n  main Main;\n}\n";

fn host(files: &[(&str, &str)]) -> MemHost {
    let mut host = MemHost::new();
    host.cwd = "/repo/app".to_string();
    for (path, text) in files {
        host.add_file(path, *text);
    }
    host
}

/// Runs `p migrate`. Returns the exit code and what it printed, without the current folder.
fn migrate(host: &mut MemHost, args: &[&str]) -> (i32, String, String) {
    host.stdout.clear();
    host.stderr.clear();
    let args = ["migrate"].iter().chain(args).map(|a| a.to_string());
    let rc = run_cli(args, host);
    let short = |text: &str| text.replace("/repo/app/", "");
    (rc, short(&host.stdout), short(&host.stderr))
}

fn text<'a>(host: &'a MemHost, path: &str) -> &'a str {
    &host.files[path]
}

#[test]
fn a_file_is_rewritten_in_place() {
    let mut host = host(&[("M.p", OLD), ("Other.p", OLD)]);
    let (rc, out, err) = migrate(&mut host, &["M.p"]);
    assert_eq!((rc, &*out, &*err), (0, "M.p\nRewrote 1 file\n", ""));
    assert_eq!(text(&host, "/repo/app/M.p"), NEW);
    assert_eq!(text(&host, "/repo/app/Other.p"), OLD);

    let (rc, out, err) = migrate(&mut host, &["M.p"]);
    assert_eq!((rc, &*out, &*err), (0, "Nothing to rewrite\n", ""));
    assert_eq!(text(&host, "/repo/app/M.p"), NEW);
}

#[test]
fn the_default_buffer_can_stay() {
    let mut host = host(&[("M.p", OLD)]);
    let (rc, ..) = migrate(&mut host, &["--default-buffer", "-pf", "M.p"]);
    assert_eq!(rc, 0);
    assert_eq!(
        text(&host, "/repo/app/M.p"),
        NEW.replace(" [buffer = queue]", "")
    );
}

#[test]
fn check_writes_nothing() {
    let mut host = host(&[("M.p", OLD), ("N.p", "event n;\n")]);
    let (rc, out, _) = migrate(&mut host, &["M.p", "--check", "N.p"]);
    let said = "M.p is in the syntax of P 3\n1 file would change\n";
    assert_eq!((rc, &*out), (1, said));
    assert_eq!(text(&host, "/repo/app/M.p"), OLD);
    let (rc, out, _) = migrate(&mut host, &["N.p", "--check"]);
    assert_eq!((rc, &*out), (0, "Nothing to rewrite\n"));
}

const PPROJ: &str = "<Project><ProjectName>App</ProjectName><InputFiles><PFile>./PSrc/</PFile>\
                     </InputFiles><IncludeProject>../common/Common.pproj</IncludeProject></Project>";
const COMMON: &str = "<Project><ProjectName>Common</ProjectName><InputFiles><PFile>./PSrc/</PFile>\
                      </InputFiles></Project>";

#[test]
fn a_pproj_is_migrated_with_all_that_it_includes() {
    let user = "machine Main { start state S { entry { var c: seq[int]; c += (0, sizeof(c)); send \
                this, eTick, (c,); } ignore eTick; } }\n";
    let mut host = host(&[
        ("App.pproj", PPROJ),
        ("PSrc/M.p", user),
        ("../common/Common.pproj", COMMON),
        ("../common/PSrc/C.p", "event eTick: (seq[int]);\n"),
    ]);
    let (rc, out, err) = migrate(&mut host, &["App.pproj"]);
    let said = "PSrc/M.p\n/repo/common/PSrc/C.p\nRewrote 2 files\n";
    assert_eq!((rc, &*out), (0, said));
    let hint = "warning: this also changes '/repo/common/Common.pproj'\n  = help: if other projects \
                include it too, undo this and name them all in one command: `p migrate A.pproj \
                B.pproj`\n";
    assert_eq!(err, hint);
    let new = "machine Main [buffer = queue] { start state S { entry { var c: seq[int]; \
               c.insert(0, c.size()); send this, eTick, c; } ignore eTick; } }\n";
    assert_eq!(text(&host, "/repo/app/PSrc/M.p"), new);
    assert_eq!(
        text(&host, "/repo/common/PSrc/C.p"),
        "event eTick: seq[int];\n"
    );
}

/// Two projects that include `common`, with these machines.
fn two_projects(a: &str, b: &str, common: &str) -> MemHost {
    host(&[
        ("App.pproj", PPROJ),
        ("PSrc/M.p", a),
        ("../b/B.pproj", &PPROJ.replace("App", "B")),
        ("../b/PSrc/M.p", b),
        ("../common/Common.pproj", COMMON),
        ("../common/PSrc/C.p", common),
    ])
}

#[test]
fn projects_that_share_files_are_migrated_together() {
    let common = "event eTick: seq[int];\n\
                  machine Clock { start state S { entry { print format(\"{0}\", 1); } } }\n";
    let main = |code: &str| {
        format!(
            "machine Main {{ start state S {{ entry {{ var m: machine; m = this; {code} }} }} }}\n"
        )
    };
    let (a, b) = (main("send m, halt;"), main("m = null;"));
    let mut host = two_projects(&a, &b, common);
    let (rc, out, err) = migrate(&mut host, &["App.pproj", "../b"]);
    let said = "PSrc/M.p\n/repo/b/PSrc/M.p\n/repo/common/PSrc/C.p\nRewrote 3 files; 1 place needs a \
                person\n";
    assert_eq!((rc, &*out), (0, said), "{err}");
    assert_eq!(err.matches("warning").count(), 1, "{err}");
    // Only `App` halts machines, but `Clock` is a part of both.
    let queue = |text: &str| text.contains(" [buffer = queue] {");
    for path in ["app", "b", "common"].map(|p| format!("/repo/{p}/PSrc")) {
        let file = if path.contains("common") {
            "C.p"
        } else {
            "M.p"
        };
        assert!(queue(text(&host, &format!("{path}/{file}"))), "{path}");
    }
    let (rc, out, _) = migrate(
        &mut host,
        &["-pp", "App.pproj", "--pproj", "../b", "--check"],
    );
    assert_eq!(
        (rc, &*out),
        (0, "Nothing to rewrite; 1 place needs a person\n")
    );
}

#[test]
fn what_projects_share_has_to_become_the_same() {
    let common = "fun all(s: seq[int]): int { var n: int; var i: int; n = 0; foreach (i in s) { n = n \
                  + i; } i = 1; return i; }\n";
    let a = "machine Main { start state S { entry { all([1]); } } }\n";
    let b = "machine Main { var i_2: int; start state S { entry { all([1]); } } }\n";
    let mut host = two_projects(a, b, common);
    let (rc, out, err) = migrate(&mut host, &["App.pproj", "../b/B.pproj"]);
    assert_eq!((rc, &*out), (1, ""));
    let said = "error: '/repo/common/PSrc/C.p' would have to become something else for 'App.pproj' \
                than for '../b/B.pproj'\n";
    assert_eq!(err, said);
    assert_eq!(text(&host, "/repo/common/PSrc/C.p"), common);

    // `x += (1)` only changes for a set.
    let common = "fun next(x: tSum): tSum { x += (1); return x; }\n";
    let [a, b] = ["set[int]", "int"]
        .map(|ty| format!("type tSum = {ty};\nmachine Main {{ start state S {{ }} }}\n"));
    let projects = ["App.pproj", "../b/B.pproj"];
    for (mut host, [with_set, with_int]) in [
        (two_projects(&a, &b, common), projects),
        (two_projects(&b, &a, common), [projects[1], projects[0]]),
    ] {
        let (rc, out, err) = migrate(&mut host, &projects);
        let said = format!(
            "error: '/repo/common/PSrc/C.p' would have to become something else for '{with_set}' \
             than for '{with_int}'\n"
        );
        assert_eq!((rc, out, err), (1, String::new(), said));
    }
}

#[test]
fn a_dependency_is_not_changed() {
    let toml = "[project]\nname = \"app\"\n[dependencies]\ncommon = { path = \"../common\" }\n";
    let user = "machine Main { start state S { entry { var s: common.tAll; s += (sizeof(common.all()), 1); } \
         } }\n";
    let all =
        "type tAll = seq[int];\nfun all(): seq[int] { var s: seq[int]; s += (0, 1); return s; }\n";
    let mut host = host(&[
        ("p.toml", toml),
        ("src/M.p", user),
        ("test/T.p", "test tc [main=Main]: { Main };\n"),
        ("../common/p.toml", "[project]\nname = \"common\"\n"),
        ("../common/src/C.p", all),
    ]);
    let (rc, out, err) = migrate(&mut host, &[]);
    let said = "src/M.p\ntest/T.p\nRewrote 2 files\n";
    assert_eq!((rc, &*out, &*err), (0, said, ""));
    assert_eq!(text(&host, "/repo/common/src/C.p"), all);
    assert!(text(&host, "/repo/app/src/M.p").contains("s.insert(common.all().size(), 1);"));
    // It is a project of its own.
    let (rc, out, _) = migrate(&mut host, &["../common"]);
    assert_eq!((rc, &*out), (0, "/repo/common/src/C.p\nRewrote 1 file\n"));
}

#[test]
fn a_dependency_that_attaches_specs_needs_a_person() {
    let toml = "[project]\nname = \"app\"\n[dependencies]\ncommon = { path = \"../common\" }\n";
    let common = "event e;\nmachine Node { start state S { entry { announce e; } } }\n\
                  spec Seen observes e { start state S { ignore e; } }\n\
                  module Watched = assert Seen in { Node };\nmodule Plain = { Node };\n";
    let main = "machine Main { start state S { entry { new common.Node(); } } }\n\
                module Both = union common.Watched, { Main };\n";
    let old = "test a [main=Main]: Both;\ntest b [main=Main]: union common.Plain, { Main };\n";
    let mut host = host(&[
        ("p.toml", toml),
        ("src/M.p", main),
        ("test/T.p", old),
        ("../common/p.toml", "[project]\nname = \"common\"\n"),
        ("../common/src/C.p", common),
    ]);
    let (rc, out, err) = migrate(&mut host, &[]);
    let said = "test/T.p\nRewrote 1 file; 1 place needs a person\n";
    assert_eq!((rc, &*out), (0, said), "{err}");
    let note = "the module 'common.Watched' of another project attaches specs";
    assert!(err.contains(note), "{err}");
    let new = "test a [main=Main]: Both;\n\
               test b {\n  system union common.Plain, { Main };\n  main Main;\n}\n";
    assert_eq!(text(&host, "/repo/app/test/T.p"), new);
}

#[test]
fn a_model_with_errors_stays() {
    let wrong = OLD.replace("ignore e", "ignore f");
    let mut host = host(&[("M.p", &wrong)]);
    let (rc, out, err) = migrate(&mut host, &["M.p"]);
    assert_eq!((rc, &*out), (1, ""));
    assert!(err.starts_with("error[E0103]"), "{err}");
    assert!(!err.contains("mistake in p"), "{err}");
    assert_eq!(text(&host, "/repo/app/M.p"), wrong);
}

#[test]
fn a_test_that_leaves_something_open_keeps_its_form() {
    let open = "pure f(n: int): int;\nmachine Main { start state S { entry { assert f(1) == 1; } } }\n\
                machine Quiet { start state S { } }\nfun late(n: int): bool { return n != 0; }\n";
    let old =
        format!("{open}test ab [main=Main]: {{ Main }};\ntest a [main=Quiet]: {{ Quiet }};\n");
    let mut host = host(&[("M.p", &old)]);
    let (rc, out, err) = migrate(&mut host, &["M.p"]);
    let said = "M.p\nRewrote 1 file; 1 place needs a person\n";
    assert_eq!((rc, &*out), (0, said), "{err}");
    assert!(
        err.contains("a test has to define what the model leaves open"),
        "{err}"
    );
    let new = "test ab [main=Main]: { Main };\ntest a {\n  system { Quiet };\n  main Quiet;\n}\n";
    assert_eq!(text(&host, "/repo/app/M.p"), format!("{open}{new}"));
}

#[test]
fn places_for_a_person_are_shown_each_time() {
    let old = "machine Main { var m: machine; start state S { entry { m = null; if (m == null) { } \
               } } }\n";
    let mut host = host(&[("M.p", old)]);
    for args in [&["M.p"][..], &["M.p", "--check"]] {
        let (rc, out, err) = migrate(&mut host, args);
        let said = "Nothing to rewrite; 2 places need a person\n";
        assert_eq!((rc, &*out), (0, said));
        assert_eq!(err.matches("warning[E0090]: P 4 has no `null`").count(), 2);
        assert!(err.contains("--> M.p:1:60"), "{err}");
    }
}

#[test]
fn choices_of_numbers_are_mentioned_once() {
    let model = |code: &str| {
        format!(
            "machine Main {{ var n: int; var s: seq[int]; start state S {{ entry {{ {code} }} }} }}\n"
        )
    };
    let mut one = host(&[("M.p", &model("n = choose(3); n = sizeof(s);"))]);
    let (rc, out, err) = migrate(&mut one, &["M.p"]);
    assert_eq!((rc, &*out), (0, "M.p\nRewrote 1 file\n"));
    assert!(
        err.contains("warning[E0090]: `choose(n)` can be `n` in P 4, but not in P 3\n"),
        "{err}"
    );
    let (_, _, err) = migrate(&mut one, &["M.p"]);
    assert_eq!(err, "");
    let mut two = host(&[("M.p", &model("n = choose(3) + choose(n); n = sizeof(s);"))]);
    let (_, _, err) = migrate(&mut two, &["M.p"]);
    assert_eq!(err.matches("choose(n)` can be").count(), 1);
    assert!(err.contains("; this is the first of 2 places\n"), "{err}");
}

#[test]
fn foreign_code_does_not_stop_it() {
    let project = PPROJ.replace(
        "<IncludeProject>../common/Common.pproj</IncludeProject>",
        "",
    );
    let project = project.replace(
        "./PSrc/</PFile>",
        "./PSrc/</PFile><PFile>./PForeign/</PFile>",
    );
    let mut host = host(&[
        ("App.pproj", &project),
        ("PSrc/M.p", OLD),
        ("PForeign/F.java", "class F {}"),
    ]);
    let (rc, out, err) = migrate(&mut host, &["App.pproj"]);
    assert_eq!((rc, &*out), (0, "PSrc/M.p\nRewrote 1 file\n"), "{err}");
    let said = "warning[P0004]: P 4 cannot run 'PForeign/F.java'\n  = help: write its functions in \
                P or in Rust\n";
    assert_eq!(err, said);
}

#[test]
fn wrong_arguments_and_help() {
    let mut host = host(&[("M.p", OLD)]);
    for args in [
        &["--bag"][..],
        &["M.p", "app"],
        &["app", "M.p"],
        &["-pf"],
        &["-pp"],
    ] {
        let (rc, out, err) = migrate(&mut host, args);
        assert_eq!((rc, &*out), (2, ""), "{args:?}");
        assert!(err.starts_with("error: "), "{err}");
    }
    let (rc, out, _) = migrate(&mut host, &["--help"]);
    assert_eq!(rc, 0);
    for option in ["--check", "--default-buffer", "PROJECT"] {
        assert!(out.contains(option), "{out}");
    }
    let (rc, _, err) = migrate(&mut host, &["Missing.p"]);
    assert_eq!(rc, 1);
    assert!(err.contains("Missing.p"), "{err}");
    assert_eq!(text(&host, "/repo/app/M.p"), OLD);
}

#[test]
fn a_file_can_use_the_library() {
    let old = "machine Main { var t: std.Timer; var s: seq[std.Timer]; start state S { entry { t = new \
               std.Timer(this); s += (sizeof(s), t); } ignore std.eTimeOut; } }\n";
    let mut host = host(&[("M.p", old)]);
    let (rc, _, err) = migrate(&mut host, &["M.p", "--default-buffer"]);
    assert_eq!((rc, &*err), (0, ""));
    let new = old.replace("s += (sizeof(s), t)", "s.append(t)");
    assert_eq!(text(&host, "/repo/app/M.p"), new);
}

/// Files that nobody can write.
struct ReadOnly(MemHost);

impl Host for ReadOnly {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        self.0.read_to_string(path)
    }

    fn exists(&self, path: &str) -> bool {
        self.0.exists(path)
    }

    fn is_dir(&self, path: &str) -> bool {
        self.0.is_dir(path)
    }

    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        self.0.read_dir(dir)
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        self.0.canonicalize(path)
    }

    fn write_file(&mut self, _: &str, _: &str) -> Result<(), String> {
        Err("read-only".to_string())
    }

    fn write_stdout(&mut self, text: &str) {
        self.0.write_stdout(text);
    }

    fn write_stderr(&mut self, text: &str) {
        self.0.write_stderr(text);
    }
}

#[test]
fn a_file_that_cannot_be_written_is_an_error() {
    let mut host = ReadOnly(host(&[("M.p", OLD)]));
    let rc = run_cli(["migrate", "M.p"].map(String::from), &mut host);
    let said = "error: could not write '/repo/app/M.p': read-only\n";
    assert_eq!((rc, &*host.0.stdout, &*host.0.stderr), (1, "", said));
}

#[test]
fn what_two_projects_say_about_a_file_is_said_once() {
    let common = "machine Clock { var m: machine; var n: int; start state S { entry { m = null; n = choose(3); } } }\n";
    let main = "machine Main { start state S { on null do { } } }\n";
    let mut host = two_projects(main, main, common);
    let (rc, out, err) = migrate(&mut host, &["App.pproj", "../b"]);
    assert!(out.ends_with("; 1 place needs a person\n"), "{out}");
    let said = ["warning", "null", "`choose(n)`"].map(|text| err.matches(text).count() > 0);
    assert_eq!((rc, said), (0, [true; 3]), "{err}");
    assert_eq!(err.matches("warning").count(), 2, "{err}");
}

/// How one project creates or replaces a shared machine decides for the other one, too.
#[test]
fn projects_agree_about_the_parameters_of_shared_machines() {
    let common =
        "machine Node { start state S { entry (x: (n: int, k: int)) { assert x.n < x.k; } } }\n";
    let a = "machine Main { start state S { entry { new Node((n = 1, k = 2)); } } }\n";
    let b = "machine Main { start state S { entry { new Node(make()); } } }\n\
             fun make(): (n: int, k: int) { return (n = 1, k = 2); }\n";
    let one =
        "machine Node(x: (n: int, k: int)) { start state S { entry { assert x.n < x.k; } } }\n";
    let each = "machine Node(n: int, k: int) { start state S { entry { assert n < k; } } }\n";
    let path = "/repo/common/PSrc/C.p";
    let mut together = two_projects(a, b, common);
    let (rc, _, err) = migrate(&mut together, &["App.pproj", "../b"]);
    assert_eq!((rc, &*err), (0, ""));
    assert_eq!(text(&together, path), one);
    assert_eq!(text(&together, "/repo/app/PSrc/M.p"), a);
    let mut alone = two_projects(a, a, common);
    assert_eq!(migrate(&mut alone, &["App.pproj", "../b"]).0, 0);
    assert_eq!(text(&alone, path), each);

    // In one project, both machines need another name for `n`. The other one does not know why.
    let b = "machine Other { var n: int; start state S { entry (x: (n: int, k: int)) { n = x.n + 1; } } }\n\
             machine Main { start state S { entry { new Node((n = 1, k = 2)); } } }\n\
             module M = replace Node with Other in { Main, Node };\n";
    let mut paired = two_projects(a, b, common);
    let (rc, _, err) = migrate(&mut paired, &["App.pproj", "../b"]);
    let said = "error: '/repo/common/PSrc/C.p' would have to become something else";
    assert_eq!((rc, err.starts_with(said)), (1, true), "{err}");
    assert_eq!(text(&paired, path), common);

    // If both can see the two machines, they agree. Only `App` puts one in the place of the other.
    let both = format!(
        "{common}machine Other {{ var n: int; start state S {{ entry (x: (n: int, k: int)) {{ n = x.n + \
         1; }} }} }}\n"
    );
    let replaces = format!("{a}module M = {{ Main, Other -> Node }};\n");
    let mut paired = two_projects(&replaces, a, &both);
    let (rc, _, err) = migrate(&mut paired, &["App.pproj", "../b"]);
    assert_eq!((rc, &*err), (0, ""));
    assert!(text(&paired, path).starts_with("machine Node(start_n: int, k: int)"));
    assert!(text(&paired, "/repo/b/PSrc/M.p").contains("new Node(start_n = 1, k = 2)"));

    // Behind an interface in one of them, a person has to decide for both.
    let hidden = format!("{common}interface I((n: int, k: int));\n");
    let binds = a.replace("new Node", "new I") + "module M = { Main, Node -> I };\n";
    let mut behind = two_projects(&binds, a, &hidden);
    let (rc, _, err) = migrate(&mut behind, &["App.pproj", "../b"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(text(&behind, path), hidden);
    assert_eq!(text(&behind, "/repo/b/PSrc/M.p"), a);
}
