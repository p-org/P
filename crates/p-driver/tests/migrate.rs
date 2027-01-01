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
    let said = "App.pproj -> p.toml\nPSrc/M.p -> src/M.p\n/repo/common/Common.pproj -> \
                /repo/common/p.toml\n/repo/common/PSrc/C.p -> /repo/common/src/C.p\nRewrote 4 \
                files\n";
    assert_eq!((rc, &*out), (0, said));
    let hint = "warning: this also changes '/repo/common/Common.pproj'\n  = help: if other projects \
                include it too, undo this and name them all in one command: `p migrate A.pproj \
                B.pproj`\n";
    assert_eq!(err, hint);
    let new = "machine Main [buffer = queue] { start state S { entry { var c: seq[int]; \
               c.insert(0, c.size()); send this, Common.eTick, c; } ignore Common.eTick; } }\n";
    assert_eq!(text(&host, "/repo/app/src/M.p"), new);
    assert_eq!(
        text(&host, "/repo/common/src/C.p"),
        "event eTick: seq[int];\n"
    );
    let toml = "[project]\nname = \"App\"\n\n[dependencies]\nCommon = { path = \"../common\" }\n";
    assert_eq!(text(&host, "/repo/app/p.toml"), toml);
    let toml = "[project]\nname = \"Common\"\n";
    assert_eq!(text(&host, "/repo/common/p.toml"), toml);
    // Nothing old is left, and nothing is left to do.
    let old = |path: &&String| path.contains("PSrc") || path.ends_with(".pproj");
    assert_eq!(host.files.keys().find(old), None);
    assert!(!host.dirs.contains("/repo/app/PSrc"));
    let (rc, out, err) = migrate(&mut host, &[]);
    assert_eq!((rc, &*out, &*err), (0, "Nothing to rewrite\n", ""));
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
    let said = "App.pproj -> p.toml\nPSrc/M.p -> src/M.p\n/repo/b/B.pproj -> /repo/b/p.toml\n\
                /repo/b/PSrc/M.p -> /repo/b/src/M.p\n/repo/common/Common.pproj -> \
                /repo/common/p.toml\n/repo/common/PSrc/C.p -> /repo/common/src/C.p\nRewrote 6 \
                files; 1 place needs a person\n";
    assert_eq!((rc, &*out), (0, said), "{err}");
    assert_eq!(err.matches("warning").count(), 1, "{err}");
    // Only `App` halts machines, but `Clock` is a part of both.
    let queue = |text: &str| text.contains(" [buffer = queue] {");
    for path in ["app", "b", "common"].map(|p| format!("/repo/{p}/src")) {
        let file = if path.contains("common") {
            "C.p"
        } else {
            "M.p"
        };
        assert!(queue(text(&host, &format!("{path}/{file}"))), "{path}");
    }
    let (rc, out, _) = migrate(&mut host, &["-pp", ".", "--pproj", "../b", "--check"]);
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
    let changed = "App.pproj -> p.toml\nPSrc/M.p -> src/M.p\nRewrote 2 files\n";
    assert_eq!((rc, &*out), (0, changed), "{err}");
    // Only what `p` knows moves.
    assert!(host.files.contains_key("/repo/app/PForeign/F.java"));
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

/// Files that nobody can remove, and maybe nobody can write.
struct Protected {
    host: MemHost,
    can_write: bool,
}

impl Host for Protected {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        self.host.read_to_string(path)
    }

    fn exists(&self, path: &str) -> bool {
        self.host.exists(path)
    }

    fn is_dir(&self, path: &str) -> bool {
        self.host.is_dir(path)
    }

    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        self.host.read_dir(dir)
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        self.host.canonicalize(path)
    }

    fn write_file(&mut self, path: &str, contents: &str) -> Result<(), String> {
        match self.can_write {
            true => self.host.write_file(path, contents),
            false => Err("read-only".to_string()),
        }
    }

    fn write_stdout(&mut self, text: &str) {
        self.host.write_stdout(text);
    }

    fn write_stderr(&mut self, text: &str) {
        self.host.write_stderr(text);
    }
}

#[test]
fn a_file_that_cannot_be_written_is_an_error() {
    let mut host = Protected {
        host: host(&[("M.p", OLD)]),
        can_write: false,
    };
    let rc = run_cli(["migrate", "M.p"].map(String::from), &mut host);
    let said = "error: could not write '/repo/app/M.p': read-only\n";
    let MemHost { stdout, stderr, .. } = &host.host;
    assert_eq!((rc, &**stdout, &**stderr), (1, "", said));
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
    let (old, path) = ("/repo/common/PSrc/C.p", "/repo/common/src/C.p");
    let mut together = two_projects(a, b, common);
    let (rc, _, err) = migrate(&mut together, &["App.pproj", "../b"]);
    assert_eq!((rc, &*err), (0, ""));
    assert_eq!(text(&together, path), one);
    assert_eq!(
        text(&together, "/repo/app/src/M.p"),
        a.replace("new ", "new Common.")
    );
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
    assert_eq!(text(&paired, old), common);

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
    assert!(text(&paired, "/repo/b/src/M.p").contains("new Common.Node(start_n = 1, k = 2)"));

    // Behind an interface in one of them, a person has to decide for both.
    let hidden = format!("{common}interface I((n: int, k: int));\n");
    let binds = a.replace("new Node", "new I") + "module M = { Main, Node -> I };\n";
    let mut behind = two_projects(&binds, a, &hidden);
    let (rc, _, err) = migrate(&mut behind, &["App.pproj", "../b"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(text(&behind, path), hidden);
    assert_eq!(
        text(&behind, "/repo/b/src/M.p"),
        a.replace("new ", "new Common.")
    );
}

/// A `.pproj` with these entries, and with the projects that it includes.
fn pproj(name: &str, files: &[&str], included: &[&str]) -> String {
    let files: String = files
        .iter()
        .map(|f| format!("<PFile>{f}</PFile>"))
        .collect();
    let included = included.iter();
    let included: String = included
        .map(|p| format!("<IncludeProject>{p}</IncludeProject>"))
        .collect();
    format!(
        "<Project><ProjectName>{name}</ProjectName><InputFiles>{files}</InputFiles>{included}\
         </Project>"
    )
}

const MAIN: &str = "machine Main { start state S { } }\n";

/// The files of the project after `p migrate`, by their paths from its folder.
fn places(host: &MemHost) -> Vec<&str> {
    let files = host.files.keys();
    files.filter_map(|f| f.strip_prefix("/repo/app/")).collect()
}

#[test]
fn files_go_to_the_folder_for_their_kind() {
    let old = pproj(
        "App",
        &["./PSrc", "./PSpec/", "./PTst", "./Tests", "./code", "One.p"],
        &[],
    );
    let mut host = host(&[
        ("App.pproj", &old),
        ("PSrc/M.p", MAIN),
        ("PSrc/part/Deep.p", "event a;\n"),
        ("PSrc/README.md", "about"),
        ("PSpec/PSrc.p", "event b;\n"),
        ("PTst/T.p", "test t { system { Main }; main Main; }\n"),
        ("Tests/PTst/T2.p", "event c;\n"),
        ("code/more/PSpecs/x/S.p", "event d;\n"),
        ("code/Plain.p", "event e;\n"),
        ("One.p", "event f;\n"),
    ]);
    let (rc, _, err) = migrate(&mut host, &["App.pproj"]);
    assert_eq!((rc, &*err), (0, ""));
    let expected = [
        "PSrc/README.md",
        "p.toml",
        "spec/PSrc.p",
        "spec/x/S.p",
        "src/M.p",
        "src/One.p",
        "src/code/Plain.p",
        "src/part/Deep.p",
        "test/PTst/T2.p",
        "test/T.p",
    ];
    assert_eq!(places(&host), expected);
    // A folder that is empty now goes.
    let folders = ["PSpec", "PTst", "Tests", "code", "PSrc/part"];
    let left = folders
        .iter()
        .find(|f| host.dirs.contains(&format!("/repo/app/{f}")));
    assert_eq!(left, None);
}

/// `src/` cannot use names of `test/`.
#[test]
fn what_others_use_does_not_go_to_test() {
    let main = "machine Main { start state S { entry { new Helper(); } } }\n";
    let helper = "machine Helper { start state S { entry { assert LIMIT == 1; } } }\n";
    let test = "test t { system { Main, Helper }; main Main; }\n";
    let mut host = host(&[
        ("App.pproj", &pproj("App", &["PSrc", "PTst"], &[])),
        ("PSrc/M.p", main),
        ("PTst/Helper.p", helper),
        ("PTst/Limit.p", "const LIMIT = 1;\n"),
        ("PTst/Own.p", "event eOwn;\n"),
        (
            "PTst/T.p",
            &format!("{test}event eTest;\nspec W observes eTest, eOwn {{ start state S {{ }} }}\n"),
        ),
    ]);
    let (rc, _, err) = migrate(&mut host, &["App.pproj"]);
    assert_eq!((rc, &*err), (0, ""), "{err}");
    let expected = [
        "p.toml",
        "src/Helper.p",
        "src/Limit.p",
        "src/M.p",
        "test/Own.p",
        "test/T.p",
    ];
    assert_eq!(places(&host), expected);
}

#[test]
fn names_of_another_project_have_its_name_in_front() {
    let common = "type tId = int;\nenum Color { RED, BLUE }\nevent eGo: tId;\nconst LIMIT = 3;\n\
                  machine Node { start state Init { on eGo do { } } fun own() { } }\n\
                  fun next(n: tId): tId { return n; }\npure twice(n: int): int = n + n;\n\
                  spec Seen observes eGo { start state S { ignore eGo; } }\n\
                  module Nodes = { Node };\ninvariant fine: forall (n: Node) :: n is Init;\n";
    // `Node` in a comment and `eGo` in a text are no names.
    let app = "// Node\nmachine Main { var node: Node; var c: Color; var id: seq[tId];\n\
               \u{20}   start state Init { entry { node = new Node(); send node, eGo, next(1);\n\
               \u{20}       c = RED; c = Color . BLUE; id.append(LIMIT); print \"eGo\";\n\
               \u{20}       assert twice(LIMIT) == 6 && node is Init; own(); } }\n\
               \u{20}   fun own() { }\n}\n";
    let test = "test t { system union Nodes, { Main }; main Main; check Seen; }\n";
    let mut host = host(&[
        (
            "App.pproj",
            &pproj("App", &["PSrc", "PTst"], &["../lib/Lib.pproj"]),
        ),
        ("PSrc/M.p", app),
        ("PTst/T.p", test),
        ("../lib/Lib.pproj", &pproj("Lib", &["PSrc", "PTst"], &[])),
        ("../lib/PSrc/C.p", common),
        (
            "../lib/PTst/T.p",
            "test own { system { Node }; main Node; }\n",
        ),
    ]);
    let (rc, _, err) = migrate(&mut host, &["--default-buffer", "App.pproj"]);
    assert_eq!(rc, 0, "{err}");
    let new = "// Node\nmachine Main { var node: Lib.Node; var c: Lib.Color; var id: seq[Lib.tId];\n\
               \u{20}   start state Init { entry { node = new Lib.Node(); send node, Lib.eGo, \
               Lib.next(1);\n\
               \u{20}       c = Lib.RED; c = Lib.Color . BLUE; id.append(Lib.LIMIT); print \"eGo\";\n\
               \u{20}       assert Lib.twice(Lib.LIMIT) == 6 && node is Init; \
               own(); } }\n\
               \u{20}   fun own() { }\n}\n";
    assert_eq!(text(&host, "/repo/app/src/M.p"), new);
    let new = "test t { system union Lib.Nodes, { Main }; main Main; check Lib.Seen; }\n";
    assert_eq!(text(&host, "/repo/app/test/T.p"), new);
    assert_eq!(text(&host, "/repo/lib/src/C.p"), common);
}

/// `Top` uses names of `Low`, which only `Mid` includes. A path goes from folder to folder.
#[test]
fn a_project_lists_all_that_it_uses() {
    let mut host = host(&[
        (
            "App.pproj",
            &pproj("Top", &["PSrc"], &["libs/mid/Mid.pproj"]),
        ),
        (
            "PSrc/M.p",
            "machine Main { start state S { on eLow, eMid do { } } }\n",
        ),
        (
            "libs/mid/Mid.pproj",
            &pproj("Mid", &["PSrc"], &["../../../low/Low.pproj"]),
        ),
        ("libs/mid/PSrc/C.p", "event eMid: tLow;\n"),
        ("../low/Low.pproj", &pproj("Low", &["PSrc"], &[])),
        ("../low/PSrc/C.p", "type tLow = int;\nevent eLow;\n"),
    ]);
    let (rc, _, err) = migrate(&mut host, &["--default-buffer", "App.pproj"]);
    assert_eq!(rc, 0, "{err}");
    let listed = |path: &str| {
        let toml = text(&host, path);
        let (_, listed) = toml.split_once("[dependencies]\n").unwrap_or_default();
        listed.to_string()
    };
    let top = "Mid = { path = \"libs/mid\" }\nLow = { path = \"../low\" }\n";
    assert_eq!(listed("/repo/app/p.toml"), top);
    let mid = "Low = { path = \"../../../low\" }\n";
    assert_eq!(listed("/repo/app/libs/mid/p.toml"), mid);
    assert_eq!(listed("/repo/low/p.toml"), "");
}

#[test]
fn a_project_gets_a_name_that_works() {
    for (old, new) in [
        ("App", "App"),
        ("my app-2", "my_app_2"),
        ("", "app"),
        ("2pc", "app"),
        ("machine", "machineProject"),
        ("std", "stdProject"),
    ] {
        let mut host = host(&[
            ("App.pproj", &pproj(old, &["PSrc"], &[])),
            ("PSrc/M.p", MAIN),
        ]);
        let (rc, _, err) = migrate(&mut host, &["App.pproj"]);
        assert_eq!((rc, &*err), (0, ""));
        let toml = format!("[project]\nname = \"{new}\"\n");
        assert_eq!(text(&host, "/repo/app/p.toml"), toml);
    }
    // Nothing in a project can have the name of one that it uses, but `Lib` itself can use it. Two
    // projects cannot have the same name.
    let mut host = host(&[
        (
            "App.pproj",
            &pproj("Same", &["PSrc"], &["../a/A.pproj", "../b/B.pproj"]),
        ),
        (
            "PSrc/M.p",
            "machine Main { var Lib: int; start state S { on eA, eB do { } } }\n",
        ),
        ("../a/A.pproj", &pproj("Lib", &["PSrc"], &[])),
        (
            "../a/PSrc/C.p",
            "event eA;\nmachine Lib { start state S { } }\n",
        ),
        ("../b/B.pproj", &pproj("Same", &["PSrc"], &[])),
        (
            "../b/PSrc/C.p",
            "event eB;\nmachine Same { start state S { } }\n",
        ),
    ]);
    let (rc, _, err) = migrate(&mut host, &["--default-buffer", "App.pproj"]);
    assert_eq!(rc, 0, "{err}");
    let main = "machine Main { var Lib: int; start state S { on LibProject.eA, SameProject.eB do { } \
                } }\n";
    assert_eq!(text(&host, "/repo/app/src/M.p"), main);
}

#[test]
fn rust_code_goes_to_foreign() {
    let files = ["PSrc", "PForeign", "Extra.rs"];
    let mut host = host(&[
        ("App.pproj", &pproj("App", &files, &[])),
        ("PSrc/M.p", MAIN),
        ("PForeign/deep/f.rs", "// one"),
        ("Extra.rs", "// two"),
    ]);
    let (rc, _, err) = migrate(&mut host, &["App.pproj"]);
    assert_eq!((rc, &*err), (0, ""));
    let expected = ["foreign/Extra.rs", "foreign/f.rs", "p.toml", "src/M.p"];
    assert_eq!(places(&host), expected);
    assert_eq!(text(&host, "/repo/app/foreign/f.rs"), "// one");
}

/// A `.pproj` stays if a person has to decide something, and its files change where they are.
#[test]
fn a_pproj_that_stays() {
    let old =
        "machine Main { var s: seq[int]; start state S { entry { s += (sizeof(s), 1); } } }\n";
    let app = |files: &[&str], included: &[&str]| pproj("App", files, included);
    let lib = pproj("Lib", &["PSrc"], &[]);
    let (one, both) = (app(&["PSrc"], &[]), app(&["PSrc"], &["../lib/Lib.pproj"]));
    let outside = app(&["PSrc", "../lib/PSrc"], &[]);
    let two_folders = app(&["PSrc", "Src"], &[]);
    let listed = app(&["PSrc/M.p"], &[]);
    let nested = pproj("Lib", &["../app/PSrc"], &[]);
    type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);
    let cases: &[Case] = &[
        (
            &outside,
            &[("../lib/PSrc/C.p", "event a;\n")],
            "'/repo/lib/PSrc/C.p' is not in the folder of 'App.pproj'",
        ),
        (
            &both,
            &[("../lib/Lib.pproj", &nested)],
            "'PSrc/M.p' belongs to 'App.pproj' and to '/repo/lib/Lib.pproj'",
        ),
        (
            &app(&["PSrc"], &["Lib.pproj"]),
            &[
                ("Lib.pproj", &pproj("Lib", &["Lib.p"], &[])),
                ("Lib.p", "event a;\n"),
            ],
            "'App.pproj' and 'Lib.pproj' are in the same folder",
        ),
        (
            &one,
            &[("p.toml", "[project]\nname = \"x\"\n")],
            "'/repo/app' has a p.toml already",
        ),
        (
            &both,
            &[
                ("../lib/Lib.pproj", &lib),
                (
                    "../lib/PSrc/C.p",
                    "machine Node { start state S { entry { new Main(); } } }\n",
                ),
            ],
            "'App.pproj' and '/repo/lib/Lib.pproj' use names of each other",
        ),
        (
            &both,
            &[
                (
                    "../lib/Lib.pproj",
                    &pproj("Lib", &["PSrc"], &["../low/Low.pproj"]),
                ),
                ("../lib/PSrc/C.p", "event a: tLow;\n"),
                ("../low/Low.pproj", &pproj("Low", &["PSrc"], &[])),
                ("../low/PSrc/C.p", "type tLow = Main;\n"),
            ],
            "'App.pproj' and '/repo/lib/Lib.pproj' use names of each other",
        ),
        (
            &both,
            &[
                ("../lib/Lib.pproj", &pproj("Lib", &["PSrc", "f.rs"], &[])),
                ("../lib/PSrc/C.p", "event a;\n"),
                ("../lib/f.rs", ""),
            ],
            "a project that others use cannot have Rust code, such as '/repo/lib/f.rs'",
        ),
        (
            &two_folders,
            &[("Src/M.p", "event a;\n")],
            "'Src/M.p' and 'PSrc/M.p' would both be 'src/M.p'",
        ),
        (
            &one,
            &[("src/New.p", "event a;\n")],
            "'src/New.p' is not in 'App.pproj'",
        ),
        (
            &listed,
            &[("test/deep/New.p", "event a;\n")],
            "'test/deep/New.p' is not in 'App.pproj'",
        ),
        (
            &both,
            &[
                ("../lib/Lib.pproj", &pproj("Lib", &["PTst"], &[])),
                ("../lib/PTst/C.p", "event a;\n"),
            ],
            "'App.pproj' would have this error: the project 'Lib' has no .p file in src/ or spec/",
        ),
    ];
    for (project, files, why) in cases {
        let mut all = vec![("App.pproj", *project), ("PSrc/M.p", old)];
        all.extend_from_slice(files);
        let mut host = host(&all);
        let before = host.files.clone();
        let (rc, out, err) = migrate(&mut host, &["App.pproj"]);
        assert_eq!(
            (rc, &*out),
            (0, "PSrc/M.p\nRewrote 1 file; 1 place needs a person\n"),
            "{why}: {err}"
        );
        let said = format!("warning[E0090]: 'App.pproj' does not become a p.toml: {why}\n");
        assert!(err.contains(&said), "{said}\n{err}");
        for (path, text) in &before {
            let is_changed = path == "/repo/app/PSrc/M.p";
            assert_eq!(
                host.files.get(path) != Some(text),
                is_changed,
                "{why}: {path}"
            );
        }
        assert_eq!(host.files.len(), before.len());
    }
}

#[test]
fn check_says_where_files_would_go() {
    let project = pproj("App", &["PSrc", "src"], &[]);
    let mut host = host(&[
        ("App.pproj", &project),
        ("PSrc/M.p", MAIN),
        ("src/N.p", "event e: (int);\n"),
    ]);
    let before = host.files.clone();
    let (rc, out, _) = migrate(&mut host, &["App.pproj", "--check"]);
    let said = "App.pproj would become p.toml\nPSrc/M.p would become src/M.p\nsrc/N.p is in the \
                syntax of P 3\n3 files would change\n";
    assert_eq!((rc, &*out), (1, said));
    assert_eq!(host.files, before);
    let (rc, out, _) = migrate(&mut host, &["App.pproj"]);
    let said = "App.pproj -> p.toml\nPSrc/M.p -> src/M.p\nsrc/N.p\nRewrote 3 files\n";
    assert_eq!((rc, &*out), (0, said));
    assert_eq!(text(&host, "/repo/app/src/N.p"), "event e: int;\n");
}

/// Places in what `p` says are those that a person finds afterwards.
#[test]
fn notes_have_the_new_places() {
    let old = "machine Main { var m: machine; start state S { entry { m = null; } } }\n";
    let files = [
        ("App.pproj", &*pproj("App", &["PSrc"], &[])),
        ("PSrc/M.p", old),
    ];
    let mut host = host(&files);
    let (_, _, err) = migrate(&mut host, &["App.pproj", "--check"]);
    assert!(err.contains("--> PSrc/M.p:1:60"), "{err}");
    let (_, _, err) = migrate(&mut host, &["App.pproj"]);
    assert!(err.contains("--> src/M.p:1:60"), "{err}");
}

/// `test/X.p` goes to `src/`, and another file takes its place.
#[test]
fn a_file_can_take_the_place_of_another_one() {
    let main = "machine Main { start state S { entry { new Helper(); } } }\n";
    let test = "test t { system { Main, Helper }; main Main; }\n";
    let helper = "machine Helper { start state S { } }\n";
    let mut host = host(&[
        ("App.pproj", &pproj("App", &["PSrc", "PTst", "test"], &[])),
        ("PSrc/M.p", main),
        ("PTst/X.p", test),
        ("test/X.p", helper),
    ]);
    let (rc, _, err) = migrate(&mut host, &["App.pproj"]);
    assert_eq!((rc, &*err), (0, ""));
    assert_eq!(places(&host), ["p.toml", "src/M.p", "src/X.p", "test/X.p"]);
    assert_eq!(text(&host, "/repo/app/src/X.p"), helper);
    assert_eq!(text(&host, "/repo/app/test/X.p"), test);
}

#[test]
fn a_file_that_cannot_be_removed_is_an_error() {
    let project = pproj("App", &["PSrc"], &[]);
    let mut host = Protected {
        host: host(&[("App.pproj", &project), ("PSrc/M.p", MAIN)]),
        can_write: true,
    };
    let rc = run_cli(["migrate", "App.pproj"].map(String::from), &mut host);
    let MemHost { stdout, stderr, .. } = &host.host;
    let said = "error: could not remove '/repo/app/App.pproj': '/repo/app/App.pproj' cannot be removed \
                here\n";
    assert_eq!((rc, &**stdout, &**stderr), (1, "", said));
    // Nothing is lost.
    assert_eq!(
        places(&host.host),
        ["App.pproj", "PSrc/M.p", "p.toml", "src/M.p"]
    );
}

#[test]
fn tests_of_an_included_project_run_there() {
    let lib = pproj("Lib", &["PSrc", "PTst"], &[]);
    let app = pproj("App", &["PSrc"], &["../lib/Lib.pproj"]);
    let test = "machine LibMain { start state S { } }\ntest libTest { system { LibMain }; main LibMain; }\n";
    let mut host = host(&[
        ("App.pproj", &app),
        (
            "PSrc/M.p",
            "machine Main { start state S { entry { new Node(); } } }\n\
             test appTest { system { Main, Node }; main Main; }\n",
        ),
        ("../lib/Lib.pproj", &lib),
        ("../lib/PSrc/Node.p", "machine Node { start state S { } }\n"),
        ("../lib/PTst/T.p", test),
    ]);
    let tests = |host: &mut MemHost, project: &str| {
        host.stdout.clear();
        let args = ["check", project, "--list-tests"].map(String::from);
        assert_eq!(run_cli(args, host), 0, "{}", host.stderr);
        ["appTest", "libTest"].map(|name| host.stdout.contains(name))
    };
    assert_eq!(tests(&mut host, "/repo/app/App.pproj"), [true, true]);
    let (rc, _, err) = migrate(&mut host, &["App.pproj"]);
    assert_eq!((rc, &*err), (0, ""));
    assert_eq!(tests(&mut host, "/repo/app"), [true, false]);
    assert_eq!(tests(&mut host, "/repo/lib"), [false, true]);
}

#[test]
fn a_test_can_use_what_is_in_the_tests_of_another_project() {
    let app = pproj("App", &["PSrc", "PTst"], &["../lib/Lib.pproj"]);
    let mut host = host(&[
        ("App.pproj", &app),
        ("PSrc/M.p", MAIN),
        (
            "PTst/T.p",
            "test t { system { Main, Fake }; main Main; define LIMIT = 2; }\n",
        ),
        ("../lib/Lib.pproj", &pproj("Lib", &["PTst"], &[])),
        ("../lib/PTst/Fake.p", "machine Fake { start state S { } }\n"),
        ("../lib/PTst/Limit.p", "const LIMIT: int;\n"),
        ("../lib/PTst/Own.p", "event eOwn;\n"),
    ]);
    let (rc, _, err) = migrate(&mut host, &["App.pproj"]);
    assert_eq!((rc, &*err), (0, ""));
    let new = "test t { system { Main, Lib.Fake }; main Main; define Lib.LIMIT = 2; }\n";
    assert_eq!(text(&host, "/repo/app/test/T.p"), new);
    let files = host.files.keys();
    let files: Vec<_> = files.filter_map(|f| f.strip_prefix("/repo/lib/")).collect();
    assert_eq!(files, ["p.toml", "src/Fake.p", "src/Limit.p", "test/Own.p"]);
}

/// `App` and `B` both include `Common`, which uses a name of `Timer`.
#[test]
fn a_shared_project_gets_each_name_once() {
    let main = "machine Main { start state S { on eTick do { } } }\n";
    let mut host = two_projects(main, main, "event eTick: Timer;\n");
    let common = pproj("Common", &["PSrc"], &["../timer/Timer.pproj"]);
    host.add_file("/repo/common/Common.pproj", common);
    host.add_file("/repo/timer/Timer.pproj", pproj("Timer", &["PSrc"], &[]));
    let timer = "machine Timer { start state S { } }\n";
    host.add_file("/repo/timer/PSrc/Timer.p", timer);
    let (rc, _, err) = migrate(
        &mut host,
        &["--default-buffer", "App.pproj", "../b/B.pproj"],
    );
    assert_eq!((rc, &*err), (0, ""));
    let common = text(&host, "/repo/common/src/C.p");
    assert_eq!(common, "event eTick: Timer.Timer;\n");
    for path in ["app", "b"] {
        let main = text(&host, &format!("/repo/{path}/src/M.p"));
        assert!(main.contains("on Common.eTick do"), "{main}");
    }
}

#[test]
fn other_files_can_be_in_the_new_folders() {
    let mut host = host(&[
        ("App.PPROJ", &pproj("App", &["PSrc"], &[])),
        ("PSrc/M.p", MAIN),
        ("src/notes.txt", "about"),
    ]);
    let (rc, _, err) = migrate(&mut host, &["App.PPROJ"]);
    assert_eq!((rc, &*err), (0, ""));
    assert_eq!(places(&host), ["p.toml", "src/M.p", "src/notes.txt"]);
}

/// The same name is only a problem for projects that are used together.
#[test]
fn projects_in_one_command_can_have_the_same_name() {
    let mut host = host(&[
        (
            "App.pproj",
            &pproj("Same", &["PSrc"], &["../low/Low.pproj"]),
        ),
        (
            "PSrc/M.p",
            "machine Main { start state S { on eLow do { } } }\n",
        ),
        (
            "../low/Low.pproj",
            &pproj("Low", &["PSrc"], &["../mid/Mid.pproj"]),
        ),
        ("../low/PSrc/L.p", "event eLow: tMid;\n"),
        (
            "../mid/Mid.pproj",
            &pproj("Mid", &["PSrc"], &["../base/Base.pproj"]),
        ),
        ("../mid/PSrc/M.p", "type tMid = tBase;\n"),
        ("../base/Base.pproj", &pproj("Same", &["PSrc"], &[])),
        ("../base/PSrc/B.p", "type tBase = int;\n"),
        ("../b/B.pproj", &pproj("Same", &["PSrc"], &[])),
        ("../b/PSrc/M.p", MAIN),
    ]);
    let args = [
        "--default-buffer",
        "App.pproj",
        "../mid/Mid.pproj",
        "../b/B.pproj",
    ];
    let (rc, _, err) = migrate(&mut host, &args);
    assert_eq!((rc, &*err), (0, ""));
    let name = |folder: &str| {
        let toml = text(&host, &format!("/repo/{folder}/p.toml"));
        toml.lines().nth(1).unwrap_or_default().to_string()
    };
    assert_eq!(name("app"), "name = \"Same\"");
    assert_eq!(name("b"), "name = \"Same\"");
    // `App` uses it, if only through `Low` and `Mid`.
    assert_eq!(name("base"), "name = \"SameProject\"");
    assert_eq!(
        text(&host, "/repo/mid/src/M.p"),
        "type tMid = SameProject.tBase;\n"
    );
}
